//! The archives of ELDEN RING (Data0.bdt and the others), where the game's own texts and events are. Next to each one is
//! a .bhd with the list of its files, encrypted with a key that the game has the public half of. The formats were
//! learned from SoulsFormats and fstools-rs, and the keys come from Smithbox: see `packaging/eldenring.py`.

use crate::bnd::{array, u32_at, u64_at};
use aes::Aes128;
use anyhow::{Context, Result, bail};
use cbc::cipher::{BlockDecrypt, KeyInit};
use num_bigint::BigUint;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

/// One in each line: name, modulus and exponent. The files that mods change are more often in the first ones.
const KEYS: &str = include_str!("../assets/eldenring-keys.txt");
/// Bytes of a piece of the list, before and after.
const CODED: usize = 256;
const PLAIN: usize = 255;
/// No text or event comes near this size, packed.
const BIG: usize = 256 << 20;

/// The game knows a file by this number.
fn name(path: &str) -> u64 {
    path.bytes().fold(0, |n, c| n.wrapping_mul(0x85).wrapping_add(c.to_ascii_lowercase().into()))
}

struct Entry {
    size: usize,
    /// Without what was added to fill the last block.
    plain: usize,
    at: u64,
    key: [u8; 16],
    /// Which parts are encrypted.
    parts: Vec<(usize, usize)>,
}

fn decode(b: &[u8], modulus: &BigUint, exponent: &BigUint) -> Vec<u8> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let piece = |b: &[u8]| {
        let v = BigUint::from_bytes_be(b).modpow(exponent, modulus).to_bytes_be();
        let mut out = vec![0; PLAIN.saturating_sub(v.len())];
        out.extend(&v[v.len().saturating_sub(PLAIN)..]);
        out
    };
    let many = b.len().div_ceil(CODED).div_ceil(threads).max(1) * CODED;
    std::thread::scope(|s| {
        let work: Vec<_> = b.chunks(many).map(|part| s.spawn(move || part.chunks(CODED).flat_map(piece).collect::<Vec<u8>>())).collect();
        work.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    })
}

/// The files with these numbers in the list of an archive.
fn find(list: &[u8], wanted: &[u64]) -> Result<HashMap<u64, Entry>> {
    // Little endian.
    if array::<5>(list, 0)? != *b"BHD5\xFF" {
        bail!("{}", tr!("the app doesn't know this kind of file", "o app não conhece este tipo de arquivo"));
    }
    let (count, start) = (u32_at(list, 0x10)?, u32_at(list, 0x14)?);
    let mut out = HashMap::new();
    // A file is in the group that its number says.
    for w in wanted.iter().filter(|_| count > 0) {
        let group = start + (*w % count as u64) as usize * 8;
        let (files, at) = (u32_at(list, group)?, u32_at(list, group + 4)?);
        for f in (0..files).map(|i| at + i * 40) {
            if u64::from_le_bytes(array(list, f)?) != *w {
                continue;
            }
            let secret = u64_at(list, f + 32)?;
            let (mut key, mut parts) = ([0; 16], Vec::new());
            if secret != 0 {
                key = array(list, secret)?;
                for i in 0..u32_at(list, secret + 16)? {
                    let at = secret + 20 + i * 16;
                    let (a, b) = (i64::from_le_bytes(array(list, at)?), i64::from_le_bytes(array(list, at + 8)?));
                    // A part that isn't used says -1.
                    if let (Ok(a), Ok(b)) = (a.try_into(), b.try_into()) {
                        parts.push((a, b));
                    }
                }
            }
            out.insert(*w, Entry { size: u32_at(list, f + 8)?, plain: u32_at(list, f + 12)?, at: u64_at(list, f + 16)? as u64, key, parts });
        }
    }
    Ok(out)
}

fn read_entry(archive: &fs::File, e: &Entry) -> Result<Vec<u8>> {
    if e.size > BIG {
        bail!("bad size");
    }
    let mut data = vec![0; e.size];
    archive.read_exact_at(&mut data, e.at)?;
    let cipher = Aes128::new(&e.key.into());
    for (a, b) in &e.parts {
        for block in data.get_mut(*a..*b).context("bad offset")?.as_chunks_mut::<16>().0 {
            cipher.decrypt_block(block.into());
        }
    }
    if (1..e.size).contains(&e.plain) {
        data.truncate(e.plain);
    }
    Ok(data)
}

/// What the archives in this folder are: it changes when the game does.
pub fn mark(dir: &Path) -> String {
    let one = |l: &str| {
        let m = fs::metadata(dir.join(format!("{}.bhd", l.split(' ').next()?))).ok()?;
        Some(format!("{} {}", m.len(), m.mtime()))
    };
    KEYS.lines().filter_map(one).collect::<Vec<_>>().join(", ")
}

/// Files of the game, by their path in it ("/msg/engus/item.msgbnd.dcx"). The ones that no archive has aren't in the
/// answer.
pub fn read(dir: &Path, paths: &[String]) -> Result<HashMap<String, Vec<u8>>> {
    read_with(dir, paths, KEYS)
}

fn read_with(dir: &Path, paths: &[String], keys: &str) -> Result<HashMap<String, Vec<u8>>> {
    let mut left: HashMap<u64, &String> = paths.iter().map(|p| (name(p), p)).collect();
    let (mut out, mut there) = (HashMap::new(), false);
    for l in keys.lines() {
        let parts: Vec<&str> = l.split(' ').collect();
        let [archive, modulus, exponent] = parts[..] else { bail!("bad key") };
        let list = dir.join(format!("{archive}.bhd"));
        if left.is_empty() || !list.is_file() {
            continue;
        }
        there = true;
        let number = |t: &str| BigUint::parse_bytes(t.as_bytes(), 16).context("bad key");
        let list = decode(&fs::read(&list)?, &number(modulus)?, &number(exponent)?);
        let found = find(&list, &left.keys().copied().collect::<Vec<_>>()).with_context(|| format!("{archive}.bhd"))?;
        let data = fs::File::open(dir.join(format!("{archive}.bdt")))?;
        for (id, e) in found {
            if let Some(p) = left.remove(&id) {
                out.insert(p.clone(), read_entry(&data, &e).with_context(|| format!("{archive}.bdt"))?);
            }
        }
    }
    if !there {
        bail!("{}", tr!("the game's archives (Data0.bhd) aren't there", "os arquivos do jogo (Data0.bhd) não estão lá"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cbc::cipher::BlockEncrypt;

    #[test]
    fn the_keys_can_be_read() {
        let lines: Vec<Vec<&str>> = KEYS.lines().map(|l| l.split(' ').collect()).collect();
        assert_eq!(lines.iter().map(|l| l[0]).collect::<Vec<_>>(), ["Data0", "Data1", "Data2", "Data3", "DLC"]);
        for l in lines {
            assert_eq!(BigUint::parse_bytes(l[1].as_bytes(), 16).unwrap().bits(), 2048);
            assert!(BigUint::parse_bytes(l[2].as_bytes(), 16).unwrap().bit(0));
        }
    }

    /// An archive with two files, one of them with its start encrypted. The key is p·q of two primes near 2^1024.
    #[test]
    fn finds_and_opens_a_file() {
        let dir = std::env::temp_dir().join(format!("linmods-archive-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // 2^1023 + 1155 and 2^1024 - 105 are the first and the last primes of 1024 bits.
        let one = BigUint::from(1u8);
        let (p, q) = ((&one << 1023u32) + 1155u32, (&one << 1024u32) - 105u32);
        let (n, phi, e) = (&p * &q, (&p - 1u32) * (&q - 1u32), BigUint::from(65537u32));
        let d = e.modinv(&phi).unwrap();

        let (a, b) = ("/msg/engus/a.dcx".to_string(), "/event/common.dcx".to_string());
        let mut data: Vec<u8> = (0..64).collect();
        let key = [9; 16];
        for block in data[..32].as_chunks_mut::<16>().0 {
            Aes128::new(&key.into()).encrypt_block(block.into());
        }
        data.extend([7; 16]);
        fs::write(dir.join("Data0.bdt"), &data).unwrap();
        let mut list = b"BHD5\xFF\0\0\0\x01\0\0\0".to_vec();
        let int = |l: &mut Vec<u8>, v: u32| l.extend(v.to_le_bytes());
        let long = |l: &mut Vec<u8>, v: i64| l.extend(v.to_le_bytes());
        [0, 1, 0x1C, 0].into_iter().for_each(|v| int(&mut list, v));
        assert_eq!(list.len(), 0x1C);
        int(&mut list, 2);
        int(&mut list, 0x24);
        for (path, size, plain, at, secret) in [(&a, 64, 60, 0, 0x24 + 80), (&b, 16, 0, 64, 0)] {
            list.extend(name(path).to_le_bytes());
            int(&mut list, size);
            int(&mut list, plain);
            [at, 0, secret].into_iter().for_each(|v| long(&mut list, v));
        }
        list.extend(key);
        int(&mut list, 2);
        [0, 32, -1, -1].into_iter().for_each(|v| long(&mut list, v));
        list.resize(list.len().next_multiple_of(PLAIN), 0);
        let coded: Vec<u8> = list.chunks(PLAIN).flat_map(|c| {
            let v = BigUint::from_bytes_be(c).modpow(&d, &n).to_bytes_be();
            [vec![0; CODED - v.len()], v].concat()
        }).collect();
        fs::write(dir.join("Data0.bhd"), coded).unwrap();

        let missing = "/event/none.dcx".to_string();
        let keys = format!("Data0 {n:x} {e:x}\n");
        let got = read_with(&dir, &[a.clone(), b.clone(), missing], &keys).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[&a], (0..60).collect::<Vec<u8>>());
        assert_eq!(got[&b], [7; 16]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_are_numbers() {
        assert_eq!(name("/A"), u64::from(b'/') * 0x85 + u64::from(b'a'));
    }
}
