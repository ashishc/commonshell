//! Local text-to-speech with Kokoro-82M, for the Video Editor plugin
//! (specs/commonshell-video-editor.md, R-TTS).
//!
//! Nothing is bundled: the model (86 MB), the English voices (28 x 522 KB) and
//! the CMUdict lexicon (3.6 MB) download on first use into
//! `<data_dir>/models/kokoro`, from pinned revisions, each checked by size and
//! SHA-256 before it is moved into place. Everything then runs on this machine.
//!
//! Text goes through `normalize` (numbers, money, abbreviations to words), then
//! the CMUdict-first English G2P in `g2p` (no espeak-ng: it is GPL), then the
//! ONNX graph in `kokoro`. The G2P is English only, so only the English voices
//! are offered.

mod g2p;
mod kokoro;
mod normalize;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Kokoro's output rate.
pub const SAMPLE_RATE: u32 = 24_000;
pub const DEFAULT_VOICE: &str = "af_heart";
/// The error `speak` gives before the download has finished.
pub const NOT_READY: &str = "the voice model isn't downloaded yet";

/// Silence between chunks of a long text.
const GAP_MS: u32 = 120;

#[derive(Clone, Debug, Serialize)]
pub struct Voice {
    pub id: String,
    pub name: String,
    /// "en-US" or "en-GB".
    pub language: String,
    /// "female" or "male".
    pub gender: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub ready: bool,
    pub downloading: bool,
    pub received: u64,
    pub total: u64,
    pub error: Option<String>,
}

// ── What to download ─────────────────────────────────────────────────────────

const HF_BASE: &str =
    "https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/1939ad2a8e416c0acfeecc08a694d14ef25f2231";
const MODEL_FILE: &str = "model_q8f16.onnx";
const MODEL: (&str, u64, &str) = (
    "onnx/model_q8f16.onnx",
    86_033_585,
    "04c658aec1b6008857c2ad10f8c589d4180d0ec427e7e6118ceb487e215c3cd0",
);
const LEXICON_FILE: &str = "cmudict.dict";
const LEXICON: (&str, u64, &str) = (
    "https://raw.githubusercontent.com/cmusphinx/cmudict/74790861f652b15e4ac49015a90074ad62a27690/cmudict.dict",
    3_618_488,
    "81917843c7f44ce2b094ac63873c2c7a4cf802040792c455ba3ca406891c3d22",
);
/// Every voice file: 510 style vectors x 256 f32.
const VOICE_BYTES: u64 = 522_240;

/// The English voices of Kokoro v1.0 with the SHA-256 the Hugging Face API
/// gives for each at the pinned revision.
const VOICES: &[(&str, &str)] = &[
    ("af_heart", "d583ccff3cdca2f7fae535cb998ac07e9fcb90f09737b9a41fa2734ec44a8f0b"),
    ("af_alloy", "c4a6b876047fd7fb472edf4ebd63cfac7c3b958a7cae7c106e8f038ca6308c45"),
    ("af_aoede", "4a004c33430762e2461eedb2013fad808ef4ab3121f5300f554476caf58d8361"),
    ("af_bella", "f69d836209b78eb8c66e75e3cda491e26ea838a3674257e9d4e5703cbaf55c8b"),
    ("af_jessica", "a240a5e3c15b43563d6e923bdca8ef5613a23471d9b77653694012435df23bd8"),
    ("af_kore", "9be5221b6a941c04b561959b8ff0b06e809444dcc4ab7e75a7b23606f691819e"),
    ("af_nicole", "cd2191ab31b914ed7b318416b0e4440fdf392ddad9106a060819aa600a64f59a"),
    ("af_nova", "18778272caa0d0eebaea251c35fd635f038434f9eee5e691d02a174bd328414f"),
    ("af_river", "00a2bcf82b1d86e8f19902ede58c65ccf6c0e43b44b7d74fad54e5d8933c9c30"),
    ("af_sarah", "4409fbc125afabacc615d94db5398d847006a737b0247d6892b7a9a0007a2f0a"),
    ("af_sky", "4435255c9744f3f31659e0d714ab7689bf65d9e77ec1cce060f083912614f0b9"),
    ("am_adam", "162b035ed91cfc48b6046982184c645f72edcdd1b82843347f605d7bf7b15716"),
    ("am_echo", "3968b92c3c4cd1c4416dbded36c13eaa388a90d5788d02a13e4d781f5f8cf3c3"),
    ("am_eric", "e8b5be17edd1e3636901ce7598baafe2dc8dd8ff707a0c23bf9e461add7e2832"),
    ("am_fenrir", "c27989f741f7ee34d273a39d8a595cc0837d35f5ced9a29b7cc162614616df43"),
    ("am_liam", "52403be32fd047c6a44517cb0bcd6b134f2a18baa73e70ef41651e0eab921ade"),
    ("am_michael", "1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1"),
    ("am_onyx", "da5d135b424164916d75a68ffb4c2abce3d7d5ccc82dd1ee6cf447ce286145e6"),
    ("am_puck", "fcf73c989033e9233e0b98713eca600c8c74dcc1614b37009d5450ff4a2274a0"),
    ("am_santa", "61150cf726ab6c5ed7a99f90a304f91f5a72c00c592e89ec94e5df11c319227a"),
    ("bf_alice", "08afa6ba24da61ea5e8efa139e5aadc938d83f0a6da5a900adaf763ac1da5573"),
    ("bf_emma", "669fe0647f9dd04fcab92f1439a40eeb4c8b4ab1f82e4996fe3d918ce4a63b73"),
    ("bf_isabella", "3754352c4aaa46d17f27654ab7518d65b62ad6163a0f55a5f4330c2da2c4e94f"),
    ("bf_lily", "5e0ee32ebe64a467124976b14e69590746f1c4ce41a12b587a50c862edfea335"),
    ("bm_daniel", "6b3194bbceffb746733cbc22c8f593dd44e401a71d53895a2dca891bc595a1e8"),
    ("bm_fable", "f889083196807b4adb15e9204252165f503b8d33d3982e681c52443c49d798f1"),
    ("bm_george", "c4b235a4c1f2cd3b939fed08b899ce9385638b763f7b73a59616c4fc9bd6c9bc"),
    ("bm_lewis", "b8f671cef828c30e66fdf0b0756a76bba58f6bb3398cbbf27058642acbcedb97"),
];

struct Asset {
    /// Path under `models_dir()`.
    local: String,
    url: String,
    size: u64,
    sha256: &'static str,
}

fn assets() -> Vec<Asset> {
    let mut v = vec![
        Asset { local: MODEL_FILE.into(), url: format!("{HF_BASE}/{}", MODEL.0), size: MODEL.1, sha256: MODEL.2 },
        Asset { local: LEXICON_FILE.into(), url: LEXICON.0.into(), size: LEXICON.1, sha256: LEXICON.2 },
    ];
    for (id, sha) in VOICES {
        v.push(Asset {
            local: format!("voices/{id}.bin"),
            url: format!("{HF_BASE}/voices/{id}.bin"),
            size: VOICE_BYTES,
            sha256: sha,
        });
    }
    v
}

/// The voices offered: Kokoro's English ones (static, no download needed).
pub fn voices() -> Vec<Voice> {
    VOICES
        .iter()
        .map(|(id, _)| {
            let (prefix, rest) = id.split_once('_').unwrap_or(("af", id));
            let mut name: Vec<char> = rest.chars().collect();
            if let Some(c) = name.first_mut() {
                *c = c.to_ascii_uppercase();
            }
            Voice {
                id: id.to_string(),
                name: name.into_iter().collect(),
                language: if prefix.starts_with('b') { "en-GB" } else { "en-US" }.into(),
                gender: if prefix.ends_with('m') { "male" } else { "female" }.into(),
            }
        })
        .collect()
}

fn is_voice(id: &str) -> bool {
    VOICES.iter().any(|(v, _)| *v == id)
}

/// `<cs_core::config::data_dir()>/models/kokoro`.
pub fn models_dir() -> Result<PathBuf> {
    Ok(cs_core::config::data_dir()?.join("models").join("kokoro"))
}

// ── Status and download ──────────────────────────────────────────────────────

static DOWNLOADING: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Progress {
    received: u64,
    error: Option<String>,
}

static PROGRESS: Mutex<Progress> = Mutex::new(Progress { received: 0, error: None });

fn progress() -> std::sync::MutexGuard<'static, Progress> {
    PROGRESS.lock().unwrap_or_else(|e| e.into_inner())
}

fn total_bytes() -> u64 {
    assets().iter().map(|a| a.size).sum()
}

fn sized(path: &Path, size: u64) -> bool {
    path.metadata().map(|m| m.len() == size).unwrap_or(false)
}

/// All files present with the right sizes (their hashes were checked when
/// they were downloaded).
fn ready_in(dir: &Path) -> bool {
    assets().iter().all(|a| sized(&dir.join(&a.local), a.size))
}

/// Bytes on disk so far, counting partial downloads.
fn received_in(dir: &Path) -> u64 {
    assets()
        .iter()
        .map(|a| {
            let p = dir.join(&a.local);
            if sized(&p, a.size) {
                a.size
            } else {
                part_path(&p).metadata().map(|m| m.len().min(a.size)).unwrap_or(0)
            }
        })
        .sum()
}

fn is_ready() -> bool {
    models_dir().map(|d| ready_in(&d)).unwrap_or(false)
}

/// Download progress and readiness (process-global).
pub fn status() -> Status {
    let total = total_bytes();
    let downloading = DOWNLOADING.load(Ordering::SeqCst);
    let p = progress();
    if downloading {
        return Status { ready: false, downloading, received: p.received, total, error: None };
    }
    let dir = models_dir().ok();
    let ready = dir.as_deref().is_some_and(ready_in);
    let received = if ready { total } else { dir.as_deref().map(received_in).unwrap_or(0) };
    Status { ready, downloading, received, total, error: if ready { None } else { p.error.clone() } }
}

/// Start the download on a background thread unless it is done or running.
pub fn prepare() {
    if is_ready() || DOWNLOADING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let _ = run_download();
    });
}

/// Download what is missing and wait for it (or for a download already running).
pub fn prepare_blocking() -> Result<()> {
    loop {
        if is_ready() {
            return Ok(());
        }
        if !DOWNLOADING.swap(true, Ordering::SeqCst) {
            // On its own thread: reqwest's blocking client may not run inside an
            // async runtime, and a caller (the MCP server) may be in one.
            return std::thread::spawn(run_download).join().map_err(|_| anyhow!("the download thread panicked"))?;
        }
        while DOWNLOADING.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(200));
        }
        if is_ready() {
            return Ok(());
        }
        if let Some(e) = progress().error.clone() {
            bail!(e);
        }
    }
}

/// The download itself. The caller has set `DOWNLOADING`; this clears it.
fn run_download() -> Result<()> {
    {
        let mut p = progress();
        p.error = None;
        p.received = 0;
    }
    let r = models_dir().and_then(|d| download_all(&d));
    if let Err(e) = &r {
        progress().error = Some(format!("{e:#}"));
    }
    DOWNLOADING.store(false, Ordering::SeqCst);
    r
}

fn part_path(path: &Path) -> PathBuf {
    path.with_file_name(format!("{}.part", path.file_name().unwrap_or_default().to_string_lossy()))
}

fn download_all(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir.join("voices")).with_context(|| format!("couldn't create {}", dir.display()))?;
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        // Per read, so a stalled connection fails instead of hanging.
        .timeout(Duration::from_secs(60))
        .build()?;
    let mut done = 0u64;
    for a in assets() {
        let path = dir.join(&a.local);
        if sized(&path, a.size) {
            done += a.size;
            progress().received = done;
            continue;
        }
        let _ = std::fs::remove_file(&path);
        // Each attempt resumes from the .part file, so a dropped connection loses
        // nothing; give up after three attempts in a row that make no progress.
        let mut stuck = 0;
        loop {
            let before = part_path(&path).metadata().map(|m| m.len()).unwrap_or(0);
            match fetch(&client, &a, &path, done) {
                Ok(()) => break,
                Err(e) => {
                    let after = part_path(&path).metadata().map(|m| m.len()).unwrap_or(0);
                    stuck = if after > before { 0 } else { stuck + 1 };
                    if stuck >= 3 {
                        return Err(e.context(format!("couldn't download {}", a.local)));
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
        }
        done += a.size;
        progress().received = done;
    }
    Ok(())
}

/// One attempt at one file: resume `.part` with a Range request, check the
/// size and SHA-256, then rename it into place.
fn fetch(client: &reqwest::blocking::Client, a: &Asset, path: &Path, done: u64) -> Result<()> {
    let part = part_path(path);
    let mut have = part.metadata().map(|m| m.len()).unwrap_or(0);
    if have > a.size {
        std::fs::remove_file(&part)?;
        have = 0;
    }
    if have < a.size {
        let mut req = client.get(&a.url);
        if have > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let mut resp = req.send()?;
        let status = resp.status();
        let mut file = if status == reqwest::StatusCode::PARTIAL_CONTENT && have > 0 {
            std::fs::OpenOptions::new().append(true).open(&part)?
        } else if status.is_success() {
            have = 0;
            std::fs::File::create(&part)?
        } else {
            bail!("{} answered {status}", a.url);
        };
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = resp.read(&mut buf)?;
            if n == 0 {
                break;
            }
            have += n as u64;
            if have > a.size {
                drop(file);
                let _ = std::fs::remove_file(&part);
                bail!("{} is larger than the expected {} bytes", a.local, a.size);
            }
            file.write_all(&buf[..n])?;
            progress().received = done + have;
        }
        file.flush()?;
        if have != a.size {
            bail!("{}: got {have} of {} bytes", a.local, a.size);
        }
    }
    let hash = sha256_file(&part)?;
    if hash != a.sha256 {
        let _ = std::fs::remove_file(&part);
        bail!("{} failed its checksum (got {hash})", a.local);
    }
    std::fs::rename(&part, path)?;
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// ── Synthesis ────────────────────────────────────────────────────────────────

struct Engine {
    kokoro: kokoro::KokoroEngine,
    lexicon: g2p::Lexicon,
}

/// Loaded once per process, on first use.
fn engine() -> Result<Arc<Engine>> {
    static ENGINE: OnceLock<Mutex<Option<Arc<Engine>>>> = OnceLock::new();
    let mut slot = ENGINE.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = slot.as_ref() {
        return Ok(e.clone());
    }
    let dir = models_dir()?;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let ids: Vec<&str> = VOICES.iter().map(|(id, _)| *id).collect();
    let kokoro = kokoro::KokoroEngine::load(&dir, threads, &ids).map_err(|e| anyhow!(e))?;
    let lexicon = g2p::Lexicon::load(&dir.join(LEXICON_FILE)).map_err(|e| anyhow!(e))?;
    let e = Arc::new(Engine { kokoro, lexicon });
    *slot = Some(e.clone());
    Ok(e)
}

/// Speak `text` in `voice` at `speed` (clamped to 0.5..=2.0), as mono f32
/// samples at [`SAMPLE_RATE`]. Long text is split into sentences (and those
/// into clauses when over the model's token limit), joined with short silences.
pub fn speak(text: &str, voice: &str, speed: f32) -> Result<Vec<f32>> {
    if !is_ready() {
        bail!(NOT_READY);
    }
    if !is_voice(voice) {
        bail!("unknown voice {voice:?}");
    }
    let speed = if speed.is_finite() { speed.clamp(0.5, 2.0) } else { 1.0 };
    let eng = engine()?;
    let lex = &eng.lexicon;
    let normalized = normalize::normalize(text);
    let pieces = chunks(&normalized, kokoro::MAX_TOKENS, |s| kokoro::tokenize(&lex.phonemize(s)).0.len());
    let gap = (SAMPLE_RATE * GAP_MS / 1000) as usize;
    let mut out = Vec::new();
    for piece in pieces {
        let ipa = lex.phonemize(&piece);
        let pcm = eng.kokoro.synthesize(&ipa, voice, speed).map_err(|e| anyhow!(e))?;
        if pcm.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.resize(out.len() + gap, 0.0);
        }
        out.extend_from_slice(&pcm);
    }
    Ok(out)
}

/// Split into sentences: after `.`, `!`, `?` or `…` (and any closing quotes or
/// brackets) followed by a space, and at line breaks. A piece with nothing to
/// say joins the one before it.
fn split_sentences(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |cur: &mut String, out: &mut Vec<String>| {
        let t = cur.trim();
        if !t.is_empty() {
            if t.chars().any(|c| c.is_alphanumeric()) {
                out.push(t.to_string());
            } else if let Some(last) = out.last_mut() {
                last.push_str(t);
            }
        }
        cur.clear();
    };
    let chars: Vec<char> = text.chars().collect();
    let mut cur = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            push(&mut cur, &mut out);
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
        if matches!(c, '.' | '!' | '?' | '…') {
            while i < chars.len() && matches!(chars[i], '.' | '!' | '?' | '"' | '\'' | '”' | '’' | ')') {
                cur.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() || chars[i].is_whitespace() {
                push(&mut cur, &mut out);
            }
        }
    }
    push(&mut cur, &mut out);
    out
}

/// Clause pieces, split after `,`, `;`, `:` and `—`.
fn split_clauses(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        cur.push(c);
        if matches!(c, ',' | ';' | ':' | '—') {
            if cur.trim().chars().any(|c| c.is_alphanumeric()) {
                out.push(cur.trim().to_string());
            }
            cur.clear();
        }
    }
    if cur.trim().chars().any(|c| c.is_alphanumeric()) {
        out.push(cur.trim().to_string());
    }
    out
}

/// Pieces of `text` that each fit in `cap` tokens (as counted by `toks`): one
/// per sentence, or clauses of a long sentence packed together, or words of a
/// long clause packed together. No word is lost.
fn chunks(text: &str, cap: usize, toks: impl Fn(&str) -> usize) -> Vec<String> {
    let mut out = Vec::new();
    for sentence in split_sentences(text) {
        if toks(&sentence) <= cap {
            out.push(sentence);
            continue;
        }
        let mut cur = String::new();
        for clause in split_clauses(&sentence) {
            let cand = if cur.is_empty() { clause.clone() } else { format!("{cur} {clause}") };
            if toks(&cand) <= cap {
                cur = cand;
                continue;
            }
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            if toks(&clause) <= cap {
                cur = clause;
                continue;
            }
            for w in clause.split_whitespace() {
                let cand = if cur.is_empty() { w.to_string() } else { format!("{cur} {w}") };
                if !cur.is_empty() && toks(&cand) > cap {
                    out.push(std::mem::take(&mut cur));
                    cur = w.to_string();
                } else {
                    cur = cand;
                }
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}

/// 16-bit PCM mono WAV.
pub fn wav_bytes(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&sample_rate.to_le_bytes());
    b.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    b.extend_from_slice(&2u16.to_le_bytes()); // block align
    b.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = if s.is_finite() { (s.clamp(-1.0, 1.0) * 32767.0).round() as i16 } else { 0 };
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_are_english_unique_and_include_the_default() {
        let v = voices();
        assert_eq!(v.len(), 28);
        assert!(v.iter().any(|x| x.id == DEFAULT_VOICE));
        let mut ids: Vec<_> = v.iter().map(|x| x.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 28);
        for x in &v {
            assert!(x.language == "en-US" || x.language == "en-GB", "{x:?}");
            assert!(x.gender == "female" || x.gender == "male", "{x:?}");
        }
        let h = v.iter().find(|x| x.id == "af_heart").unwrap();
        assert_eq!((h.name.as_str(), h.language.as_str(), h.gender.as_str()), ("Heart", "en-US", "female"));
        let g = v.iter().find(|x| x.id == "bm_george").unwrap();
        assert_eq!((g.name.as_str(), g.language.as_str(), g.gender.as_str()), ("George", "en-GB", "male"));
    }

    #[test]
    fn download_list_is_pinned_and_about_104_mb() {
        let a = assets();
        assert_eq!(a.len(), 30);
        for x in &a {
            assert!(x.url.starts_with("https://"), "{}", x.url);
            assert_eq!(x.sha256.len(), 64);
        }
        assert_eq!(total_bytes(), 86_033_585 + 3_618_488 + 28 * 522_240);
    }

    #[test]
    fn readiness_and_progress_come_from_the_files() {
        let t = tempfile::tempdir().unwrap();
        assert!(!ready_in(t.path()));
        assert_eq!(received_in(t.path()), 0);
        std::fs::create_dir_all(t.path().join("voices")).unwrap();
        std::fs::write(t.path().join("voices/af_heart.bin"), vec![0u8; VOICE_BYTES as usize]).unwrap();
        std::fs::write(t.path().join("cmudict.dict.part"), vec![0u8; 1000]).unwrap();
        assert_eq!(received_in(t.path()), VOICE_BYTES + 1000);
        assert!(!ready_in(t.path()));
    }

    #[test]
    fn checksum_of_a_file() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("x");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn wav_header_and_samples() {
        let w = wav_bytes(&[0.0, 1.0, -1.0, 2.0], SAMPLE_RATE);
        assert_eq!(w.len(), 44 + 8);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()), 36 + 8);
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes([w[22], w[23]]), 1);
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 24_000);
        assert_eq!(u16::from_le_bytes([w[34], w[35]]), 16);
        assert_eq!(&w[36..40], b"data");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 8);
        let s: Vec<i16> = w[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(s, vec![0, 32767, -32767, 32767]);
    }

    #[test]
    fn splits_sentences_keeping_closing_quotes() {
        let s = split_sentences("Hello there. \"Stop!\" she said. Version 2.5 is out\nNew line... ok?");
        assert_eq!(s, vec!["Hello there.", "\"Stop!\"", "she said.", "Version 2.5 is out", "New line...", "ok?"]);
        assert!(split_sentences("  \n ").is_empty());
    }

    #[test]
    fn chunks_fit_the_cap_and_keep_every_word() {
        let toks = |s: &str| s.chars().count() + 2;
        let text = "Short one. This sentence is long, it has clauses, and more clauses; then a very \
                    longwordwithoutanybreaksatallthatkeepsgoing here. End.";
        let out = chunks(text, 30, toks);
        for c in &out {
            // A single word longer than the cap can't be split further.
            assert!(toks(c) <= 30 || !c.contains(' '), "{c:?}");
        }
        let words = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(words(&out.join(" ")), words(text));
        assert_eq!(out[0], "Short one.");
        assert_eq!(out.last().unwrap(), "End.");
        // Short sentences stay one piece each.
        assert_eq!(chunks("One. Two.", 510, toks), vec!["One.", "Two."]);
    }

    #[test]
    fn common_words_phonemize_into_the_models_vocab() {
        const MINI: &str = "the DH AH0\nquick K W IH1 K\nvideo V IH1 D IY0 OW2\neditor EH1 D AH0 T ER0\n\
                            click K L IH1 K\nbutton B AH1 T AH0 N\nhundred HH AH1 N D R AH0 D\n";
        let lex = g2p::Lexicon::parse_dict(MINI);
        let text = normalize::normalize("Click the button: the video editor saves 100 clips, quickly!");
        let ipa = lex.phonemize(&text);
        let (ids, dropped) = kokoro::tokenize(&ipa);
        assert!(dropped.is_empty(), "{text:?} -> {ipa:?} dropped {dropped:?}");
        assert!(ids.len() > 20, "{ipa}");
        assert!(text.contains("one hundred"), "{text}");
    }

    /// Downloads ~104 MB into COMMONSHELL_HOME and speaks with two voices.
    ///
    ///   COMMONSHELL_HOME=$(mktemp -d) cargo test -p cs-tts -- --ignored --nocapture
    #[test]
    #[ignore]
    fn downloads_and_speaks() {
        let t0 = std::time::Instant::now();
        prepare_blocking().expect("download");
        println!("download+verify: {:.1}s into {}", t0.elapsed().as_secs_f32(), models_dir().unwrap().display());
        let s = status();
        assert!(s.ready && !s.downloading && s.received == s.total, "{s:?}");
        let text = "Welcome to the Commonshell video editor. In 2026, it costs $0 to narrate 3 scenes, \
                    and everything runs on your own machine.";
        for voice in [DEFAULT_VOICE, "bm_george"] {
            let t = std::time::Instant::now();
            let pcm = speak(text, voice, 1.0).expect("speak");
            let took = t.elapsed().as_secs_f32();
            let secs = pcm.len() as f32 / SAMPLE_RATE as f32;
            let rms = (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt();
            let out = std::env::temp_dir().join(format!("cs-tts-{voice}.wav"));
            std::fs::write(&out, wav_bytes(&pcm, SAMPLE_RATE)).unwrap();
            println!(
                "{voice}: {secs:.2}s audio in {took:.2}s (RTF {:.2}), rms {:.1} dBFS -> {}",
                took / secs,
                20.0 * rms.log10(),
                out.display()
            );
            assert!((4.0..20.0).contains(&secs), "{secs}");
            assert!(rms > 0.005, "silent");
        }
        let fast = speak("This is a quick test.", DEFAULT_VOICE, 2.0).unwrap().len();
        let slow = speak("This is a quick test.", DEFAULT_VOICE, 0.5).unwrap().len();
        assert!(slow > fast * 2, "speed has no effect: {slow} vs {fast}");
    }
}
