//! DCX, the compression that ELDEN RING puts around its files: Kraken for most of them, Zstandard in the
//! regulation.bin since Shadow of the Erdtree, and Deflate in the one from before.

use crate::bnd::array;
use anyhow::{Context, Result, bail};
use std::io::{Read, Write};

/// No file that the app joins comes near this size, unpacked.
const MAX: u64 = 512 * 1024 * 1024;
const START: usize = 0x4C;

pub fn is(b: &[u8]) -> bool {
    b.starts_with(b"DCX\0")
}

pub fn unpack(b: &[u8]) -> Result<Vec<u8>> {
    let how = array::<4>(b, 0x28)?;
    let (plain, size) = (u32::from_be_bytes(array(b, 0x1C)?), u32::from_be_bytes(array(b, 0x20)?) as usize);
    let data = b.get(START..START + size).context("bad size")?;
    let mut out = Vec::new();
    match &how {
        b"ZSTD" => drop(zstd::Decoder::new(data)?.take(MAX).read_to_end(&mut out)?),
        b"DFLT" => drop(flate2::read::ZlibDecoder::new(data).take(MAX).read_to_end(&mut out)?),
        b"KRAK" if u64::from(plain) <= MAX => {
            out.resize(plain as usize, 0);
            let done = oozextract::Extractor::new().read_from_slice(data, &mut out).map_err(|e| anyhow::anyhow!("Kraken: {e}"))?;
            if done != out.len() {
                bail!("{}", tr!("the file ends too early", "o arquivo termina antes da hora"));
            }
        }
        _ => bail!("{}", tr!("the app doesn't know this kind of file", "o app não conhece este tipo de arquivo")),
    }
    Ok(out)
}

/// For regulation.bin: the way that the game packs it today.
pub fn zstd(raw: &[u8]) -> Result<Vec<u8>> {
    const LEVEL: i32 = 15;
    wrap(raw, *b"ZSTD", LEVEL as u8, 0, &zstd::bulk::compress(raw, LEVEL)?)
}

/// For the other files: nothing free makes Kraken, and every version of the game reads this one.
pub fn deflate(raw: &[u8]) -> Result<Vec<u8>> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(raw)?;
    wrap(raw, *b"DFLT", 9, 15, &e.finish()?)
}

fn wrap(raw: &[u8], how: [u8; 4], level: u8, window: u8, data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + 0x60);
    let be = |out: &mut Vec<u8>, all: &[u32]| all.iter().for_each(|v| out.extend(v.to_be_bytes()));
    out.extend(b"DCX\0");
    be(&mut out, &[0x11000, 0x18, 0x24, 0x44, START as u32]);
    out.extend(b"DCS\0");
    be(&mut out, &[u32::try_from(raw.len())?, u32::try_from(data.len())?]);
    out.extend(b"DCP\0");
    out.extend(how);
    be(&mut out, &[0x20, u32::from(level) << 24, 0, u32::from(window) << 24, 0, 0x10100]);
    out.extend(b"DCA\0");
    be(&mut out, &[8]);
    out.extend(data);
    crate::bnd::pad(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let raw: Vec<u8> = (0..10_000u32).flat_map(|n| (n / 7).to_le_bytes()).collect();
        for packed in [zstd(&raw).unwrap(), deflate(&raw).unwrap()] {
            assert!(is(&packed) && packed.len() < raw.len() && packed.len().is_multiple_of(16));
            assert_eq!(unpack(&packed).unwrap(), raw);
            for n in [0, 0x30, 0x4B, 0x60, packed.len() / 2] {
                assert!(unpack(&packed[..n]).is_err());
            }
        }
    }
}
