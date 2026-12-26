//! ELDEN RING's regulation.bin: about 200 tables (weapons, enemies, prices) in one file, so two mods that change
//! different things replace each other whole. This reads it and joins the changes of several mods over the game's own,
//! field by field. Where two mods want different values for the same field, the mod higher in the list wins, and the
//! app says so.
//!
//! The file is AES-256-CBC (its first 16 bytes are the IV) over DCX (Zstandard) over BND4, a container of .param files.
//! The formats were learned from SoulsFormats, and the fields of the tables come from the definitions of Smithbox
//! (GPL-3.0-or-later, Vawser and contributors, https://github.com/vawser/Smithbox): see `packaging/eldenring.py`.

mod upgrade;

pub use upgrade::upgrade;

use crate::bnd::{Bnd, array, set, text_at, u64_at};
use crate::dcx;
use anyhow::{Context, Result, bail};
use cbc::cipher::block_padding::{NoPadding, Pkcs7};
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::sync::OnceLock;

/// The same in every copy of the game.
const KEY: [u8; 32] = [
    0x99, 0xBF, 0xFC, 0x36, 0x6A, 0x6B, 0xC8, 0xC6, 0xF5, 0x82, 0x7D, 0x09, 0x36, 0x02, 0xD6, 0x76, 0xC4, 0x28, 0x92, 0xA0, 0x1C, 0x20, 0x7F, 0xB0, 0x24, 0xD3, 0xAF, 0x4E, 0x49, 0x3F, 0xEF, 0x99,
];
/// Its rows with the same number only make sense together.
const GROUPED: &str = "randomappearparam";

pub struct Regulation {
    /// `None` when the file wasn't encrypted, which tools accept too.
    iv: Option<[u8; 16]>,
    packed: bool,
    /// Of the game that the file was made for: 11601000 is 1.16.1.
    pub version: u64,
    bnd: Bnd,
}

/// As the game shows it.
pub fn version_text(v: u64) -> String {
    format!("{}.{:02}.{}", v / 10_000_000, v / 100_000 % 100, v / 1000 % 100)
}

impl Regulation {
    pub fn read(bytes: &[u8]) -> Result<Regulation> {
        let (iv, plain) = if dcx::is(bytes) || bytes.starts_with(b"BND4") {
            (None, bytes.to_vec())
        } else {
            let iv = array::<16>(bytes, 0)?;
            let mut rest = bytes[16..].to_vec();
            rest.truncate(rest.len() / 16 * 16);
            cbc::Decryptor::<aes::Aes256>::new(&KEY.into(), &iv.into()).decrypt_padded_mut::<NoPadding>(&mut rest).map_err(|e| anyhow::anyhow!("{e}"))?;
            (Some(iv), rest)
        };
        let packed = dcx::is(&plain);
        let raw = if packed { dcx::unpack(&plain)? } else { plain };
        if !raw.starts_with(b"BND4") {
            bail!("{}", tr!("it isn't a regulation.bin of ELDEN RING", "não é um regulation.bin do ELDEN RING"));
        }
        let version = String::from_utf8_lossy(&array::<8>(&raw, 0x18)?).trim_end_matches('\0').parse().context("bad version")?;
        Ok(Regulation { iv, packed, version, bnd: Bnd::read(raw)? })
    }

    /// The same file with other tables in the place of some.
    fn write(&self, new: &HashMap<usize, Vec<u8>>) -> Result<Vec<u8>> {
        let out = self.bnd.write(new)?;
        let out = if self.packed { dcx::zstd(&out)? } else { out };
        let Some(iv) = self.iv else { return Ok(out) };
        let coded = cbc::Encryptor::<aes::Aes256>::new(&KEY.into(), &iv.into()).encrypt_padded_vec_mut::<Pkcs7>(&out);
        Ok([&iv[..], &coded].concat())
    }

    /// The same, to go on working with it.
    fn with(&self, new: &HashMap<usize, Vec<u8>>) -> Result<Regulation> {
        Ok(Regulation { iv: self.iv, packed: self.packed, version: self.version, bnd: Bnd::read(self.bnd.write(new)?)? })
    }

    /// Name of the table → its place.
    fn tables(&self) -> HashMap<String, usize> {
        self.bnd.places(".param")
    }

    /// The name with its letter case.
    fn title(&self, i: usize) -> String {
        self.bnd.title(i)
    }

    fn data(&self, i: usize) -> &[u8] {
        self.bnd.data(i)
    }
}

#[derive(Clone, PartialEq)]
struct Row {
    id: i32,
    name: Vec<u8>,
    data: Vec<u8>,
}

/// A .param file, in the only format that ELDEN RING uses.
#[derive(Clone)]
struct Table {
    head: [u8; 0x40],
    kind: String,
    wide: bool,
    /// Bytes of a row.
    size: usize,
    rows: Vec<Row>,
}

impl Table {
    fn read(b: &[u8]) -> Result<Table> {
        let head = array::<0x40>(b, 0)?;
        let (order, format, names) = (head[0x2C], head[0x2D], head[0x2E]);
        // 64-bit offsets, and the kind of the table after the rows.
        if order != 0 || format & 0x84 != 0x84 {
            bail!("format {order:x} {format:x}");
        }
        let kind_at = u64_at(b, 0x10)?;
        let kind = String::from_utf8(text_at(b, kind_at, false)?)?;
        let count = usize::from(u16::from_le_bytes(array(b, 0xA)?));
        let head_of = |i: usize| -> Result<(i32, usize, usize)> {
            let at = 0x40 + i * 24;
            Ok((i32::from_le_bytes(array(b, at)?), u64_at(b, at + 8)?, u64_at(b, at + 16)?))
        };
        let size = match count {
            0 => 0,
            1 => kind_at.checked_sub(head_of(0)?.1).context("bad offset")?,
            _ => head_of(1)?.1.checked_sub(head_of(0)?.1).context("bad offset")?,
        };
        let wide = names & 1 != 0;
        let rows = (0..count).map(|i| {
            let (id, at, name) = head_of(i)?;
            let data = b.get(at..at.checked_add(size).context("bad offset")?).context("bad offset")?.to_vec();
            Ok(Row { id, name: if name == 0 { Vec::new() } else { text_at(b, name, wide)? }, data })
        });
        let rows = rows.collect::<Result<_>>()?;
        Ok(Table { head, kind, wide, size, rows })
    }

    fn write(&self) -> Result<Vec<u8>> {
        let mut out = self.head.to_vec();
        let count = u16::try_from(self.rows.len()).ok().with_context(|| tr!("too many rows", "linhas demais"))?;
        set(&mut out, 0xA, count.to_le_bytes());
        for r in &self.rows {
            out.extend(r.id.to_le_bytes());
            out.extend([0; 20]);
        }
        let start = out.len() as u64;
        set(&mut out, 0x30, start.to_le_bytes());
        for (i, r) in self.rows.iter().enumerate() {
            let at = out.len() as u64;
            set(&mut out, 0x40 + i * 24 + 8, at.to_le_bytes());
            out.extend(&r.data);
        }
        let texts = out.len();
        set(&mut out, 0, u32::try_from(texts)?.to_le_bytes());
        set(&mut out, 0x10, (texts as u64).to_le_bytes());
        out.extend(self.kind.as_bytes());
        out.push(0);
        // Every row without a name has the same empty one.
        let mut names: HashMap<&[u8], u64> = HashMap::from([(&[][..], out.len() as u64)]);
        out.extend([0, 0]);
        for (i, r) in self.rows.iter().enumerate() {
            let next = out.len() as u64;
            let at = *names.entry(&r.name).or_insert(next);
            if at == next {
                out.extend(&r.name);
                out.extend(if self.wide { &[0, 0][..] } else { &[0] });
            }
            set(&mut out, 0x40 + i * 24 + 16, at.to_le_bytes());
        }
        out.extend([0, 0]);
        Ok(out)
    }

    fn same_rows(&self, other: &Table) -> bool {
        self.rows.len() == other.rows.len() && self.rows.iter().zip(&other.rows).all(|(a, b)| a.id == b.id && a.data == b.data)
    }

    /// The size of a row, for a table where it can't be measured: with one row there may be something after it.
    fn of_size(mut self, size: usize) -> Table {
        if self.rows.len() < 2 && (self.rows.is_empty() || self.size > size) {
            self.rows.iter_mut().for_each(|r| r.data.truncate(size));
            self.size = size;
        }
        self
    }

    /// Rows of the size of the game's: old tools saved some shorter than the game reads them.
    fn fit(&mut self, base: &Table) -> Result<()> {
        if self.kind != base.kind || (self.size > base.size && !base.rows.is_empty()) {
            bail!("{}", tr!("its rows aren't like the game's", "as linhas não são como as do jogo"));
        }
        if self.size < base.size {
            let tails: HashMap<i32, &[u8]> = base.rows.iter().map(|r| (r.id, &r.data[self.size..])).collect();
            for r in &mut self.rows {
                match tails.get(&r.id) {
                    Some(t) => r.data.extend(*t),
                    None => r.data.resize(base.size, 0),
                }
            }
            self.size = base.size;
        }
        Ok(())
    }

    /// The rows with the same number in one.
    fn group(&mut self) {
        let mut out: Vec<Row> = Vec::new();
        let mut places: HashMap<i32, usize> = HashMap::new();
        for r in self.rows.drain(..) {
            match places.get(&r.id) {
                Some(i) => out[*i].data.extend(r.data),
                None => {
                    places.insert(r.id, out.len());
                    out.push(r);
                }
            }
        }
        self.rows = out;
    }

    fn ungroup(&mut self) {
        let size = self.size.max(1);
        self.rows = self.rows.drain(..).flat_map(|r| r.data.chunks(size).map(|d| Row { id: r.id, name: r.name.clone(), data: d.to_vec() }).collect::<Vec<_>>()).collect();
    }

    /// Each row by its number, and its place among the ones with the same.
    fn index(&self) -> HashMap<(i32, u32), &Row> {
        self.keys().zip(&self.rows).collect()
    }

    fn keys(&self) -> impl Iterator<Item = (i32, u32)> {
        let mut seen: HashMap<i32, u32> = HashMap::new();
        self.rows.iter().map(move |r| {
            let n = seen.entry(r.id).or_default();
            *n += 1;
            (r.id, *n)
        })
    }
}

/// A field of a row: some bytes, or some bits of them.
struct Field {
    name: &'static str,
    /// As in the definitions: "s32".
    kind: &'static str,
    /// Several values, one after the other.
    array: bool,
    at: usize,
    len: usize,
    /// Which bits, when it doesn't have the bytes for itself.
    mask: Option<u32>,
}

impl Field {
    fn same(&self, a: &[u8], b: &[u8]) -> bool {
        let r = self.at..self.at + self.len;
        match self.mask {
            None => a[r.clone()] == b[r],
            Some(m) => a[r.clone()].iter().zip(&b[r]).zip(m.to_le_bytes()).all(|((x, y), m)| x & m == y & m),
        }
    }

    fn put(&self, to: &mut [u8], from: &[u8]) {
        self.put_value(to, &from[self.at..self.at + self.len]);
    }

    /// Bytes of the field alone, with the bits in their place.
    fn put_value(&self, to: &mut [u8], value: &[u8]) {
        let masks = self.mask.unwrap_or(u32::MAX).to_le_bytes();
        for (i, (to, from)) in to[self.at..self.at + self.len].iter_mut().zip(value).enumerate() {
            let m = if self.mask.is_some() { masks[i] } else { 0xFF };
            *to = (*to & !m) | (from & m);
        }
    }

    /// What `put_value` takes to put this field of a row in the place of `like`, which is the same in another version.
    fn value(&self, row: &[u8], like: &Field) -> Vec<u8> {
        let b = &row[self.at..self.at + self.len];
        let (Some(from), Some(to)) = (self.mask, like.mask) else { return b.to_vec() };
        let mut all = [0; 4];
        all[..b.len()].copy_from_slice(b);
        let bits = (u32::from_le_bytes(all) & from) >> from.trailing_zeros();
        (bits << to.trailing_zeros()).to_le_bytes()[..like.len].to_vec()
    }

    /// Can a value go from one to the other as it is?
    fn alike(&self, other: &Field) -> bool {
        let bits = |f: &Field| f.mask.map(u32::count_ones);
        (self.kind, self.len, self.array, bits(self)) == (other.kind, other.len, other.array, bits(other))
    }
}

/// Kind of table → the text of its fields.
fn definitions() -> &'static HashMap<&'static str, &'static str> {
    static TEXT: OnceLock<String> = OnceLock::new();
    static ALL: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    ALL.get_or_init(|| {
        let text = TEXT.get_or_init(|| {
            let mut t = String::new();
            let _ = flate2::read::GzDecoder::new(&include_bytes!("../assets/eldenring.txt.gz")[..]).read_to_string(&mut t);
            t
        });
        text.split('>').filter_map(|t| t.split_once('\n')).collect()
    })
}

/// The fields of a kind of table in a version of the game, when the app knows them and they fill the row.
fn fields(kind: &str, version: u64, size: usize) -> Option<Vec<Field>> {
    let mut out = Vec::new();
    let mut at = 0;
    // The bytes that are being shared: their place, how many bits, and how many are taken.
    let mut shared: Option<(usize, u32, u32)> = None;
    for line in definitions().get(kind)?.lines() {
        let (what, when) = line.split_once(" @").unwrap_or((line, "-"));
        let (first, removed) = when.split_once('-')?;
        if first.parse().is_ok_and(|v: u64| version < v) || removed.parse().is_ok_and(|v: u64| version >= v) {
            continue;
        }
        let (ty, name) = what.split_once(' ')?;
        let len = match ty {
            "s8" | "u8" | "dummy8" | "fixstr" => 1,
            "s16" | "u16" | "fixstrW" => 2,
            "s32" | "u32" | "f32" | "b32" | "angle32" => 4,
            "f64" => 8,
            _ => return None,
        };
        if let Some((name, bits)) = name.split_once(':') {
            let bits: u32 = bits.trim().parse().ok()?;
            let all = len as u32 * 8;
            let (place, used) = match shared {
                Some((place, of, used)) if of == all && used + bits <= all => (place, used),
                _ => {
                    at += len;
                    (at - len, 0)
                }
            };
            shared = Some((place, all, used + bits));
            let mask = (u64::MAX >> (64 - bits.clamp(1, 32)) << used) as u32;
            out.push(Field { name: name.trim(), kind: ty, array: false, at: place, len, mask: Some(mask) });
            continue;
        }
        shared = None;
        let (name, count, array) = match name.split_once('[') {
            Some((n, c)) => (n, c.trim_end_matches(']').parse().ok()?, c != "1]"),
            None => (name, 1, false),
        };
        out.push(Field { name: name.trim(), kind: ty, array, at, len: len * count, mask: None });
        at += len * count;
    }
    (at == size).then_some(out)
}

/// Two mods that want different things in the same place.
#[derive(Debug, PartialEq)]
pub struct Clash {
    pub table: String,
    /// `None`: the whole table, which the app can't read.
    pub row: Option<i32>,
    /// Empty: the whole row, that both add or that the app doesn't know the fields of.
    pub field: String,
    /// Places in the list of mods.
    pub wins: usize,
    pub loses: usize,
}

pub struct Merged {
    pub bytes: Vec<u8>,
    pub clashes: Vec<Clash>,
    /// Tables of a mod that stayed out: its place, the table, and why.
    pub out: Vec<(usize, String, String)>,
}

fn join_rows(base: &Table, mods: &[(usize, Table)], fields: Option<&[Field]>, name: &str, clashes: &mut Vec<Clash>) -> Vec<Row> {
    let all: Vec<(usize, HashMap<_, _>)> = mods.iter().map(|(i, t)| (*i, t.index())).collect();
    let mut clash = |row: i32, field: &str, wins: usize, loses: usize| clashes.push(Clash { table: name.into(), row: Some(row), field: field.into(), wins, loses });
    let known: HashSet<(i32, u32)> = base.keys().collect();
    let mut rows = Vec::with_capacity(base.rows.len());
    for (key, old) in base.keys().zip(&base.rows) {
        let changed: Vec<(usize, &Row)> = all.iter().filter_map(|(i, t)| Some((*i, *t.get(&key)?))).filter(|(_, r)| r.data != old.data).collect();
        let Some((first, top)) = changed.first() else {
            // Taken out by a mod, and no other needs it.
            if all.iter().all(|(_, t)| t.contains_key(&key)) {
                rows.push(old.clone());
            }
            continue;
        };
        let mut row = old.clone();
        let Some(fields) = fields else {
            row.data.clone_from(&top.data);
            for (i, _) in changed.iter().skip(1).filter(|(_, r)| r.data != top.data) {
                clash(key.0, "", *first, *i);
            }
            rows.push(row);
            continue;
        };
        for f in fields {
            let mut by: Option<usize> = None;
            for (i, r) in changed.iter().filter(|(_, r)| !f.same(&r.data, &old.data)) {
                match by {
                    None => {
                        f.put(&mut row.data, &r.data);
                        by = Some(*i);
                    }
                    Some(w) if !f.same(&r.data, &row.data) => clash(key.0, f.name, w, *i),
                    Some(_) => {}
                }
            }
        }
        rows.push(row);
    }
    let mut added: BTreeMap<(i32, u32), (usize, &Row)> = BTreeMap::new();
    for ((i, t), (_, index)) in mods.iter().zip(&all) {
        for key in t.keys().filter(|k| !known.contains(k)) {
            let r = index[&key];
            match added.get(&key) {
                None => drop(added.insert(key, (*i, r))),
                Some((w, there)) if there.data != r.data => clash(key.0, "", *w, *i),
                Some(_) => {}
            }
        }
    }
    let sorted = rows.is_sorted_by_key(|r| r.id);
    rows.extend(added.into_values().map(|(_, r)| r.clone()));
    // The game looks for a row by its number.
    if sorted {
        rows.sort_by_key(|r| r.id);
    }
    rows
}

/// The changes of the mods over the game's own file. The first mod wins.
pub fn merge(base: &Regulation, mods: &[Regulation]) -> Result<Merged> {
    let (mut new, mut clashes, mut out) = (HashMap::new(), Vec::new(), Vec::new());
    let places: Vec<HashMap<String, usize>> = mods.iter().map(Regulation::tables).collect();
    let mut tables: Vec<(String, usize)> = base.tables().into_iter().collect();
    tables.sort();
    for (key, at) in tables {
        let (old, name) = (base.data(at), base.title(at));
        let other: Vec<(usize, &[u8])> = places.iter().enumerate().filter_map(|(i, p)| Some((i, mods[i].data(*p.get(&key)?)))).filter(|(_, d)| *d != old).collect();
        if other.is_empty() {
            continue;
        }
        let Ok(mut table) = Table::read(old) else {
            new.insert(at, other[0].1.to_vec());
            clashes.extend(other.iter().skip(1).filter(|(_, d)| *d != other[0].1).map(|(i, _)| Clash { table: name.clone(), row: None, field: String::new(), wins: other[0].0, loses: *i }));
            continue;
        };
        let known = fields(&table.kind, base.version, table.size);
        let mut changed: Vec<(usize, Table)> = Vec::new();
        for (i, d) in &other {
            match Table::read(d).and_then(|mut t| t.fit(&table).map(|()| t)) {
                // Saved again by a tool, but with the same in it.
                Ok(t) if t.same_rows(&table) => {}
                Ok(t) => changed.push((*i, t)),
                Err(e) => out.push((*i, name.clone(), format!("{e:#}"))),
            }
        }
        match changed.as_slice() {
            [] => {}
            // As its author made it.
            [(i, _)] => drop(new.insert(at, mods[*i].data(places[*i][&key]).to_vec())),
            _ => {
                let grouped = key == GROUPED;
                if grouped {
                    table.group();
                    changed.iter_mut().for_each(|(_, t)| t.group());
                }
                table.rows = join_rows(&table, &changed, known.as_deref().filter(|_| !grouped), &name, &mut clashes);
                if grouped {
                    table.ungroup();
                }
                new.insert(at, table.write().with_context(|| name.clone())?);
            }
        }
    }
    Ok(Merged { bytes: base.write(&new)?, clashes, out })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const KIND: &str = "BEHAVIOR_PARAM_ST";
    pub(super) const VERSION: u64 = 11_601_000;

    /// A row of BehaviorParam: which attack, and what it costs.
    pub(super) fn row(id: i32, attack: i32, stamina: i32) -> Row {
        let mut data = vec![0; size(KIND)];
        for f in fields(KIND, VERSION, size(KIND)).unwrap() {
            match f.name {
                "refId" => set(&mut data, f.at, attack.to_le_bytes()),
                "stamina" => set(&mut data, f.at, stamina.to_le_bytes()),
                _ => {}
            }
        }
        Row { id, name: Vec::new(), data }
    }

    pub(super) fn size(kind: &str) -> usize {
        (1..4096).find(|n| fields(kind, VERSION, *n).is_some()).unwrap()
    }

    pub(super) fn table(kind: &str, rows: Vec<Row>) -> Vec<u8> {
        let mut head = [0; 0x40];
        (head[0x2D], head[0x2E]) = (0x85, 1);
        Table { head, kind: kind.into(), wide: true, size: 0, rows }.write().unwrap()
    }

    pub(super) fn container(version: u64, files: &[(&str, Vec<u8>)]) -> Regulation {
        let names: Vec<(String, Vec<u8>)> = files.iter().map(|(n, d)| (format!("{n}.param"), d.clone())).collect();
        let files: Vec<(&str, Vec<u8>)> = names.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
        let all = Regulation { iv: Some([7; 16]), packed: true, version, bnd: crate::bnd::container(&version.to_string(), &files) };
        Regulation::read(&all.write(&HashMap::new()).unwrap()).unwrap()
    }

    fn with(rows: Vec<Row>) -> Regulation {
        container(VERSION, &[("BehaviorParam", table(KIND, rows))])
    }

    fn rows(m: &Merged) -> Vec<Row> {
        let r = Regulation::read(&m.bytes).unwrap();
        Table::read(r.data(r.tables()["behaviorparam"])).unwrap().rows
    }

    #[test]
    fn reads_what_it_writes() {
        let r = with(vec![row(1, 10, 5), row(2, 20, 5)]);
        assert_eq!((r.version, r.iv, r.packed), (VERSION, Some([7; 16]), true));
        assert_eq!(version_text(r.version), "1.16.1");
        let again = Regulation::read(&r.write(&HashMap::new()).unwrap()).unwrap();
        assert!(again.bnd.raw() == r.bnd.raw());
        assert!(Regulation::read(b"not a regulation at all, but longer than its key").is_err());
        assert!(Regulation::read(b"x").is_err());
    }

    #[test]
    fn a_file_cut_anywhere_is_an_error() {
        let r = with(vec![row(1, 10, 5), row(2, 20, 5)]);
        for n in 0..r.bnd.raw().len() {
            let _ = Regulation::read(&r.bnd.raw()[..n]).map(|cut| merge(&r, &[cut]));
        }
        let t = table(KIND, vec![row(1, 10, 5), row(2, 20, 5)]);
        for n in 0..t.len() {
            let _ = Table::read(&t[..n]);
        }
    }

    #[test]
    fn joins_fields_of_the_same_row() {
        let base = with(vec![row(1, 10, 5), row(2, 20, 5)]);
        let a = with(vec![row(1, 11, 5), row(2, 20, 5)]);
        let b = with(vec![row(1, 10, 300), row(2, 20, 5), row(3, 30, 5)]);
        let m = merge(&base, &[a, b]).unwrap();
        assert!(m.clashes.is_empty() && m.out.is_empty());
        assert!(rows(&m) == [row(1, 11, 300), row(2, 20, 5), row(3, 30, 5)]);
    }

    #[test]
    fn the_first_mod_wins_and_the_app_says_so() {
        let base = with(vec![row(1, 10, 5), row(2, 20, 5)]);
        let a = with(vec![row(1, 11, 5), row(2, 20, 5), row(9, 1, 1)]);
        let b = with(vec![row(1, 12, 6), row(2, 20, 5), row(9, 2, 1)]);
        let m = merge(&base, &[a, b]).unwrap();
        assert!(rows(&m) == [row(1, 11, 6), row(2, 20, 5), row(9, 1, 1)]);
        let clash = |row, field: &str| Clash { table: "BehaviorParam".into(), row: Some(row), field: field.into(), wins: 0, loses: 1 };
        assert_eq!(m.clashes, [clash(1, "refId"), clash(9, "")]);
    }

    #[test]
    fn the_same_change_twice_is_not_a_clash() {
        let base = with(vec![row(1, 10, 5)]);
        let m = merge(&base, &[with(vec![row(1, 11, 5)]), with(vec![row(1, 11, 5)])]).unwrap();
        assert!(m.clashes.is_empty() && rows(&m) == [row(1, 11, 5)]);
    }

    #[test]
    fn a_row_goes_when_no_mod_changes_it() {
        let base = with(vec![row(1, 10, 5), row(2, 20, 5), row(3, 30, 5)]);
        let a = with(vec![row(1, 10, 5)]);
        let b = with(vec![row(1, 11, 5), row(2, 20, 5), row(3, 31, 5)]);
        let m = merge(&base, &[a, b]).unwrap();
        assert!(rows(&m) == [row(1, 11, 5), row(3, 31, 5)]);
    }

    #[test]
    fn a_table_of_one_mod_stays_as_it_made_it() {
        let named = Row { name: "Um".encode_utf16().flat_map(u16::to_le_bytes).collect(), ..row(1, 11, 5) };
        let made = table(KIND, vec![named]);
        let a = container(VERSION, &[("BehaviorParam", made.clone())]);
        let m = merge(&with(vec![row(1, 10, 5)]), &[a, with(vec![row(1, 10, 5)])]).unwrap();
        let r = Regulation::read(&m.bytes).unwrap();
        assert!(r.data(0) == made);
    }

    #[test]
    fn bits_of_the_same_byte_are_joined() {
        let kind = "ACTIONBUTTON_PARAM_ST";
        let n = size(kind);
        let all = fields(kind, VERSION, n).unwrap();
        let bit = |name: &str| {
            let mut data = vec![0; n];
            if let Some(f) = all.iter().find(|f| f.name == name) {
                f.put(&mut data, &vec![0xFF; n]);
            }
            Row { id: 1, name: Vec::new(), data }
        };
        // A second row says how long a row is.
        let one = |name: &str| container(VERSION, &[("X", table(kind, vec![bit(name), Row { id: 2, ..bit("") }]))]);
        let m = merge(&one(""), &[one("isInvalidForRide"), one("isGrayoutForRide")]).unwrap();
        let r = Regulation::read(&m.bytes).unwrap();
        let t = Table::read(r.data(0)).unwrap();
        assert!(m.clashes.is_empty());
        assert_eq!(t.rows[0].data.iter().map(|b| b.count_ones()).sum::<u32>(), 2);
    }

    #[test]
    fn rows_of_a_group_go_together() {
        let part = |id, v: u8| Row { id, name: Vec::new(), data: vec![v; 4] };
        let of = |rows| container(VERSION, &[("RandomAppearParam", table("X", rows))]);
        let base = of(vec![part(1, 1), part(1, 2), part(2, 1)]);
        let a = of(vec![part(1, 7), part(1, 2), part(1, 3), part(2, 1)]);
        let b = of(vec![part(1, 1), part(1, 9), part(2, 8)]);
        let m = merge(&base, &[a, b]).unwrap();
        let r = Regulation::read(&m.bytes).unwrap();
        assert!(Table::read(r.data(0)).unwrap().rows == [part(1, 7), part(1, 2), part(1, 3), part(2, 8)]);
        assert_eq!(m.clashes.len(), 1);
    }

    #[test]
    fn short_rows_of_old_tools_get_the_rest_of_the_games() {
        let short = |id, v: i32| Row { id, name: Vec::new(), data: row(id, v, 5).data[..size(KIND) - 4].to_vec() };
        let mut one = row(1, 10, 5);
        *one.data.last_mut().unwrap() = 9;
        let base = with(vec![one.clone(), row(2, 20, 5)]);
        let m = merge(&base, &[with(vec![short(1, 11), short(2, 20)]), with(vec![one, row(2, 21, 5)])]).unwrap();
        let rows = rows(&m);
        assert!(m.out.is_empty() && rows[1] == row(2, 21, 5));
        assert_eq!((rows[0].data.len(), rows[0].data.last()), (size(KIND), Some(&9)));
    }

    #[test]
    fn every_definition_can_be_read() {
        let all = definitions();
        assert_eq!(all.len(), 179);
        for kind in all.keys() {
            assert!((1..16384).any(|n| fields(kind, VERSION, n).is_some()), "{kind}");
        }
        // Sizes that these rows have in the game since 1.11.
        for (kind, n) in [("CHR_MODEL_PARAM_ST", 16), ("GAME_SYSTEM_COMMON_PARAM_ST", 1024), ("POSTURE_CONTROL_PARAM_WEP_RIGHT_ST", 144), ("SIGN_PUDDLE_PARAM_ST", 48)] {
            assert!(fields(kind, 11_101_000, n).is_some(), "{kind}");
        }
    }
}
