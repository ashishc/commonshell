//! A minimal QuickTime movie writer: JPEG frames (Motion JPEG) with their own
//! timing, streamed to disk as they come. QuickTime, VLC and `avconvert` read
//! it; on macOS `browse` converts it to H.264 MP4 when recording stops.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

/// Movie time units per second.
const TIMESCALE: u32 = 1000;
/// mdat sizes are 32-bit; stop well before.
pub const MAX_BYTES: u64 = 3_500_000_000;

pub struct MovieWriter {
    out: BufWriter<File>,
    path: PathBuf,
    width: u16,
    height: u16,
    /// Bytes of each frame, and when it was shown (ms from the start).
    sizes: Vec<u32>,
    times: Vec<u32>,
    offset: u64,
}

const FTYP: &[u8] = b"\x00\x00\x00\x14ftypqt  \x00\x00\x02\x00qt  ";

impl MovieWriter {
    pub fn create(path: &Path, width: u16, height: u16) -> Result<Self> {
        let mut out = BufWriter::new(File::create(path)?);
        out.write_all(FTYP)?;
        // mdat header; its size is filled in by `finish`.
        out.write_all(&[0, 0, 0, 0])?;
        out.write_all(b"mdat")?;
        Ok(Self {
            out,
            path: path.to_path_buf(),
            width,
            height,
            sizes: Vec::new(),
            times: Vec::new(),
            offset: FTYP.len() as u64 + 8,
        })
    }

    /// Add a frame shown `at_ms` after the start (times must not go back).
    pub fn frame(&mut self, jpeg: &[u8], at_ms: u32) -> Result<()> {
        if self.offset + jpeg.len() as u64 > MAX_BYTES {
            bail!("the recording is too large");
        }
        self.out.write_all(jpeg)?;
        self.sizes.push(jpeg.len() as u32);
        self.times.push(at_ms.max(self.times.last().copied().unwrap_or(0)));
        self.offset += jpeg.len() as u64;
        Ok(())
    }

    pub fn frames(&self) -> usize {
        self.sizes.len()
    }

    /// Write the index and close the file. The last frame lasts `end_ms - its time`.
    pub fn finish(mut self, end_ms: u32) -> Result<PathBuf> {
        if self.sizes.is_empty() {
            bail!("nothing was recorded");
        }
        let mdat_size = (self.offset - FTYP.len() as u64) as u32;
        // How long each frame stays on screen, run-length encoded for stts.
        let mut deltas: Vec<u32> = self.times.windows(2).map(|w| (w[1] - w[0]).max(1)).collect();
        deltas.push(end_ms.saturating_sub(*self.times.last().unwrap()).max(100));
        let duration: u32 = deltas.iter().sum();
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for d in deltas {
            match runs.last_mut() {
                Some((n, last)) if *last == d => *n += 1,
                _ => runs.push((1, d)),
            }
        }
        let first = FTYP.len() as u32 + 8;
        let offsets: Vec<u32> = self
            .sizes
            .iter()
            .scan(first, |at, &s| {
                let o = *at;
                *at += s;
                Some(o)
            })
            .collect();

        let moov = moov(self.width, self.height, duration, &runs, &self.sizes, &offsets);
        self.out.write_all(&moov)?;
        self.out.seek(SeekFrom::Start(FTYP.len() as u64))?;
        self.out.write_all(&mdat_size.to_be_bytes())?;
        self.out.flush()?;
        Ok(self.path)
    }
}

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 8);
    v.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    v.extend_from_slice(kind);
    v.extend_from_slice(body);
    v
}

fn atoms(kind: &[u8; 4], children: &[Vec<u8>]) -> Vec<u8> {
    atom(kind, &children.concat())
}

struct Body(Vec<u8>);

impl Body {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    fn u16(mut self, v: u16) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(mut self, v: &[u8]) -> Self {
        self.0.extend_from_slice(v);
        self
    }
    fn zeros(mut self, n: usize) -> Self {
        self.0.extend(std::iter::repeat_n(0, n));
        self
    }
    /// The identity transform.
    fn matrix(self) -> Self {
        self.u32(0x0001_0000).u32(0).u32(0).u32(0).u32(0x0001_0000).u32(0).u32(0).u32(0).u32(0x4000_0000)
    }
}

fn moov(width: u16, height: u16, duration: u32, runs: &[(u32, u32)], sizes: &[u32], offsets: &[u32]) -> Vec<u8> {
    let mvhd = Body::new()
        .u32(0) // version, flags
        .u32(0)
        .u32(0) // created, modified
        .u32(TIMESCALE)
        .u32(duration)
        .u32(0x0001_0000) // rate 1.0
        .u16(0x0100) // volume 1.0
        .zeros(10)
        .matrix()
        .zeros(24) // preview, poster, selection, current time
        .u32(2); // next track id
    let tkhd = Body::new()
        .u32(0x0000_0003) // enabled, in movie
        .u32(0)
        .u32(0)
        .u32(1) // track id
        .u32(0)
        .u32(duration)
        .zeros(8)
        .u16(0) // layer
        .u16(0) // alternate group
        .u16(0) // volume
        .u16(0)
        .matrix()
        .u32((width as u32) << 16)
        .u32((height as u32) << 16);
    let mdhd = Body::new().u32(0).u32(0).u32(0).u32(TIMESCALE).u32(duration).u16(0).u16(0);
    let handler =
        |kind: &[u8; 4], sub: &[u8; 4]| Body::new().u32(0).bytes(kind).bytes(sub).u32(0).u32(0).u32(0).u8(0).0;
    let vmhd = Body::new().u32(0x0000_0001).u16(0x0040).u16(0x8000).u16(0x8000).u16(0x8000);
    let dref = Body::new().u32(0).u32(1).bytes(&atom(b"alis", &Body::new().u32(1).0));
    let mut name = [0u8; 32];
    let label = b"Photo - JPEG";
    name[0] = label.len() as u8;
    name[1..=label.len()].copy_from_slice(label);
    let entry = Body::new()
        .zeros(6)
        .u16(1) // data reference
        .u16(0) // version
        .u16(0) // revision
        .u32(0) // vendor
        .u32(0) // temporal quality
        .u32(0x0000_0200) // spatial quality: normal
        .u16(width)
        .u16(height)
        .u32(72 << 16)
        .u32(72 << 16)
        .u32(0)
        .u16(1) // frames per sample
        .bytes(&name)
        .u16(24) // depth
        .u16(0xffff); // no color table
    let stsd = Body::new().u32(0).u32(1).bytes(&atom(b"jpeg", &entry.0));
    let mut stts = Body::new().u32(0).u32(runs.len() as u32);
    for &(n, d) in runs {
        stts = stts.u32(n).u32(d);
    }
    let stsc = Body::new().u32(0).u32(1).u32(1).u32(1).u32(1);
    let mut stsz = Body::new().u32(0).u32(0).u32(sizes.len() as u32);
    for &s in sizes {
        stsz = stsz.u32(s);
    }
    let mut stco = Body::new().u32(0).u32(offsets.len() as u32);
    for &o in offsets {
        stco = stco.u32(o);
    }
    let stbl = atoms(
        b"stbl",
        &[
            atom(b"stsd", &stsd.0),
            atom(b"stts", &stts.0),
            atom(b"stsc", &stsc.0),
            atom(b"stsz", &stsz.0),
            atom(b"stco", &stco.0),
        ],
    );
    let minf = atoms(
        b"minf",
        &[
            atom(b"vmhd", &vmhd.0),
            atom(b"hdlr", &handler(b"dhlr", b"alis")),
            atoms(b"dinf", &[atom(b"dref", &dref.0)]),
            stbl,
        ],
    );
    let mdia = atoms(b"mdia", &[atom(b"mdhd", &mdhd.0), atom(b"hdlr", &handler(b"mhlr", b"vide")), minf]);
    let trak = atoms(b"trak", &[atom(b"tkhd", &tkhd.0), mdia]);
    atoms(b"moov", &[atom(b"mvhd", &mvhd.0), trak])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_frames_and_an_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mov");
        let mut m = MovieWriter::create(&path, 4, 2).unwrap();
        m.frame(b"\xff\xd8one\xff\xd9", 0).unwrap();
        m.frame(b"\xff\xd8two!\xff\xd9", 100).unwrap();
        m.frame(b"\xff\xd8three\xff\xd9", 200).unwrap();
        m.finish(450).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
        let mdat = u32::from_be_bytes(bytes[20..24].try_into().unwrap()) as usize;
        assert_eq!(&bytes[24..28], b"mdat");
        assert_eq!(mdat, 8 + 7 + 8 + 9, "header plus the three frames");
        let moov = 20 + mdat;
        assert_eq!(&bytes[moov + 4..moov + 8], b"moov");
        assert_eq!(u32::from_be_bytes(bytes[moov..moov + 4].try_into().unwrap()) as usize, bytes.len() - moov);
        // Two frames of 100 ms, then the last until the end: 450 ms in all.
        let find = |tag: &[u8]| bytes.windows(4).position(|w| w == tag).unwrap();
        let stts = find(b"stts");
        let n = u32::from_be_bytes(bytes[stts + 8..stts + 12].try_into().unwrap());
        assert_eq!(n, 2);
        let mvhd = find(b"mvhd");
        assert_eq!(u32::from_be_bytes(bytes[mvhd + 20..mvhd + 24].try_into().unwrap()), 450);
        let stco = find(b"stco");
        assert_eq!(
            u32::from_be_bytes(bytes[stco + 12..stco + 16].try_into().unwrap()),
            28,
            "first frame right after the mdat header"
        );
    }
}
