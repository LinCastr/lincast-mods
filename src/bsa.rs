//! Reads the archives of Bethesda's games: .bsa (Oblivion to Skyrim SE) and .ba2 (Fallout 4 and
//! Starfield). Only reading: the app puts files loose in the game folder.

use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// More than any file of a game: what a broken archive may claim.
const LIMIT: usize = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Packing {
    Zlib,
    /// Skyrim SE: the block has a header of its own.
    Lz4Frame,
    /// Starfield.
    Lz4,
}

/// A piece of the archive: where, size there and size out (0: not compressed).
type Piece = (u64, usize, usize);

#[derive(Debug)]
enum Entry {
    /// Each piece one after the other. `named`: the name comes before the data.
    Plain { at: Piece, packed: bool, named: bool },
    Pieces { head: Vec<u8>, pieces: Vec<Piece> },
}

pub struct Archive {
    file: File,
    packing: Packing,
    entries: HashMap<String, Entry>,
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n).context("the archive ends too early")?;
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into()?))
    }
}

/// The names in these archives are in the Windows code page; what matters is that both sides of a
/// comparison are read the same way.
fn name(b: &[u8]) -> String {
    let text = match std::str::from_utf8(b) {
        Ok(t) => t.to_string(),
        Err(_) => b.iter().map(|c| *c as char).collect(),
    };
    key(&text)
}

fn key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

pub fn is_archive(path: &str) -> bool {
    let l = path.to_lowercase();
    l.ends_with(".bsa") || l.ends_with(".ba2")
}

impl Archive {
    pub fn open(p: &Path) -> Result<Archive> {
        let mut file = File::open(p)?;
        let mut magic = [0; 4];
        file.read_exact(&mut magic)?;
        file.rewind()?;
        match &magic {
            b"BSA\0" => bsa(file),
            b"BTDX" => ba2(file),
            _ => bail!("unknown kind of archive"),
        }
    }

    /// Was the file put together from pieces (textures of a .ba2)? Its header is then a new one.
    pub fn is_rebuilt(&self, path: &str) -> bool {
        matches!(self.entries.get(&key(path)), Some(Entry::Pieces { head, .. }) if !head.is_empty())
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        let e = self.entries.get(&key(path)).with_context(|| format!("not in the archive: {path}"))?;
        let mut get = |at: u64, len: usize| -> Result<Vec<u8>> {
            if len > LIMIT {
                bail!("the archive has a wrong size");
            }
            self.file.seek(SeekFrom::Start(at))?;
            let mut b = vec![0; len];
            self.file.read_exact(&mut b)?;
            Ok(b)
        };
        match e {
            Entry::Plain { at: (at, len, _), packed, named } => {
                let all = get(*at, *len)?;
                let mut b = Bytes(&all);
                if *named {
                    let n = b.u8()?;
                    b.take(n as usize)?;
                }
                if !packed {
                    return Ok(b.0.to_vec());
                }
                let size = b.u32()? as usize;
                unpack(self.packing, b.0, size)
            }
            Entry::Pieces { head, pieces } => {
                let mut out = head.clone();
                for (at, len, size) in pieces {
                    let b = get(*at, *len)?;
                    if *size == 0 { out.extend(b) } else { out.extend(unpack(self.packing, &b, *size)?) }
                }
                Ok(out)
            }
        }
    }
}

fn unpack(p: Packing, b: &[u8], size: usize) -> Result<Vec<u8>> {
    if size > LIMIT {
        bail!("the archive has a wrong size");
    }
    let mut out = Vec::new();
    match p {
        Packing::Zlib => {
            flate2::read::ZlibDecoder::new(b).take(size as u64 + 1).read_to_end(&mut out)?;
        }
        Packing::Lz4Frame => {
            lz4_flex::frame::FrameDecoder::new(b).take(size as u64 + 1).read_to_end(&mut out)?;
        }
        Packing::Lz4 => out = lz4_flex::block::decompress(b, size)?,
    }
    if out.len() != size {
        bail!("the file in the archive is damaged");
    }
    Ok(out)
}

/// Reads from the start as much as the lists of names and files take.
fn head(file: &mut File, len: u64) -> Result<Vec<u8>> {
    let len = len.min(file.metadata()?.len());
    if len > LIMIT as u64 {
        bail!("the archive has a wrong size");
    }
    let mut b = vec![0; len as usize];
    file.rewind()?;
    file.read_exact(&mut b)?;
    Ok(b)
}

fn bsa(mut file: File) -> Result<Archive> {
    let first = head(&mut file, 36)?;
    let mut b = Bytes(first.get(4..).unwrap_or(&[]));
    let (version, start, flags, folders, files, folder_names, file_names) = (b.u32()?, b.u32()?, b.u32()?, b.u32()?, b.u32()?, b.u32()?, b.u32()?);
    if !(103..=105).contains(&version) {
        bail!("unknown version of .bsa: {version}");
    }
    let big = version == 105;
    let record = if big { 24 } else { 16 };
    let len = start as u64 + folders as u64 * (record + 1) + folder_names as u64 + files as u64 * 16 + file_names as u64;
    let all = head(&mut file, len)?;
    let mut dirs = Bytes(all.get(start as usize..).context("the archive ends too early")?);
    let mut counts = Vec::new();
    for _ in 0..folders {
        dirs.u64()?;
        counts.push(dirs.u32()?);
        dirs.take(if big { 12 } else { 4 })?;
    }
    let mut found = Vec::new();
    for n in counts {
        let mut dir = String::new();
        if flags & 1 != 0 {
            let len = dirs.u8()? as usize;
            dir = name(dirs.take(len)?.strip_suffix(b"\0").unwrap_or(&[]));
        }
        for _ in 0..n {
            dirs.u64()?;
            let (size, at) = (dirs.u32()?, dirs.u32()?);
            found.push((dir.clone(), size, at));
        }
    }
    if flags & 2 == 0 {
        bail!("the .bsa has no names");
    }
    let mut names = dirs.0.split(|c| *c == 0);
    let mut entries = HashMap::new();
    for (dir, size, at) in found {
        let n = name(names.next().context("the archive ends too early")?);
        let path = if dir.is_empty() || dir == "." { n } else { format!("{dir}/{n}") };
        // This bit says that the file is the opposite of the rest.
        let packed = (flags & 4 != 0) != (size & 0x4000_0000 != 0);
        entries.insert(path, Entry::Plain { at: (at as u64, (size & 0x3fff_ffff) as usize, 0), packed, named: version >= 104 && flags & 0x100 != 0 });
    }
    Ok(Archive { file, packing: if big { Packing::Lz4Frame } else { Packing::Zlib }, entries })
}

fn ba2(mut file: File) -> Result<Archive> {
    let first = head(&mut file, 36)?;
    let mut b = Bytes(first.get(4..).unwrap_or(&[]));
    let (version, kind, count, names_at) = (b.u32()?, b.take(4)?.to_vec(), b.u32()?, b.u64()?);
    let mut packing = Packing::Zlib;
    let start = match version {
        1 | 7 | 8 => 24,
        2 => 32,
        3 => {
            b.u64()?;
            if b.u32()? == 3 {
                packing = Packing::Lz4;
            }
            36
        }
        _ => bail!("unknown version of .ba2: {version}"),
    };
    // The names are at the end; the list of files is at the start, of a size that depends on it.
    let all_names = {
        let len = file.metadata()?.len().saturating_sub(names_at);
        if names_at == 0 || len > LIMIT as u64 {
            bail!("the .ba2 has no names");
        }
        file.seek(SeekFrom::Start(names_at))?;
        let mut v = vec![0; len as usize];
        file.read_exact(&mut v)?;
        v
    };
    let textures = match kind.as_slice() {
        b"GNRL" => false,
        b"DX10" => true,
        _ => bail!("unknown kind of .ba2"),
    };
    // A texture has at most a few pieces of 24 bytes.
    let all = head(&mut file, start + count as u64 * if textures { 24 + 24 * 255 } else { 36 })?;
    let (mut b, mut names) = (Bytes(&all[start as usize..]), Bytes(&all_names));
    let mut entries = HashMap::new();
    for _ in 0..count {
        b.take(12)?;
        let e = if textures {
            let (_, chunks, _) = (b.u8()?, b.u8()?, b.u16()?);
            let (height, width, mips, format, cube, _) = (b.u16()?, b.u16()?, b.u8()?, b.u8()?, b.u8()?, b.u8()?);
            let mut pieces = Vec::new();
            for _ in 0..chunks {
                let (at, packed, size) = (b.u64()?, b.u32()? as usize, b.u32()? as usize);
                b.take(8)?;
                pieces.push(if packed == 0 { (at, size, 0) } else { (at, packed, size) });
            }
            Entry::Pieces { head: dds(width as u32, height as u32, mips as u32, format, cube & 1 == 1), pieces }
        } else {
            b.u32()?;
            let (at, packed, size) = (b.u64()?, b.u32()? as usize, b.u32()? as usize);
            b.u32()?;
            Entry::Pieces { head: Vec::new(), pieces: vec![if packed == 0 { (at, size, 0) } else { (at, packed, size) }] }
        };
        let len = names.u16()? as usize;
        entries.insert(name(names.take(len)?), e);
    }
    Ok(Archive { file, packing, entries })
}

/// The header of a .dds file, which .ba2 archives leave out. `format`: the number in DXGI.
fn dds(width: u32, height: u32, mips: u32, format: u8, cube: bool) -> Vec<u8> {
    // The formats from before DX10 have a name; bits of the others are in an extra header.
    let old: Option<&[u8; 4]> = match format {
        71 => Some(b"DXT1"),
        74 => Some(b"DXT3"),
        77 => Some(b"DXT5"),
        80 => Some(b"BC4U"),
        83 => Some(b"BC5U"),
        _ => None,
    };
    let blocks = width.div_ceil(4).max(1) * height.div_ceil(4).max(1);
    let (flag, linear) = match format {
        70..=72 | 79..=81 => (0x8_0000, blocks * 8),
        73..=78 | 82..=84 | 94..=99 => (0x8_0000, blocks * 16),
        // R8 and the like, 16 bits, and everything else as 32.
        60..=65 => (8, width),
        48..=59 | 85 | 86 => (8, width * 2),
        9..=22 => (8, width * 8),
        1..=4 => (8, width * 16),
        _ => (8, width * 4),
    };
    let mut h: Vec<u32> = vec![u32::from_le_bytes(*b"DDS "), 124, 0x1007 | flag | if mips > 1 { 0x2_0000 } else { 0 }, height, width, linear, 1, mips];
    h.extend([0; 11]);
    h.extend([32, 4, u32::from_le_bytes(*old.unwrap_or(b"DX10")), 0, 0, 0, 0, 0]);
    h.extend([0x1000 | if mips > 1 { 0x40_0008 } else { 0 } | if cube { 8 } else { 0 }, if cube { 0xfe00 } else { 0 }, 0, 0, 0]);
    if old.is_none() {
        h.extend([format as u32, 3, if cube { 4 } else { 0 }, 1, 0]);
    }
    h.into_iter().flat_map(u32::to_le_bytes).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    /// A .bsa like Skyrim SE's, with one compressed file for each (folder, name, content).
    pub fn make(version: u32, files: &[(&str, &str, &[u8])]) -> Vec<u8> {
        let big = version == 105;
        let (mut dirs, mut blocks, mut names, mut data) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let dir_names: usize = files.iter().map(|f| f.0.len() + 1).sum();
        let name_len: usize = files.iter().map(|f| f.1.len() + 1).sum();
        let base = 36 + files.len() * (if big { 24 } else { 16 } + 1 + 16) + dir_names + name_len;
        for (dir, file, content) in files {
            let packed = if big {
                let mut e = lz4_flex::frame::FrameEncoder::new(Vec::new());
                e.write_all(content).unwrap();
                e.finish().unwrap()
            } else {
                let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                e.write_all(content).unwrap();
                e.finish().unwrap()
            };
            dirs.extend(0u64.to_le_bytes());
            dirs.extend(1u32.to_le_bytes());
            dirs.extend(vec![0; if big { 12 } else { 4 }]);
            blocks.push(dir.len() as u8 + 1);
            blocks.extend(dir.bytes().chain([0]));
            blocks.extend(0u64.to_le_bytes());
            let at = base + data.len();
            data.push(1);
            data.push(b'n');
            data.extend((content.len() as u32).to_le_bytes());
            data.extend(&packed);
            blocks.extend((packed.len() as u32 + 6).to_le_bytes());
            blocks.extend((at as u32).to_le_bytes());
            names.extend(file.bytes().chain([0]));
        }
        let n = files.len() as u32;
        let head = [version, 36, 1 | 2 | 4 | 0x100, n, n, dir_names as u32, name_len as u32, 0];
        [b"BSA\0".to_vec(), head.into_iter().flat_map(u32::to_le_bytes).collect(), dirs, blocks, names, data].concat()
    }

    fn open(tag: &str, b: &[u8]) -> Result<Archive> {
        let p = std::env::temp_dir().join(format!("lin-mods-bsa-{tag}-{}", std::process::id()));
        std::fs::write(&p, b)?;
        let a = Archive::open(&p);
        std::fs::remove_file(p)?;
        a
    }

    #[test]
    fn reads_bsa_files() {
        for v in [104, 105] {
            let b = make(v, &[(r"textures\sky", "A.dds", b"aaaaaaaaaaaaaaaaaaaa"), ("meshes", "b.nif", b"b")]);
            let mut a = open(&format!("a{v}"), &b).unwrap();
            assert_eq!(a.read(r"Textures\Sky\a.DDS").unwrap(), b"aaaaaaaaaaaaaaaaaaaa");
            assert_eq!(a.read("meshes/b.nif").unwrap(), b"b");
            assert!(a.read("nope").is_err());
            assert!(open(&format!("b{v}"), &b[..60]).is_err());
        }
    }

    #[test]
    fn reads_ba2_files_and_textures() {
        let zip = |c: &[u8]| {
            let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(c).unwrap();
            e.finish().unwrap()
        };
        let names = |n: &str| [(n.len() as u16).to_le_bytes().to_vec(), n.as_bytes().to_vec()].concat();
        let head = |kind: &[u8], at: usize| [b"BTDX".as_slice(), &1u32.to_le_bytes(), kind, &1u32.to_le_bytes(), &(at as u64).to_le_bytes()].concat();
        let d = zip(b"hello hello hello");
        let entry = [vec![0; 16], 60u64.to_le_bytes().to_vec(), (d.len() as u32).to_le_bytes().to_vec(), 17u32.to_le_bytes().to_vec(), vec![0; 4]].concat();
        let b = [head(b"GNRL", 60 + d.len()), entry, d, names(r"Scripts\A.pex")].concat();
        assert_eq!(open("c", &b).unwrap().read("scripts/a.pex").unwrap(), b"hello hello hello");

        // 8x4 in BC1: 16 bytes, in two pieces.
        let chunk = |at: u64, packed: usize| [at.to_le_bytes().to_vec(), (packed as u32).to_le_bytes().to_vec(), 8u32.to_le_bytes().to_vec(), vec![0; 8]].concat();
        let d = zip(&[7; 8]);
        let entry = [vec![0; 13], vec![2, 24, 0, 4, 0, 8, 0, 1, 71, 0, 8], chunk(96, 0), chunk(104, d.len())].concat();
        let b = [head(b"DX10", 104 + d.len()), entry, vec![9; 8], d, names("t.dds")].concat();
        let mut a = open("d", &b).unwrap();
        let t = a.read("t.dds").unwrap();
        assert!(a.is_rebuilt("T.dds"));
        assert_eq!((t.len(), &t[..4], &t[84..88], &t[128..]), (144, b"DDS ".as_slice(), b"DXT1".as_slice(), [[9; 8], [7; 8]].concat().as_slice()));
        assert_eq!(dds(4, 4, 1, 98, false).len(), 148);
    }
}
