//! Dependency-free PNG export (8-bit RGB/RGBA, non-interlaced).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const LENGTH_BASE: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67,
    83, 99, 115, 131, 163, 195, 227, 258,
];
const DIST_BASE: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513,
    769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    pending: u32,
    count: u8,
}

impl Bits {
    fn push(&mut self, value: u32, count: u8) {
        self.pending |= value << self.count;
        self.count += count;
        while self.count >= 8 {
            self.bytes.push(self.pending as u8);
            self.pending >>= 8;
            self.count -= 8;
        }
    }

    fn code(&mut self, value: u32, count: u8) {
        // Canonical Huffman codes transmit their most significant bit first.
        self.push(value.reverse_bits() >> (32 - count), count);
    }

    fn literal(&mut self, symbol: usize) {
        let (code, width) = match symbol {
            0..=143 => (0x30 + symbol, 8),
            144..=255 => (0x190 + symbol - 144, 9),
            256..=279 => (symbol - 256, 7),
            _ => (0xc0 + symbol - 280, 8),
        };
        self.code(code as u32, width);
    }

    fn copy(&mut self, length: usize, distance: usize) {
        let l = LENGTH_BASE.partition_point(|&base| base <= length) - 1;
        let d = DIST_BASE.partition_point(|&base| base <= distance) - 1;
        self.literal(257 + l);
        let le = if l == 28 { 0 } else { (l / 4).saturating_sub(1) as u8 };
        self.push((length - LENGTH_BASE[l]) as u32, le);
        self.code(d as u32, 5);
        self.push((distance - DIST_BASE[d]) as u32, (d / 2).saturating_sub(1) as u8);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count != 0 {
            self.bytes.push(self.pending as u8);
        }
        self.bytes
    }
}

fn hash(bytes: &[u8]) -> usize {
    let key = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
    (key.wrapping_mul(0x9e37_79b1) >> 16) as usize
}

fn fixed_deflate(data: &[u8], stored_len: usize) -> Option<Vec<u8>> {
    let mut bits = Bits::default();
    bits.push(0b011, 3); // Final block, fixed Huffman.
    let mut latest = vec![usize::MAX; 1 << 16];
    let mut pos = 0;
    while pos + 3 <= data.len() {
        if bits.bytes.len() >= stored_len {
            return None;
        }
        let slot = hash(&data[pos..]);
        let prev = std::mem::replace(&mut latest[slot], pos);
        if prev < pos && pos - prev <= 32768 && data[prev..prev + 3] == data[pos..pos + 3] {
            let mut len = 3;
            let limit = (data.len() - pos).min(258);
            while len < limit && data[prev + len] == data[pos + len] {
                len += 1;
            }
            bits.copy(len, pos - prev);
            for i in pos + 1..(pos + len).min(data.len() - 2) {
                latest[hash(&data[i..])] = i;
            }
            pos += len;
        } else {
            bits.literal(data[pos] as usize);
            pos += 1;
        }
    }
    for &byte in &data[pos..] {
        bits.literal(byte as usize);
    }
    bits.literal(256);
    let bytes = bits.finish();
    (bytes.len() < stored_len).then_some(bytes)
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let stored_len = data.len() + 5 * data.len().div_ceil(65535);
    let mut out = if let Some(fixed) = fixed_deflate(data, stored_len) {
        let mut out = Vec::with_capacity(fixed.len() + 6);
        out.extend([0x78, 0x01]);
        out.extend(fixed);
        out
    } else {
        let mut out = Vec::with_capacity(stored_len + 6);
        out.extend([0x78, 0x01]);
        let mut blocks = data.chunks(65535).peekable();
        while let Some(block) = blocks.next() {
            let len = block.len() as u16;
            out.push(u8::from(blocks.peek().is_none()));
            out.extend(len.to_le_bytes());
            out.extend((!len).to_le_bytes());
            out.extend(block);
        }
        out
    };
    let (mut a, mut b) = (1_u32, 0_u32);
    for block in data.chunks(5552) {
        for &byte in block {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    out.extend(((b << 16) | a).to_be_bytes());
    out
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(kind);
    out.extend(data);
    let mut crc = !0_u32;
    for &byte in kind.iter().chain(data) {
        crc = (crc >> 8) ^ CRC_TABLE[((crc as u8) ^ byte) as usize];
    }
    out.extend((!crc).to_be_bytes());
}

fn encode(width: u32, height: u32, pixels: &[u8], bpp: usize) -> Result<Vec<u8>, String> {
    if !(1..=0x7fff_ffff).contains(&width) || !(1..=0x7fff_ffff).contains(&height) {
        return Err("PNG dimensions must be in 1..=2147483647".into());
    }
    let len = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(bpp));
    if len != Some(pixels.len()) {
        return Err("PNG pixel buffer length does not match dimensions".into());
    }
    let filtered_len = pixels.len().checked_add(height as usize)
        .ok_or("PNG scanline size overflow")?;
    let mut filtered = Vec::new();
    filtered.try_reserve_exact(filtered_len).map_err(|e| format!("Cannot allocate PNG scanlines: {e}"))?;
    for row in pixels.chunks_exact(width as usize * bpp) {
        filtered.push(1);
        filtered.extend(&row[..bpp]);
        filtered.extend(row[bpp..].iter().zip(row).map(|(&curr, &left)| curr.wrapping_sub(left)));
    }
    let compressed = zlib(&filtered);
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = [0; 13];
    ihdr[..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = if bpp == 3 { 2 } else { 6 };
    chunk(&mut out, b"IHDR", &ihdr);
    for block in compressed.chunks(65536) {
        chunk(&mut out, b"IDAT", block);
    }
    chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

pub fn encode_png_rgb(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, String> {
    encode(width, height, rgb, 3)
}

pub fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    encode(width, height, rgba, 4)
}

fn parent(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

fn existing_target(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(meta)),
        Ok(_) => Err(format!("Refusing non-regular export target: {}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot inspect export target {}: {e}", path.display())),
    }
}

fn exists_error(path: &Path) -> String {
    format!("Export target already exists: {} (use --overwrite to replace it)", path.display())
}

pub fn validate_export_target(path: &Path, overwrite: bool, protected_inputs: &[PathBuf]) -> Result<(), String> {
    let name = path.file_name().ok_or("Export target must have a file name")?;
    let dir = parent(path);
    let canonical_dir = dir.canonicalize()
        .map_err(|e| format!("Cannot resolve export directory {}: {e}", dir.display()))?;
    if !canonical_dir.is_dir() {
        return Err(format!("Export parent is not a directory: {}", dir.display()));
    }
    let existing = existing_target(path)?;
    let canonical_target = if existing.is_some() {
        path.canonicalize().map_err(|e| format!("Cannot resolve export target {}: {e}", path.display()))?
    } else {
        canonical_dir.join(name)
    };
    for input in protected_inputs {
        let same_path = input.canonicalize().is_ok_and(|p| p == canonical_target);
        #[cfg(unix)]
        let same_inode = {
            use std::os::unix::fs::MetadataExt;
            existing.as_ref().is_some_and(|dst| {
                fs::metadata(input).is_ok_and(|src| (dst.dev(), dst.ino()) == (src.dev(), src.ino()))
            })
        };
        #[cfg(not(unix))]
        let same_inode = false;
        if same_path || same_inode {
            return Err(format!("Refusing to overwrite input file: {}", path.display()));
        }
    }
    if existing.is_some() && !overwrite {
        return Err(exists_error(path));
    }
    Ok(())
}

fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

fn write_new_file(path: &Path, mut file: File, bytes: &[u8]) -> Result<(), String> {
    let result = file.write_all(bytes).and_then(|()| file.flush());
    drop(file);
    if let Err(e) = result {
        let _ = fs::remove_file(path);
        return Err(format!("Cannot write {}: {e}", path.display()));
    }
    Ok(())
}

pub fn write_png_safely(path: &Path, png_bytes: &[u8], overwrite: bool, protected_inputs: &[PathBuf]) -> Result<(), String> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    validate_export_target(path, overwrite, protected_inputs)?;
    let (temp, file) = loop {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let temp = parent(path).join(format!(".cp2kkit-viewer-{}-{serial}.tmp", std::process::id()));
        if temp.file_name() == path.file_name() {
            continue;
        }
        match create_new(&temp) {
            Ok(file) => break (temp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Cannot create temporary PNG {}: {e}", temp.display())),
        }
    };
    write_new_file(&temp, file, png_bytes)?;
    if overwrite {
        let result = validate_export_target(path, true, protected_inputs).and_then(|()| {
            fs::rename(&temp, path).map_err(|e| format!("Cannot replace {}: {e}", path.display()))
        });
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        return result;
    }
    let result = fs::hard_link(&temp, path);
    let cleanup = fs::remove_file(&temp);
    match result {
        Ok(()) => cleanup.map_err(|e| format!("Cannot remove temporary PNG {}: {e}", temp.display())),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(exists_error(path)),
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {
            cleanup.map_err(|e| format!("Cannot remove temporary PNG {}: {e}", temp.display()))?;
            let file = create_new(path).map_err(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists { exists_error(path) }
                else { format!("Cannot create {}: {e}", path.display()) }
            })?;
            write_new_file(path, file, png_bytes)
        }
        Err(e) => Err(format!("Cannot publish PNG {}: {e}", path.display())),
    }
}

pub fn next_non_clobbering_export_path(input_path: Option<&Path>, dir: &Path) -> Result<PathBuf, String> {
    let prefix = input_path.and_then(Path::file_stem).map(|stem| {
        stem.to_string_lossy().replace(['/', '\\'], "")
    }).filter(|stem| !stem.is_empty()).map_or_else(|| "cp2kkit-viewer".into(), |stem| format!("{stem}-view"));
    for i in 1..=9999 {
        let candidate = dir.join(format!("{prefix}-{i:03}.png"));
        match fs::symlink_metadata(&candidate) {
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Err(e) => return Err(format!("Cannot inspect export candidate {}: {e}", candidate.display())),
        }
    }
    Err(format!("No unused PNG export name in {}", dir.display()))
}

#[cfg(test)]
#[path = "../tests/support/png.rs"]
mod test_support;

#[cfg(test)]
mod tests {
    use super::test_support::{TempDir, decode};
    use super::*;

    fn roundtrip(w: u32, h: u32, bpp: u8, pixels: &[u8]) -> Vec<u8> {
        let (png, color_type) = match bpp {
            3 => (encode_png_rgb(w, h, pixels), 2),
            4 => (encode_png_rgba(w, h, pixels), 6),
            _ => unreachable!(),
        };
        let image = decode(&png.unwrap());
        assert_eq!((image.width, image.height, image.color_type), (w as usize, h as usize, color_type));
        assert_eq!(image.pixels, pixels);
        image.blocks
    }

    #[test]
    fn exact_rgb_and_rgba_roundtrip() {
        roundtrip(1, 1, 3, &[4, 128, 231]);
        roundtrip(1, 1, 4, &[4, 128, 231, 0]);
        let alpha_ramp: Vec<_> = (0..=255_u8).flat_map(|a| [231, a, 128, a]).collect();
        roundtrip(256, 1, 4, &alpha_ramp);
    }

    #[test]
    fn compressible_images_use_fixed_huffman() {
        let (w, h) = (320, 96);
        let solid = [64, 128, 255].repeat((w * h) as usize);
        assert_eq!(roundtrip(w, h, 3, &solid), [1]);
        assert!(encode_png_rgb(w, h, &solid).unwrap().len() < solid.len() / 10);
        let gradient: Vec<_> = (0..h).flat_map(|y| (0..w).flat_map(move |x| {
            [(x + y) as u8, (x * 2) as u8, (y * 3) as u8]
        })).collect();
        let checkerboard: Vec<_> = (0..h).flat_map(|y| (0..w).flat_map(move |x| {
            let v = if (x / 8 + y / 8) % 2 == 0 { 0 } else { 255 };
            [v, 255 - v, v]
        })).collect();
        assert_eq!(roundtrip(w, h, 3, &gradient), [1]);
        assert_eq!(roundtrip(w, h, 3, &checkerboard), [1]);
    }

    #[test]
    fn incompressible_image_uses_multiple_stored_blocks() {
        let mut seed = 0x29ad_e90a_u32;
        let (w, h) = (257, 128);
        let pixels: Vec<_> = (0..w * h * 3).map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 24) as u8
        }).collect();
        assert!(pixels.len() > 70 * 1024);
        assert_eq!(roundtrip(w, h, 3, &pixels), [0, 0]);
    }

    #[test]
    fn rejects_invalid_dimensions_and_buffer_lengths() {
        assert!(encode_png_rgb(0, 1, &[]).is_err());
        assert!(encode_png_rgba(1, 0, &[]).is_err());
        assert!(encode_png_rgba(u32::MAX, u32::MAX, &[]).is_err());
        assert!(encode_png_rgb(1, 1, &[0; 2]).is_err());
        assert!(encode_png_rgba(1, 1, &[0; 5]).is_err());
    }

    #[test]
    fn validates_paths_and_preserves_existing_bytes() {
        let dir = TempDir::new();
        let out = dir.path().join("figure.png");
        assert!(validate_export_target(Path::new(""), false, &[]).is_err());
        assert!(validate_export_target(dir.path(), true, &[]).is_err());
        assert!(validate_export_target(&dir.path().join("missing/figure.png"), false, &[]).is_err());
        validate_export_target(&out, false, &[]).unwrap();
        write_png_safely(&out, b"first", false, &[]).unwrap();
        assert!(write_png_safely(&out, b"second", false, &[]).unwrap_err().contains("--overwrite"));
        assert_eq!(fs::read(&out).unwrap(), b"first");
        let protected = [dir.path().join("./figure.png")];
        assert!(validate_export_target(&out, true, &protected).is_err());
        assert!(write_png_safely(&out, b"second", true, &protected).is_err());
        assert_eq!(fs::read(&out).unwrap(), b"first");
        write_png_safely(&out, b"second", true, &[]).unwrap();
        assert_eq!(fs::read(&out).unwrap(), b"second");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_protected_file_aliases() {
        use std::os::unix::fs::symlink;
        let dir = TempDir::new();
        let input = dir.path().join("input.xyz");
        fs::write(&input, b"input data").unwrap();
        let symlink_path = dir.path().join("symlink.png");
        symlink(&input, &symlink_path).unwrap();
        assert!(validate_export_target(&symlink_path, true, &[]).is_err());
        assert!(write_png_safely(&symlink_path, b"PNG", true, &[]).is_err());
        let alias = dir.path().join("hardlink.png");
        fs::hard_link(&input, &alias).unwrap();
        assert!(validate_export_target(&alias, true, std::slice::from_ref(&input)).is_err());
        assert_eq!(fs::read(&input).unwrap(), b"input data");
    }

    #[cfg(unix)]
    #[test]
    fn unused_names_skip_files_and_dangling_links() {
        let dir = TempDir::new();
        let suggestion = || next_non_clobbering_export_path(Some(Path::new("inputs/slab.cube")), dir.path()).unwrap();
        assert_eq!(suggestion(), dir.path().join("slab-view-001.png"));
        fs::write(suggestion(), b"existing PNG").unwrap();
        std::os::unix::fs::symlink(dir.path().join("missing"), suggestion()).unwrap();
        assert_eq!(suggestion(), dir.path().join("slab-view-003.png"));
        assert_eq!(next_non_clobbering_export_path(None, dir.path()).unwrap(), dir.path().join("cp2kkit-viewer-001.png"));
    }
}
