//! Kokoro-82M engine (ported from OpenAloud): IPA phonemes in, 24 kHz audio out.
//!
//! Repo `onnx-community/Kokoro-82M-v1.0-ONNX`, revision 1939ad2a, Apache-2.0.
//!
//!   graph   onnx/model_q8f16.onnx, 86,033,585 bytes (q8f16 quantization).
//!   inputs  input_ids int64 [1, seq], style f32 [1, 256], speed f32 [1]
//!   output  waveform f32 [1, n] at 24 kHz.
//!   voices  510 x 1 x 256 f32 = 522,240 bytes each (the HF API reports 524,288
//!           for some blobs; the served file is 522,240).
//!
//! THE STYLE VECTOR IS INDEXED BY TOKEN COUNT. Each voice file holds 510
//! embeddings and the row is `clamp(len(ids) - 2, 0, 509)`, matching kokoro-js
//! (the -2 excludes the two `$` boundary tokens). Getting this wrong still
//! produces speech, which is why it is written down here.
//!
//! This module does not do grapheme-to-phoneme; see `g2p.rs`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use ort::execution_providers::CPUExecutionProvider;
use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;

/// Boundary token (`$`) wrapped around every sequence.
const BOUNDARY: i64 = 0;

/// Rows in a voice file — one style vector per possible token count.
const STYLE_ROWS: usize = 510;

/// The most tokens one `synthesize` call may carry, boundary tokens included.
///
/// KOKORO HAS A FIXED CONTEXT and it does not degrade gracefully past it — it FAILS.
/// In OpenAloud a 92-word sentence phonemized to 543 tokens and the graph returned
///
///     /encoder/bert/Expand: invalid expand shape
///
/// so `synthesize_kokoro` returned `Err`, the sentence produced no audio at all, and
/// playback moved on to the next one. Nothing in the UI could show that: from the
/// outside a whole paragraph was simply never read.
///
/// 510 is the height of the style bank (`STYLE_ROWS`) and the same ceiling
/// `kokoro-js` chunks against, so it is the model's own documented limit rather than
/// a number tuned until the error stopped. Callers must split ahead of this; see
/// `crate::chunks`.
pub const MAX_TOKENS: usize = STYLE_ROWS;
/// Width of a style vector.
const STYLE_DIM: usize = 256;

/// The model's phoneme vocabulary, lifted from the repo's `tokenizer.json`.
///
/// Embedded rather than parsed at runtime: it is 115 fixed entries totalling a few
/// hundred bytes, it can never drift for a pinned revision, and embedding removes a
/// file from the download manifest and a parse from the startup path.
///
/// The ids are SPARSE (there is no 7, 8, 26–30, …) because this is misaki's symbol
/// table, so it must be a lookup table and not an enumeration. Note the uppercase
/// entries: in misaki, American diphthongs are single symbols — `A`=eɪ, `I`=aɪ,
/// `O`=oʊ, `W`=aʊ, `Y`=ɔɪ — not two characters.
pub const VOCAB: &[(char, i64)] = &[
    ('$', 0),
    (';', 1),
    (':', 2),
    (',', 3),
    ('.', 4),
    ('!', 5),
    ('?', 6),
    ('—', 9),
    ('…', 10),
    ('"', 11),
    ('(', 12),
    (')', 13),
    ('“', 14),
    ('”', 15),
    (' ', 16),
    ('\u{0303}', 17), // combining tilde (nasalization)
    ('ʣ', 18),
    ('ʥ', 19),
    ('ʦ', 20),
    ('ʨ', 21),
    ('ᵝ', 22),
    ('ꭧ', 23),
    ('A', 24),
    ('I', 25),
    ('O', 31),
    ('Q', 33),
    ('S', 35),
    ('T', 36),
    ('W', 39),
    ('Y', 41),
    ('ᵊ', 42),
    ('a', 43),
    ('b', 44),
    ('c', 45),
    ('d', 46),
    ('e', 47),
    ('f', 48),
    ('h', 50),
    ('i', 51),
    ('j', 52),
    ('k', 53),
    ('l', 54),
    ('m', 55),
    ('n', 56),
    ('o', 57),
    ('p', 58),
    ('q', 59),
    ('r', 60),
    ('s', 61),
    ('t', 62),
    ('u', 63),
    ('v', 64),
    ('w', 65),
    ('x', 66),
    ('y', 67),
    ('z', 68),
    ('ɑ', 69),
    ('ɐ', 70),
    ('ɒ', 71),
    ('æ', 72),
    ('β', 75),
    ('ɔ', 76),
    ('ɕ', 77),
    ('ç', 78),
    ('ɖ', 80),
    ('ð', 81),
    ('ʤ', 82),
    ('ə', 83),
    ('ɚ', 85),
    ('ɛ', 86),
    ('ɜ', 87),
    ('ɟ', 90),
    ('ɡ', 92),
    ('ɥ', 99),
    ('ɨ', 101),
    ('ɪ', 102),
    ('ʝ', 103),
    ('ɯ', 110),
    ('ɰ', 111),
    ('ŋ', 112),
    ('ɳ', 113),
    ('ɲ', 114),
    ('ɴ', 115),
    ('ø', 116),
    ('ɸ', 118),
    ('θ', 119),
    ('œ', 120),
    ('ɹ', 123),
    ('ɾ', 125),
    ('ɻ', 126),
    ('ʁ', 128),
    ('ɽ', 129),
    ('ʂ', 130),
    ('ʃ', 131),
    ('ʈ', 132),
    ('ʧ', 133),
    ('ʊ', 135),
    ('ʋ', 136),
    ('ʌ', 138),
    ('ɣ', 139),
    ('ɤ', 140),
    ('χ', 142),
    ('ʎ', 143),
    ('ʒ', 147),
    ('ʔ', 148),
    ('ˈ', 156),
    ('ˌ', 157),
    ('ː', 158),
    ('ʰ', 162),
    ('ʲ', 164),
    ('↓', 169),
    ('→', 171),
    ('↗', 172),
    ('↘', 173),
    ('ᵻ', 177),
];

/// Map an IPA string to model token ids, wrapped in boundary tokens.
///
/// Unknown characters are DROPPED rather than substituted. A wrong phoneme is a
/// mispronounced word the listener notices; a missing one is usually a slightly
/// clipped one they do not. Returns the ids and any dropped chars so a caller (or a
/// test) can see what the G2P produced that the model cannot say.
pub fn tokenize(phonemes: &str) -> (Vec<i64>, Vec<char>) {
    let table: HashMap<char, i64> = VOCAB.iter().copied().collect();
    let mut ids = Vec::with_capacity(phonemes.len() + 2);
    let mut dropped = Vec::new();
    ids.push(BOUNDARY);
    for c in phonemes.chars() {
        match table.get(&c) {
            Some(&id) => ids.push(id),
            None => dropped.push(c),
        }
    }
    ids.push(BOUNDARY);
    (ids, dropped)
}

/// One loaded voice: 510 style vectors of 256 floats.
struct VoicePack(Vec<f32>);

impl VoicePack {
    fn from_bytes(bytes: &[u8], name: &str) -> Result<Self, String> {
        let want = STYLE_ROWS * STYLE_DIM * 4;
        if bytes.len() != want {
            return Err(format!(
                "voice {name}: expected {want} bytes ({STYLE_ROWS}x{STYLE_DIM} f32), got {}",
                bytes.len()
            ));
        }
        let floats = bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        Ok(Self(floats))
    }

    /// The style row for a sequence of `token_len` ids (boundaries included).
    fn style_for(&self, token_len: usize) -> &[f32] {
        let row = token_len.saturating_sub(2).min(STYLE_ROWS - 1);
        &self.0[row * STYLE_DIM..(row + 1) * STYLE_DIM]
    }
}

pub struct KokoroEngine {
    session: Mutex<Session>,
    voices: HashMap<String, VoicePack>,
}

impl KokoroEngine {
    /// Load the graph and the voices named in `allowed` from `dir`.
    ///
    /// `allowed` is the SHIPPED roster, not "whatever is on disk". Loading every
    /// `.bin` it found meant a machine that had once downloaded the full set kept
    /// offering all 28 voices after the roster was cut to one — the manifest change
    /// alone could not take them away.
    pub fn load(dir: &Path, threads: usize, allowed: &[&str]) -> Result<Self, String> {
        let model = dir.join("model_q8f16.onnx");
        let session = Session::builder()
            .map_err(|e| e.to_string())?
            .with_execution_providers([CPUExecutionProvider::default().build()])
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| e.to_string())?
            .with_intra_threads(threads.max(1))
            .map_err(|e| e.to_string())?
            // Spinning worker threads burn battery between the short bursts of
            // work a sentence actually needs.
            .with_config_entry("session.intra_op.allow_spinning", "0")
            .map_err(|e| e.to_string())?
            .with_memory_pattern(false)
            .map_err(|e| e.to_string())?
            .with_allocator(
                MemoryInfo::new(
                    AllocationDevice::CPU,
                    0,
                    AllocatorType::Device,
                    MemoryType::Default,
                )
                .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?
            .commit_from_file(&model)
            .map_err(|e| format!("kokoro graph {}: {e}", model.display()))?;

        let mut voices = HashMap::new();
        let entries = std::fs::read_dir(dir.join("voices"))
            .map_err(|e| format!("kokoro voices dir: {e}"))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("bin") {
                continue;
            }
            let name = match path.file_stem().and_then(|s| s.to_str()) {
                Some(n) => n.to_string(),
                None => continue,
            };
            if !allowed.contains(&name.as_str()) {
                continue; // present on disk but not part of the shipped roster
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("voice {name}: {e}"))?;
            voices.insert(name.clone(), VoicePack::from_bytes(&bytes, &name)?);
        }
        if voices.is_empty() {
            return Err("kokoro: no voices found".into());
        }
        Ok(Self {
            session: Mutex::new(session),
            voices,
        })
    }

    /// Synthesize IPA `phonemes` in `voice`, returning 24 kHz mono PCM.
    ///
    /// `speed` is passed to the model rather than applied by resampling, so pitch is
    /// preserved — the graph takes it as an input.
    pub fn synthesize(&self, phonemes: &str, voice: &str, speed: f32) -> Result<Vec<f32>, String> {
        let pack = self
            .voices
            .get(voice)
            .ok_or_else(|| format!("unknown kokoro voice: {voice}"))?;
        let (ids, _dropped) = tokenize(phonemes);
        // Two boundary tokens and nothing between them is silence, not audio.
        if ids.len() <= 2 {
            return Ok(Vec::new());
        }
        // FAIL LOUDLY AND SPECIFICALLY, rather than letting ORT report a shape error
        // from inside the BERT encoder. A caller that has not split its text is the
        // only way to get here, and the previous message named an Expand node, which
        // says nothing about the actual cause: the text is too long for one pass.
        if ids.len() > MAX_TOKENS {
            return Err(format!(
                "{} tokens exceeds kokoro's {MAX_TOKENS}-token context; split the text \
                 before synthesizing",
                ids.len()
            ));
        }
        let style = pack.style_for(ids.len()).to_vec();
        let n = ids.len();
        let input_ids =
            Tensor::from_array(([1usize, n], ids)).map_err(|e| format!("input_ids: {e}"))?;
        let style_t = Tensor::from_array(([1usize, STYLE_DIM], style))
            .map_err(|e| format!("style: {e}"))?;
        let speed_t = Tensor::from_array(([1usize], vec![speed.clamp(0.5, 2.0)]))
            .map_err(|e| format!("speed: {e}"))?;

        let mut sess = self.session.lock().unwrap();
        let outputs = sess
            .run(ort::inputs![
                "input_ids" => input_ids,
                "style" => style_t,
                "speed" => speed_t,
            ])
            .map_err(|e| format!("kokoro run: {e}"))?;
        let (_, wav) = outputs["waveform"]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("waveform: {e}"))?;
        Ok(wav.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocab_has_no_duplicate_chars_or_ids() {
        let mut chars: Vec<char> = VOCAB.iter().map(|(c, _)| *c).collect();
        let n = chars.len();
        chars.sort_unstable();
        chars.dedup();
        assert_eq!(chars.len(), n, "duplicate char in VOCAB");
        let mut ids: Vec<i64> = VOCAB.iter().map(|(_, i)| *i).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate id in VOCAB");
        assert_eq!(n, 115, "vocab size must match the model's tokenizer.json");
    }

    #[test]
    fn tokenize_wraps_in_boundaries_and_drops_only_unknowns() {
        let (ids, dropped) = tokenize("həlˈO");
        assert_eq!(ids.first(), Some(&0));
        assert_eq!(ids.last(), Some(&0));
        assert!(dropped.is_empty(), "dropped {dropped:?}");
        // h ə l ˈ O  → 5 symbols plus two boundaries
        assert_eq!(ids.len(), 7);
        // An emoji is not a phoneme; it must be reported, not silently mapped.
        let (_, dropped) = tokenize("hə🙂");
        assert_eq!(dropped, vec!['🙂']);
    }

    #[test]
    fn style_row_is_selected_by_token_count_and_clamped() {
        let pack = VoicePack(vec![0.0; STYLE_ROWS * STYLE_DIM]);
        // len 7 (5 phonemes + 2 boundaries) → row 5.
        assert_eq!(pack.style_for(7).len(), STYLE_DIM);
        // Absurdly long input must clamp to the last row, not panic.
        assert_eq!(pack.style_for(100_000).len(), STYLE_DIM);
        // Degenerate short input must not underflow.
        assert_eq!(pack.style_for(0).len(), STYLE_DIM);
    }

    #[test]
    fn voice_pack_rejects_a_wrong_sized_file() {
        assert!(VoicePack::from_bytes(&[0u8; 16], "bad").is_err());
        assert!(VoicePack::from_bytes(&vec![0u8; STYLE_ROWS * STYLE_DIM * 4], "ok").is_ok());
    }
}
