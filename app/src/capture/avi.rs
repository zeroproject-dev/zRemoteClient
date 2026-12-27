//! Single MJPEG stream. See https://learn.microsoft.com/windows/win32/directshow/avi-riff-file-reference
use std::{
    fs::File,
    io::{self, BufWriter, Seek, SeekFrom, Write},
};

pub(super) const FPS: u32 = 10;
const MAX_SIZE: u64 = 1_900_000_000;
const HEADER: u32 = 224;
const MJPG: u32 = u32::from_le_bytes(*b"MJPG");

pub(super) struct Video {
    out: BufWriter<File>,
    size: [u32; 2],
    bytes: u32,
    index: Vec<(u32, u32)>,
    largest: u32,
}
fn words(w: &mut impl Write, values: &[u32]) -> io::Result<()> {
    for v in values {
        w.write_all(&v.to_le_bytes())?;
    }
    Ok(())
}
impl Video {
    pub(super) fn new(file: File, size: [u32; 2]) -> io::Result<Self> {
        let mut video = Self {
            out: BufWriter::new(file),
            size,
            bytes: 0,
            index: vec![],
            largest: 0,
        };
        video.header(false)?;
        Ok(video)
    }
    fn header(&mut self, finalized: bool) -> io::Result<()> {
        let [w, h] = self.size;
        let n = self.index.len() as u32;
        let length = HEADER + self.bytes + if finalized { 8 + 16 * n } else { 0 };
        let out = &mut self.out;
        out.seek(SeekFrom::Start(0))?;
        out.write_all(b"RIFF")?;
        words(out, &[length - 8])?;
        out.write_all(b"AVI LIST")?;
        words(out, &[192])?;
        out.write_all(b"hdrlavih")?;
        words(
            out,
            &[
                56,
                1_000_000 / FPS,
                self.largest * FPS,
                0,
                if finalized { 16 } else { 0 },
                n,
                0,
                1,
                self.largest,
                w,
                h,
                0,
                0,
                0,
                0,
            ],
        )?;
        out.write_all(b"LIST")?;
        words(out, &[116])?;
        out.write_all(b"strlstrh")?;
        words(out, &[56])?;
        out.write_all(b"vids")?;
        words(
            out,
            &[
                MJPG,
                0,
                0,
                0,
                1,
                FPS,
                0,
                n,
                self.largest,
                u32::MAX,
                0,
                0,
                w | (h << 16),
            ],
        )?;
        out.write_all(b"strf")?;
        words(
            out,
            &[40, 40, w, h, 1 | (24 << 16), MJPG, w * h * 3, 0, 0, 0, 0],
        )?;
        out.write_all(b"LIST")?;
        words(out, &[4 + self.bytes])?;
        out.write_all(b"movi")?;
        Ok(())
    }
    // A zero-size video chunk holds the previous image at a constant time base.
    pub(super) fn push(&mut self, data: &[u8]) -> io::Result<bool> {
        let n = data.len() as u32;
        if HEADER as u64 + self.bytes as u64 + data.len() as u64 + 32 + 16 * self.index.len() as u64
            > MAX_SIZE
            || self.index.len() >= 24 * 3600 * FPS as usize
        {
            return Ok(false);
        }
        self.out.write_all(b"00dc")?;
        words(&mut self.out, &[n])?;
        self.out.write_all(data)?;
        if n % 2 == 1 {
            self.out.write_all(&[0])?
        }
        self.index.push((4 + self.bytes, n));
        self.bytes += 8 + n + (n % 2);
        self.largest = self.largest.max(n);
        // Periodic checkpoints keep a long capture playable after an interrupted exit.
        if self.index.len().is_multiple_of(10 * FPS as usize) {
            self.header(false)?;
            self.out
                .seek(SeekFrom::Start(u64::from(HEADER + self.bytes)))?;
        }
        Ok(true)
    }
    pub(super) fn finish(mut self) -> io::Result<()> {
        self.out.write_all(b"idx1")?;
        words(&mut self.out, &[16 * self.index.len() as u32])?;
        for &(offset, n) in &self.index {
            self.out.write_all(b"00dc")?;
            words(&mut self.out, &[if n == 0 { 0 } else { 16 }, offset, n])?;
        }
        self.header(true)?;
        self.out.flush()?;
        self.out.get_ref().sync_data()
    }
}
