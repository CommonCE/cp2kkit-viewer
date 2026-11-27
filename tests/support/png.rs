//! Test-only reader for the PNG and DEFLATE subset emitted by the viewer.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("cp2kkit-png-test-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("Cannot create test directory {}: {e}", path.display()),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Image {
    pub width: usize,
    pub height: usize,
    pub color_type: u8,
    pub pixels: Vec<u8>,
    #[allow(dead_code)] // Only the encoder unit tests inspect block selection.
    pub blocks: Vec<u8>,
}

impl Image {
    #[allow(dead_code)] // Only renderer integration tests inspect single pixels.
    pub fn pixel(&self, x: usize, y: usize) -> &[u8] {
        let bpp = if self.color_type == 2 { 3 } else { 4 };
        let i = (y * self.width + x) * bpp;
        &self.pixels[i..i + bpp]
    }
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().unwrap())
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

pub fn decode(bytes: &[u8]) -> Image {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let mut chunks = &bytes[8..];
    let mut header = None;
    let mut idat = Vec::new();
    loop {
        let n = be32(chunks) as usize;
        assert_eq!(crc32(&chunks[4..8 + n]), be32(&chunks[8 + n..]), "PNG CRC mismatch");
        let data = &chunks[8..8 + n];
        let kind = &chunks[4..8];
        chunks = &chunks[12 + n..];
        match kind {
            b"IHDR" => {
                assert!(header.is_none() && idat.is_empty());
                assert_eq!(n, 13);
                assert_eq!(data[8], 8);
                assert_eq!(&data[10..], &[0, 0, 0]);
                assert!(matches!(data[9], 2 | 6));
                header = Some((be32(data) as usize, be32(&data[4..]) as usize, data[9]));
            }
            b"IDAT" => {
                assert!(header.is_some());
                idat.extend_from_slice(data);
            }
            b"IEND" => {
                assert!(data.is_empty() && chunks.is_empty() && !idat.is_empty());
                break;
            }
            _ => panic!("Unexpected PNG chunk: {kind:?}"),
        }
    }
    let (width, height, color_type) = header.unwrap();
    assert!(width > 0 && height > 0);
    let bpp = if color_type == 2 { 3 } else { 4 };
    let stride = width * bpp;
    let (filtered, blocks) = inflate(&idat, (stride + 1) * height);
    let mut pixels: Vec<u8> = Vec::with_capacity(stride * height);
    for row in filtered.chunks_exact(stride + 1) {
        assert!(matches!(row[0], 0 | 1));
        for (i, &sample) in row[1..].iter().enumerate() {
            let left = if row[0] == 1 && i >= bpp { pixels[pixels.len() - bpp] } else { 0 };
            pixels.push(sample.wrapping_add(left));
        }
    }
    Image { width, height, color_type, pixels, blocks }
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: usize) -> usize {
        let mut value = 0;
        for shift in 0..n {
            value |= usize::from((self.data[self.pos / 8] >> (self.pos % 8)) & 1) << shift;
            self.pos += 1;
        }
        value
    }

    fn symbol(&mut self) -> usize {
        let mut code = 0;
        for n in 1..=9 {
            code = (code << 1) | self.read(1);
            match (n, code) {
                (7, 0..=23) => return 256 + code,
                (8, 48..=191) => return code - 48,
                (8, 192..=199) => return 280 + code - 192,
                (9, 400..=511) => return 144 + code - 400,
                _ => (),
            }
        }
        panic!("Invalid fixed Huffman code");
    }
}

fn inflate(zlib: &[u8], expected: usize) -> (Vec<u8>, Vec<u8>) {
    const LENGTHS: [usize; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35,
        43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    const EXTRA: [usize; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3,
        4, 4, 4, 4, 5, 5, 5, 5, 0];
    assert_eq!(&zlib[..2], &[0x78, 0x01]);
    let end = zlib.len() - 4;
    let mut bits = Bits { data: &zlib[2..end], pos: 0 };
    let mut bytes = Vec::with_capacity(expected);
    let mut blocks = Vec::new();
    loop {
        let final_block = bits.read(1) != 0;
        let kind = bits.read(2);
        blocks.push(kind as u8);
        match kind {
            0 => {
                bits.pos = bits.pos.div_ceil(8) * 8;
                let len = bits.read(16);
                assert_eq!(bits.read(16), len ^ 65535);
                assert!(bytes.len() + len <= expected);
                let start = bits.pos / 8;
                bytes.extend_from_slice(&bits.data[start..start + len]);
                bits.pos += len * 8;
            }
            1 => loop {
                match bits.symbol() {
                    literal @ 0..=255 => {
                        assert!(bytes.len() < expected);
                        bytes.push(literal as u8);
                    }
                    256 => break,
                    copy @ 257..=285 => {
                        let i = copy - 257;
                        let len = LENGTHS[i] + bits.read(EXTRA[i]);
                        assert!(copy != 284 || len < 258);
                        let code = (bits.read(5) as u8).reverse_bits() as usize >> 3;
                        assert!(code < 30);
                        let dist = if code < 4 { code + 1 } else {
                            let extra = code / 2 - 1;
                            ((2 + code % 2) << extra) + 1 + bits.read(extra)
                        };
                        assert!(dist <= bytes.len() && bytes.len() + len <= expected);
                        for _ in 0..len {
                            bytes.push(bytes[bytes.len() - dist]);
                        }
                    }
                    reserved => panic!("Reserved DEFLATE symbol {reserved}"),
                }
            },
            _ => panic!("Unexpected DEFLATE block type {kind}"),
        }
        if final_block {
            break;
        }
    }
    assert_eq!(bits.pos.div_ceil(8), bits.data.len());
    assert_eq!(bytes.len(), expected);
    let (mut a, mut b) = (1, 0);
    for &byte in &bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    assert_eq!((b << 16) | a, be32(&zlib[end..]), "Adler-32 mismatch");
    (bytes, blocks)
}
