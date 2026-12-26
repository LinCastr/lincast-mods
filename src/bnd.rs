//! BND4, the container of ELDEN RING's files: the tables of regulation.bin, and the texts of a language. The format was
//! learned from SoulsFormats.

use anyhow::{Context, Result, bail};
use std::collections::HashMap;

pub fn array<const N: usize>(b: &[u8], at: usize) -> Result<[u8; N]> {
    let end = at.checked_add(N).context("bad offset")?;
    Ok(b.get(at..end).with_context(|| tr!("the file ends too early", "o arquivo termina antes da hora"))?.try_into()?)
}

pub fn u32_at(b: &[u8], at: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(array(b, at)?) as usize)
}

pub fn u64_at(b: &[u8], at: usize) -> Result<usize> {
    usize::try_from(u64::from_le_bytes(array(b, at)?)).context("bad offset")
}

pub fn set<const N: usize>(b: &mut [u8], at: usize, v: [u8; N]) {
    b[at..at + N].copy_from_slice(&v);
}

pub fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(16), 0);
}

/// Text up to its end, in bytes of one or two.
pub fn text_at(b: &[u8], at: usize, wide: bool) -> Result<Vec<u8>> {
    let b = b.get(at..).context("bad offset")?;
    if wide {
        return Ok(b.as_chunks::<2>().0.iter().take_while(|c| **c != [0, 0]).flatten().copied().collect());
    }
    Ok(b.iter().take_while(|c| **c != 0).copied().collect())
}

pub fn utf16(b: &[u8]) -> String {
    String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())
}

/// A file of the container: where its header is, and its data.
struct File {
    header: usize,
    name: String,
    data: std::ops::Range<usize>,
}

pub struct Bnd {
    raw: Vec<u8>,
    files: Vec<File>,
    /// Where the size without compression and the offset are in the header of a file.
    plain_size: Option<usize>,
    offset: (usize, bool),
}

impl Bnd {
    pub fn read(raw: Vec<u8>) -> Result<Bnd> {
        let unknown = || tr!("the app doesn't know this kind of file", "o app não conhece este tipo de arquivo");
        if !raw.starts_with(b"BND4") {
            bail!("{}", unknown());
        }
        array::<0x40>(&raw, 0)?;
        // Big endian, or the bits the other way around: files of other games.
        if raw.get(9..11) != Some(&[0, 1]) || array::<8>(&raw, 0x10)? != 0x40u64.to_le_bytes() || raw.get(0x30) != Some(&1) {
            bail!("{}", unknown());
        }
        let format = raw[0x31].reverse_bits();
        let (ids, names, long, sizes) = (format & 2 != 0, format & 0b1100 != 0, format & 0x10 != 0, format & 0x20 != 0);
        let at_offset = 0x10 + if sizes { 8 } else { 0 };
        let at_name = at_offset + if long { 8 } else { 4 } + if ids { 4 } else { 0 };
        let size = u64_at(&raw, 0x20)?;
        if format & 1 != 0 || !names || size != at_name + 4 {
            bail!("{}", unknown());
        }
        let mut files = Vec::new();
        for i in 0..u32_at(&raw, 0xC)? {
            let header = 0x40 + i * size;
            let start = if long { u64_at(&raw, header + at_offset)? } else { u32_at(&raw, header + at_offset)? };
            let data = start..start.checked_add(u64_at(&raw, header + 8)?).context("bad offset")?;
            raw.get(data.clone()).context("bad offset")?;
            // The bits of the flags are the other way around: this one is "compressed".
            if raw.get(header).is_none_or(|f| f & 0x80 != 0) {
                bail!("{}", unknown());
            }
            files.push(File { header, name: utf16(&text_at(&raw, u32_at(&raw, header + at_name)?, true)?), data });
        }
        Ok(Bnd { raw, files, plain_size: sizes.then_some(0x10), offset: (at_offset, long) })
    }

    /// The same container with other data in the place of some files.
    pub fn write(&self, new: &HashMap<usize, Vec<u8>>) -> Result<Vec<u8>> {
        let mut out = self.raw.get(..u64_at(&self.raw, 0x28)?).context("bad offset")?.to_vec();
        for (i, f) in self.files.iter().enumerate() {
            let data = new.get(&i).map_or(&self.raw[f.data.clone()], |v| v);
            if !data.is_empty() {
                pad(&mut out);
            }
            let (at, size) = (out.len() as u64, data.len() as u64);
            out.extend(data);
            set(&mut out, f.header + 8, size.to_le_bytes());
            if let Some(p) = self.plain_size {
                set(&mut out, f.header + p, size.to_le_bytes());
            }
            match self.offset {
                (o, true) => set(&mut out, f.header + o, at.to_le_bytes()),
                (o, false) => set(&mut out, f.header + o, u32::try_from(at)?.to_le_bytes()),
            }
        }
        Ok(out)
    }

    /// Name of each file with this extension, in lowercase and without it → its place.
    pub fn places(&self, extension: &str) -> HashMap<String, usize> {
        self.files.iter().enumerate().filter_map(|(i, f)| Some((last(&f.name).to_lowercase().strip_suffix(extension)?.to_string(), i))).collect()
    }

    /// The name with its letter case, without the extension.
    pub fn title(&self, i: usize) -> String {
        let n = last(&self.files[i].name);
        n.rsplit_once('.').map_or(n, |(n, _)| n).to_string()
    }

    pub fn data(&self, i: usize) -> &[u8] {
        &self.raw[self.files[i].data.clone()]
    }

    #[cfg(test)]
    pub fn raw(&self) -> &[u8] {
        &self.raw
    }
}

fn last(name: &str) -> &str {
    name.rsplit(['\\', '/']).next().unwrap_or_default()
}

/// A container with these files, as the game writes it.
#[cfg(test)]
pub fn container(version: &str, files: &[(&str, Vec<u8>)]) -> Bnd {
    let mut raw = vec![0; 0x40 + files.len() * 0x24];
    raw[..4].copy_from_slice(b"BND4");
    (raw[0xA], raw[0x30], raw[0x31]) = (1, 1, 0x74);
    set(&mut raw, 0xC, (files.len() as u32).to_le_bytes());
    set(&mut raw, 0x10, 0x40u64.to_le_bytes());
    raw[0x18..0x20].copy_from_slice(version.as_bytes());
    set(&mut raw, 0x20, 0x24u64.to_le_bytes());
    for (i, (name, _)) in files.iter().enumerate() {
        let at = raw.len() as u32;
        set(&mut raw, 0x40 + i * 0x24, [0x40, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
        set(&mut raw, 0x40 + i * 0x24 + 0x20, at.to_le_bytes());
        raw.extend(format!("N:\\GR\\data\\{name}\0").encode_utf16().flat_map(u16::to_le_bytes));
    }
    let end = raw.len() as u64;
    set(&mut raw, 0x28, end.to_le_bytes());
    let empty = Bnd::read(raw).unwrap();
    let new = files.iter().enumerate().map(|(i, (_, d))| (i, d.clone())).collect();
    Bnd::read(empty.write(&new).unwrap()).unwrap()
}
