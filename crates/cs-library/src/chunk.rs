//! Splitting text files into searchable chunks, and the compact embedding
//! encoding used in shared indexes.

use base64::Engine;
use serde::{Deserialize, Serialize};

/// Lines per chunk, and how far each window moves (the rest overlaps).
const WINDOW: usize = 40;
const STEP: usize = 34;
/// Longest chunk text kept (embedding models truncate long input anyway).
const MAX_CHARS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chunk {
    pub n: usize,
    /// 1-based, inclusive.
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Text worth indexing: valid UTF-8 without NUL bytes.
pub fn as_text(bytes: &[u8]) -> Option<&str> {
    if bytes.iter().take(8192).any(|b| *b == 0) {
        return None;
    }
    std::str::from_utf8(bytes).ok()
}

/// Overlapping line windows. Blank windows are skipped.
pub fn chunks(text: &str) -> Vec<Chunk> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < lines.len() {
        let end = (start + WINDOW).min(lines.len());
        let mut body = lines[start..end].join("\n");
        if body.len() > MAX_CHARS {
            let mut cut = MAX_CHARS;
            while !body.is_char_boundary(cut) {
                cut -= 1;
            }
            body.truncate(cut);
        }
        if !body.trim().is_empty() {
            out.push(Chunk {
                n: out.len(),
                start: start + 1,
                end,
                text: body,
            });
        }
        if end == lines.len() {
            break;
        }
        start += STEP;
    }
    out
}

/// int8 per dimension plus one scale: a quarter of the size of f32.
pub fn quantize(v: &[f32]) -> (String, f32) {
    let max = v
        .iter()
        .fold(0f32, |m, x| m.max(x.abs()))
        .max(f32::MIN_POSITIVE);
    let scale = max / 127.0;
    let bytes: Vec<u8> = v
        .iter()
        .map(|x| ((x / scale).round().clamp(-127.0, 127.0) as i8) as u8)
        .collect();
    (
        base64::engine::general_purpose::STANDARD.encode(bytes),
        scale,
    )
}

/// Back to a unit vector.
pub fn dequantize(b64: &str, scale: f32) -> Option<Vec<f32>> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let mut v: Vec<f32> = bytes.iter().map(|b| (*b as i8) as f32 * scale).collect();
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
    Some(v)
}

/// One line of a shared index file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexLine {
    pub n: usize,
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// Quantized embedding (base64 int8) and its scale.
    pub q: String,
    pub s: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_overlap_and_cover_the_file() {
        let text: String = (1..=100).map(|i| format!("line {i}\n")).collect();
        let c = chunks(&text);
        assert_eq!(c.len(), 3);
        assert_eq!((c[0].start, c[0].end), (1, 40));
        assert_eq!((c[1].start, c[1].end), (35, 74));
        assert_eq!((c[2].start, c[2].end), (69, 100));
        assert!(c[2].text.ends_with("line 100"));
        assert_eq!(chunks("short").len(), 1);
        assert!(chunks("\n\n\n").is_empty());
        let long = "é".repeat(5000);
        assert!(chunks(&long)[0].text.len() <= MAX_CHARS);
    }

    #[test]
    fn binary_is_not_text() {
        assert!(as_text(b"fn main() {}").is_some());
        assert!(as_text(b"\x89PNG\r\n\x1a\n\0\0").is_none());
        assert!(as_text(&[0xff, 0xfe, 0x41]).is_none());
    }

    #[test]
    fn quantization_keeps_direction() {
        let v: Vec<f32> = (0..384).map(|i| ((i as f32) * 0.37).sin()).collect();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let v: Vec<f32> = v.iter().map(|x| x / norm).collect();
        let (q, s) = quantize(&v);
        let back = dequantize(&q, s).unwrap();
        let cos: f32 = v.iter().zip(&back).map(|(a, b)| a * b).sum();
        assert!(cos > 0.999, "{cos}");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(q)
                .unwrap()
                .len(),
            384
        );
    }
}
