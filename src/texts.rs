//! ELDEN RING's texts (msg/<language>/*.msgbnd.dcx): containers of .fmg files, each a list of number → text. This joins
//! the changes of several mods over the game's own, text by text. The first mod wins, and the app says so. The format
//! was learned from SoulsFormats.

use crate::bnd::{Bnd, array, set, text_at, u32_at, u64_at};
use crate::dcx;
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, HashMap};

/// The most numbers that a file can say it has: a broken one must not fill the memory.
const MANY: usize = 1 << 22;

/// Two mods that want different things in the same place.
#[derive(Debug, PartialEq)]
pub struct Clash {
    pub place: String,
    /// Places in the list of mods.
    pub wins: usize,
    pub loses: usize,
}

/// Number → text, in UTF-16. `None`: the number is there without a text.
type Texts = BTreeMap<i32, Option<Vec<u8>>>;

fn read(b: &[u8]) -> Result<Texts> {
    // Little endian, 64-bit offsets, UTF-16.
    if array::<4>(b, 0)? != [0, 0, 2, 0] || b.get(8) != Some(&1) {
        bail!("{}", tr!("the app doesn't know this kind of file", "o app não conhece este tipo de arquivo"));
    }
    let offsets = u64_at(b, 0x18)?;
    let mut out = Texts::new();
    for i in 0..u32_at(b, 0xC)? {
        let at = 0x28 + i * 16;
        let index = u32_at(b, at)?;
        let (first, last) = (i32::from_le_bytes(array(b, at + 4)?), i32::from_le_bytes(array(b, at + 8)?));
        for (n, id) in (first..=last).enumerate() {
            let place = (index + n).checked_mul(8).and_then(|p| p.checked_add(offsets)).context("bad offset")?;
            let text = u64_at(b, place)?;
            out.insert(id, if text == 0 { None } else { Some(text_at(b, text, true)?) });
            if out.len() > MANY {
                bail!("bad count");
            }
        }
    }
    Ok(out)
}

fn write(texts: &Texts) -> Vec<u8> {
    let mut groups: Vec<(usize, i32, i32)> = Vec::new();
    for (i, id) in texts.keys().enumerate() {
        match groups.last_mut() {
            Some((_, _, last)) if last.checked_add(1) == Some(*id) => *last = *id,
            _ => groups.push((i, *id, *id)),
        }
    }
    let offsets = 0x28 + groups.len() * 16;
    let mut out = vec![0; offsets + texts.len() * 8];
    (out[2], out[8]) = (2, 1);
    set(&mut out, 0xC, (groups.len() as u32).to_le_bytes());
    set(&mut out, 0x10, (texts.len() as u32).to_le_bytes());
    set(&mut out, 0x14, 0xFFu32.to_le_bytes());
    set(&mut out, 0x18, (offsets as u64).to_le_bytes());
    for (i, (index, first, last)) in groups.into_iter().enumerate() {
        set(&mut out, 0x28 + i * 16, (index as u32).to_le_bytes());
        set(&mut out, 0x2C + i * 16, first.to_le_bytes());
        set(&mut out, 0x30 + i * 16, last.to_le_bytes());
    }
    for (i, t) in texts.values().enumerate() {
        if let Some(t) = t {
            let at = out.len() as u64;
            set(&mut out, offsets + i * 8, at.to_le_bytes());
            out.extend(t);
            out.extend([0, 0]);
        }
    }
    let size = out.len() as u32;
    set(&mut out, 4, size.to_le_bytes());
    out
}

/// Tools write a number without a text in the two ways.
fn same(a: Option<&Vec<u8>>, b: Option<&Vec<u8>>) -> bool {
    a.map_or(&[][..], |t| t) == b.map_or(&[][..], |t| t)
}

/// The texts of the mods over the game's. A number that a mod doesn't have isn't one that it took out: mods made before
/// an update of the game don't have the new ones.
fn join(base: &Texts, mods: &[(usize, Texts)], name: &str, clashes: &mut Vec<Clash>) -> Texts {
    let mut out = base.clone();
    let mut by: HashMap<i32, usize> = HashMap::new();
    for (i, texts) in mods {
        for (id, t) in texts {
            if base.get(id).is_some_and(|old| same(old.as_ref(), t.as_ref())) {
                continue;
            }
            match by.get(id) {
                None => {
                    by.insert(*id, *i);
                    out.insert(*id, t.clone());
                }
                Some(w) if !same(out[id].as_ref(), t.as_ref()) => clashes.push(Clash { place: format!("{name} {id}"), wins: *w, loses: *i }),
                Some(_) => {}
            }
        }
    }
    out
}

/// The changes of the mods over the game's own file, all of them packed. The first mod wins.
pub fn merge(base: &[u8], mods: &[Vec<u8>]) -> Result<(Vec<u8>, Vec<Clash>)> {
    let open = |b: &[u8]| Bnd::read(if dcx::is(b) { dcx::unpack(b)? } else { b.to_vec() });
    let base = open(base)?;
    let mods = mods.iter().map(|m| open(m)).collect::<Result<Vec<_>>>()?;
    let places: Vec<HashMap<String, usize>> = mods.iter().map(|m| m.places(".fmg")).collect();
    let (mut new, mut clashes) = (HashMap::new(), Vec::new());
    let mut lists: Vec<(String, usize)> = base.places(".fmg").into_iter().collect();
    lists.sort();
    for (key, at) in lists {
        let other: Vec<(usize, &[u8])> = places.iter().enumerate().filter_map(|(i, p)| Some((i, mods[i].data(*p.get(&key)?)))).filter(|(_, d)| *d != base.data(at)).collect();
        if other.is_empty() {
            continue;
        }
        let name = base.title(at);
        let old = read(base.data(at)).with_context(|| name.clone())?;
        let texts = other.into_iter().map(|(i, d)| Ok((i, read(d).with_context(|| name.clone())?))).collect::<Result<Vec<_>>>()?;
        new.insert(at, write(&join(&old, &texts, &name, &mut clashes)));
    }
    Ok((dcx::deflate(&base.write(&new)?)?, clashes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(all: &[(i32, &str)]) -> Texts {
        all.iter().map(|(id, t)| (*id, (!t.is_empty()).then(|| t.encode_utf16().flat_map(u16::to_le_bytes).collect()))).collect()
    }

    fn file(all: &[(i32, &str)]) -> Vec<u8> {
        dcx::deflate(crate::bnd::container("07D7R6\0\0", &[("GoodsName.fmg", write(&texts(all))), ("Other.fmg", write(&texts(&[(1, "x")])))]).raw()).unwrap()
    }

    fn goods(packed: &[u8]) -> Texts {
        let b = Bnd::read(dcx::unpack(packed).unwrap()).unwrap();
        read(b.data(b.places(".fmg")["goodsname"])).unwrap()
    }

    #[test]
    fn reads_what_it_writes() {
        let t = texts(&[(-1, "a"), (1, "Maçã"), (2, ""), (3, "c"), (9, "d"), (i32::MAX, "z")]);
        let b = write(&t);
        assert!(read(&b).unwrap() == t);
        assert_eq!(u32_at(&b, 0xC).unwrap(), 4, "groups of numbers in a row");
        for n in 0..b.len() {
            let _ = read(&b[..n]);
        }
    }

    #[test]
    fn joins_by_number_and_the_first_wins() {
        let base = file(&[(1, "one"), (2, "two"), (3, ""), (4, "new in the update")]);
        let a = file(&[(1, "one"), (2, "TWO"), (3, ""), (10, "sword")]);
        let b = file(&[(1, "uno"), (2, "dos"), (3, ""), (10, "sword"), (11, "axe")]);
        let (out, clashes) = merge(&base, &[a, b]).unwrap();
        assert!(goods(&out) == texts(&[(1, "uno"), (2, "TWO"), (3, ""), (4, "new in the update"), (10, "sword"), (11, "axe")]));
        assert_eq!(clashes, [Clash { place: "GoodsName 2".into(), wins: 0, loses: 1 }]);
    }
}
