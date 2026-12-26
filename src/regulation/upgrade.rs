//! Mods made for an older version of ELDEN RING carry all of its older tables: compared with the ones of today, every
//! change of the game since looks like one of the mod. Smithbox (GPL-3.0-or-later) has what changed in the tables from
//! each version to the next, from 1.00 on. With that, this goes back from the game's own file to the one that the mod
//! was made from, finds what the mod changed, and takes that to today's version one step at a time.

use super::{Field, Regulation, Row, Table, fields};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// A line for each step: the two versions, and the changes. See `packaging/eldenring.py`.
const STEPS: &[u8] = include_bytes!("../../assets/eldenring-versions.zst");

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", default)]
#[derive(Default)]
struct Step {
    from_version: u64,
    to_version: u64,
    params: Vec<Change>,
    added_params: Vec<String>,
    /// The ones that Smithbox couldn't read in the older version.
    unloaded_params: Vec<String>,
}

/// What a table was like before.
#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Change {
    name: String,
    param_type: String,
    from_row_size: usize,
    to_row_size: usize,
    /// Of the newer rows.
    to_hash: String,
    added_rows: Vec<Key>,
    removed_rows: Vec<Old>,
    changed_rows: Vec<Old>,
    order: Option<Vec<Key>>,
    field_moves: Vec<Move>,
    field_defaults: BTreeMap<String, String>,
    value_remaps: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(default)]
struct Key {
    #[serde(rename = "ID")]
    id: i32,
    #[serde(rename = "Index")]
    index: u32,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Old {
    #[serde(flatten)]
    key: Key,
    position: usize,
    fields: BTreeMap<String, String>,
    /// The whole row, when the fields don't say everything.
    data: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Move {
    from: String,
    to: String,
}

fn steps(from: u64, to: u64) -> Result<Vec<Step>> {
    let text = zstd::decode_all(STEPS)?;
    let mut out: Vec<Step> = Vec::new();
    for l in std::str::from_utf8(&text)?.lines() {
        let mut parts = l.splitn(3, ' ');
        let mut number = || parts.next().and_then(|n| n.parse::<u64>().ok()).context("bad step");
        if number()? >= from && number()? <= to {
            out.push(serde_json::from_str(parts.next().context("bad step")?)?);
        }
    }
    if out.first().is_none_or(|s| s.from_version != from) || out.last().is_none_or(|s| s.to_version != to) {
        bail!("{}", tr!("the app doesn't know what changed in the game between the two", "o app não sabe o que mudou no jogo entre as duas"));
    }
    Ok(out)
}

fn hex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// Puts a value, written as text, in a row.
fn put(row: &mut [u8], f: &Field, text: &str) -> Option<()> {
    fn number<const N: usize, T: std::str::FromStr>(text: &str, bytes: fn(T) -> [u8; N]) -> Option<Vec<u8>> {
        Some(bytes(text.parse().ok()?).to_vec())
    }
    if let Some(mask) = f.mask {
        let bits: u32 = text.parse().ok()?;
        let place = (bits << mask.trailing_zeros()).to_le_bytes();
        f.put_value(row, &place);
        return Some(());
    }
    let mut value = match f.kind {
        "fixstr" => text.as_bytes().to_vec(),
        "fixstrW" => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        // Several numbers in one field, and what the game doesn't use.
        _ if f.array => hex(text)?,
        "f32" | "angle32" if text.starts_with("NaN:") => u32::from_str_radix(&text[4..], 16).ok()?.to_le_bytes().to_vec(),
        "f64" if text.starts_with("NaN:") => u64::from_str_radix(&text[4..], 16).ok()?.to_le_bytes().to_vec(),
        "s8" => number(text, i8::to_le_bytes)?,
        "u8" | "dummy8" => number(text, u8::to_le_bytes)?,
        "s16" => number(text, i16::to_le_bytes)?,
        "u16" => number(text, u16::to_le_bytes)?,
        "s32" | "b32" => number(text, i32::to_le_bytes)?,
        "u32" => number(text, u32::to_le_bytes)?,
        "f32" | "angle32" => number(text, f32::to_le_bytes)?,
        "f64" => number(text, f64::to_le_bytes)?,
        _ => return None,
    };
    if value.len() > f.len {
        return None;
    }
    value.resize(f.len, 0);
    f.put_value(row, &value);
    Some(())
}

/// The fields of a table in one version, and the size of a row.
struct Layout {
    fields: Vec<Field>,
    by: HashMap<String, usize>,
    size: usize,
}

impl Layout {
    fn new(kind: &str, version: u64, size: usize) -> Result<Layout> {
        let fields = fields(kind, version, size).with_context(|| tr!("the app doesn't know its fields", "o app não conhece os campos dela"))?;
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut by = HashMap::new();
        for (i, f) in fields.iter().enumerate() {
            let n = seen.entry(f.name).or_default();
            *n += 1;
            by.insert(if *n == 1 { f.name.to_string() } else { format!("{}#{n}", f.name) }, i);
        }
        Ok(Layout { fields, by, size })
    }

    fn get(&self, name: &str) -> Result<&Field> {
        self.by.get(name).map(|i| &self.fields[*i]).with_context(|| format!("no field {name}"))
    }

    fn put(&self, row: &mut [u8], name: &str, text: &str) -> Result<()> {
        put(row, self.get(name)?, text).with_context(|| format!("{name}: {text}"))
    }
}

/// Which field of the older version each one of the newer is, and if nothing is in another place.
fn pairs(older: &Layout, newer: &Layout, moves: &[Move]) -> (Vec<Option<usize>>, bool) {
    let mut out = vec![None; newer.fields.len()];
    for (name, n) in &newer.by {
        if let Some(o) = older.by.get(name)
            && !moves.iter().any(|m| m.to == *name)
            && older.fields[*o].alike(&newer.fields[*n])
        {
            out[*n] = Some(*o);
        }
    }
    for m in moves {
        if let (Some(o), Some(n)) = (older.by.get(&m.from), newer.by.get(&m.to))
            && older.fields[*o].alike(&newer.fields[*n])
        {
            out[*n] = Some(*o);
        }
    }
    let still = older.size == newer.size
        && older.fields.len() == newer.fields.len()
        && out.iter().enumerate().all(|(n, o)| *o == Some(n) && older.fields[n].at == newer.fields[n].at && older.fields[n].mask == newer.fields[n].mask);
    (out, still)
}

fn copy(from: &[u8], a: &Field, to: &mut [u8], b: &Field) {
    b.put_value(to, &a.value(from, b));
}

fn cut(data: &[u8], size: usize) -> Vec<u8> {
    let mut out = data[..data.len().min(size)].to_vec();
    out.resize(size, 0);
    out
}

/// Is this the table that the change goes back from? The names of the game's rows are empty, or aren't there.
fn is_from(t: &Table, c: &Change) -> bool {
    [&b"\0"[..], b"\x01null\0"].iter().any(|name| {
        let mut sha = Sha256::new();
        for r in &t.rows {
            sha.update(r.id.to_le_bytes());
            sha.update(name);
            sha.update(&r.data);
        }
        sha.finalize()[..16].iter().map(|b| format!("{b:02X}")).collect::<String>() == c.to_hash
    })
}

/// The table as it was before a step.
fn before(newer: &Rc<Table>, c: &Change, step: &Step) -> Result<Rc<Table>> {
    let old = Layout::new(&c.param_type, step.from_version, c.from_row_size)?;
    let new = Layout::new(&newer.kind, step.to_version, c.to_row_size)?;
    let (map, still) = pairs(&old, &new, &c.field_moves);
    if still && c.added_rows.is_empty() && c.removed_rows.is_empty() && c.changed_rows.is_empty() && c.order.is_none() {
        return Ok(newer.clone());
    }
    let change = |data: &mut Vec<u8>, o: &Old| -> Result<()> {
        match &o.data {
            Some(d) => *data = hex(d).filter(|d| d.len() == old.size).context("bad row")?,
            None => o.fields.iter().try_for_each(|(f, v)| old.put(data, f, v))?,
        }
        Ok(())
    };
    let added: HashSet<&Key> = c.added_rows.iter().collect();
    let changed: HashMap<Key, &Old> = c.changed_rows.iter().map(|o| (o.key, o)).collect();
    let mut rows: Vec<(Key, Row)> = Vec::with_capacity(newer.rows.len());
    for ((id, n), r) in newer.keys().zip(&newer.rows) {
        let key = Key { id, index: n - 1 };
        if added.contains(&key) {
            continue;
        }
        // What no field has the name of stays where it was.
        let mut data = cut(&r.data, old.size);
        if !still {
            for (n, o) in map.iter().enumerate() {
                if let Some(o) = o {
                    copy(&r.data, &new.fields[n], &mut data, &old.fields[*o]);
                }
            }
        }
        if let Some(o) = changed.get(&key) {
            change(&mut data, o)?;
        }
        rows.push((key, Row { id, name: Vec::new(), data }));
    }
    let mut removed: Vec<&Old> = c.removed_rows.iter().collect();
    removed.sort_by_key(|o| o.position);
    for o in removed {
        let mut data = vec![0; old.size];
        change(&mut data, o)?;
        rows.insert(o.position.min(rows.len()), (o.key, Row { id: o.key.id, name: Vec::new(), data }));
    }
    if let Some(order) = &c.order {
        let mut by: HashMap<Key, Row> = rows.into_iter().collect();
        rows = order.iter().map(|k| Ok((*k, by.remove(k).context("bad order")?))).collect::<Result<_>>()?;
    }
    Ok(Rc::new(Table { head: newer.head, kind: c.param_type.clone(), wide: newer.wide, size: old.size, rows: rows.into_iter().map(|(_, r)| r).collect() }))
}

/// What the mod changed in the older table, over the newer one. `kept`: values that the game changed too, where the
/// one of the mod stays.
fn after(theirs: &Table, older: &Table, newer: &Table, c: &Change, step: &Step, kept: &mut HashSet<String>) -> Result<Table> {
    let old = Layout::new(&c.param_type, step.from_version, c.from_row_size)?;
    let new = Layout::new(&newer.kind, step.to_version, c.to_row_size)?;
    let (map, still) = pairs(&old, &new, &c.field_moves);
    let theirs_by = theirs.index();
    let (older_by, newer_by) = (older.index(), newer.index());
    // A row that only the mod has.
    let own = |r: &Row| -> Result<Row> {
        let mut data = cut(&r.data, new.size);
        if !still {
            for (f, o) in new.fields.iter().zip(&map) {
                match o {
                    Some(o) => copy(&r.data, &old.fields[*o], &mut data, f),
                    None => f.put_value(&mut data, &vec![0; f.len]),
                }
            }
            c.field_defaults.iter().try_for_each(|(f, v)| new.put(&mut data, f, v))?;
        }
        for (name, values) in &c.value_remaps {
            let f = new.get(name)?;
            for (from, to) in values {
                let mut like = data.clone();
                put(&mut like, f, from).context("bad value")?;
                if f.same(&data, &like) {
                    put(&mut data, f, to).context("bad value")?;
                }
            }
        }
        Ok(Row { id: r.id, name: r.name.clone(), data })
    };
    let mut rows = Vec::with_capacity(newer.rows.len());
    for (key, now) in newer.keys().zip(&newer.rows) {
        let row = match (older_by.get(&key), theirs_by.get(&key)) {
            // Taken out by the mod.
            (Some(_), None) => continue,
            (None, None) => now.clone(),
            (None, Some(r)) => {
                kept.insert(format!("{} {}", c.name, key.0));
                own(r)?
            }
            (Some(was), Some(r)) if was.data == r.data => now.clone(),
            (Some(was), Some(r)) => {
                let mut row = Row { name: r.name.clone(), ..now.clone() };
                for (f, o) in new.fields.iter().zip(&map) {
                    let Some(o) = o.map(|o| &old.fields[o]).filter(|o| !o.same(&r.data, &was.data)) else { continue };
                    let (mine, before, today) = (o.value(&r.data, f), o.value(&was.data, f), f.value(&now.data, f));
                    f.put_value(&mut row.data, &mine);
                    if today != before && today != mine {
                        kept.insert(format!("{} {} {}", c.name, key.0, f.name));
                    }
                }
                row
            }
        };
        rows.push(row);
    }
    let sorted = rows.is_sorted_by_key(|r| r.id);
    for (key, r) in theirs.keys().zip(&theirs.rows) {
        if !older_by.contains_key(&key) && !newer_by.contains_key(&key) {
            rows.push(own(r)?);
        }
    }
    if sorted {
        rows.sort_by_key(|r| r.id);
    }
    Ok(Table { head: newer.head, kind: newer.kind.clone(), wide: theirs.wide, size: new.size, rows })
}

pub struct Upgraded {
    /// The mod's file as if it was made for today's version.
    pub now: Regulation,
    /// Values that both the mod and the game changed.
    pub kept: Vec<String>,
    /// Tables of the mod that stayed out, and why.
    pub out: Vec<(String, String)>,
}

fn table(base: &Table, theirs: &[u8], name: &str, steps: &[Step], kept: &mut HashSet<String>) -> Result<Option<Table>> {
    // The older tables, from today's to the one that the mod was made from.
    let mut all: Vec<Rc<Table>> = vec![Rc::new(base.clone().of_size(steps.iter().rev().find_map(|s| Some(s.change(name)?.to_row_size)).unwrap_or(base.size)))];
    for s in steps.iter().rev() {
        let has = |l: &[String]| l.iter().any(|n| n.eq_ignore_ascii_case(name));
        // The game got it after: nothing to compare with.
        if has(&s.added_params) || has(&s.unloaded_params) {
            return Ok(None);
        }
        let c = s.change(name).filter(|c| all.len() > 1 || is_from(&all[0], c));
        let c = c.with_context(|| tr!("the game's own regulation.bin was changed", "o regulation.bin do próprio jogo foi alterado"))?;
        let older = before(&all[all.len() - 1], c, s)?;
        all.push(older);
    }
    let first = &all[all.len() - 1];
    let mut now = Table::read(theirs)?.of_size(first.size);
    now.fit(first)?;
    if now.wide != base.wide {
        now.rows.iter_mut().for_each(|r| r.name.clear());
        now.wide = base.wide;
    }
    if now.same_rows(first) {
        return Ok(None);
    }
    for (s, pair) in steps.iter().zip(all.windows(2).rev()) {
        now = after(&now, &pair[1], &pair[0], s.change(name).context("bad step")?, s, kept)?;
    }
    Ok(Some(now))
}

impl Step {
    fn change(&self, name: &str) -> Option<&Change> {
        self.params.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }
}

pub fn upgrade(base: &Regulation, theirs: &Regulation) -> Result<Upgraded> {
    go(base, theirs, &steps(theirs.version, base.version)?)
}

fn go(base: &Regulation, theirs: &Regulation, steps: &[Step]) -> Result<Upgraded> {
    let places = theirs.tables();
    let (mut new, mut out, mut kept) = (HashMap::new(), Vec::new(), HashSet::new());
    let mut good = false;
    for (key, at) in base.tables() {
        let Some(p) = places.get(&key) else { continue };
        if base.data(at) == theirs.data(*p) {
            continue;
        }
        let name = base.title(at);
        match Table::read(base.data(at)).and_then(|t| table(&t, theirs.data(*p), &name, steps, &mut kept)) {
            Ok(None) => good = true,
            Ok(Some(t)) => {
                good = true;
                new.insert(at, t.write()?);
            }
            Err(e) => out.push((name, format!("{e:#}"))),
        }
    }
    if let (false, Some((_, why))) = (good, out.first()) {
        bail!("{why}");
    }
    out.sort();
    let mut kept: Vec<String> = kept.into_iter().collect();
    kept.sort();
    Ok(Upgraded { now: base.with(&new)?, kept, out })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{KIND, VERSION, container, row, size, table};
    use super::*;

    const OLD: u64 = 11_001_000;

    fn file(version: u64, rows: Vec<Row>) -> Regulation {
        container(version, &[("BehaviorParam", table(KIND, rows))])
    }

    /// The game's file of today: since the older version, row 1 costs 7 and not 5, row 3 is new and row 4 is gone.
    fn game() -> (Regulation, Step) {
        let rows = vec![row(1, 10, 7), row(2, 20, 5), row(3, 30, 5)];
        let mut sha = Sha256::new();
        rows.iter().for_each(|r| sha.update([&r.id.to_le_bytes()[..], b"\0", &r.data].concat()));
        let hash: String = sha.finalize()[..16].iter().map(|b| format!("{b:02X}")).collect();
        let step = serde_json::json!({"FromVersion": OLD, "ToVersion": VERSION, "Params": [{
            "Name": "BehaviorParam", "ParamType": KIND, "FromRowSize": size(KIND), "ToRowSize": size(KIND), "ToHash": hash,
            "AddedRows": [{"ID": 3, "Index": 0}],
            "RemovedRows": [{"ID": 4, "Index": 0, "Position": 2, "Fields": {"refId": "40", "stamina": "5"}}],
            "ChangedRows": [{"ID": 1, "Index": 0, "Fields": {"stamina": "5"}}],
        }]});
        (file(VERSION, rows), serde_json::from_value(step).unwrap())
    }

    fn rows(u: &Upgraded) -> Vec<Row> {
        Table::read(u.now.data(u.now.tables()["behaviorparam"])).unwrap().rows
    }

    #[test]
    fn an_old_mod_keeps_its_changes_and_the_ones_of_the_game() {
        let (base, step) = game();
        let theirs = file(OLD, vec![row(1, 11, 5), row(2, 20, 6), row(4, 40, 5), row(8, 80, 1)]);
        let u = go(&base, &theirs, &[step]).unwrap();
        assert!(rows(&u) == [row(1, 11, 7), row(2, 20, 6), row(3, 30, 5), row(8, 80, 1)]);
        assert!(u.now.version == VERSION && u.kept.is_empty() && u.out.is_empty());
    }

    #[test]
    fn says_what_the_game_changed_too() {
        let (base, step) = game();
        let theirs = file(OLD, vec![row(1, 10, 9), row(4, 40, 5)]);
        let u = go(&base, &theirs, &[step]).unwrap();
        assert!(rows(&u) == [row(1, 10, 9), row(3, 30, 5)]);
        assert_eq!(u.kept, ["BehaviorParam 1 stamina"]);
    }

    #[test]
    fn a_changed_game_is_not_guessed() {
        let (_, step) = game();
        let base = file(VERSION, vec![row(1, 10, 8)]);
        assert!(go(&base, &file(OLD, vec![row(1, 11, 5)]), &[step]).is_err());
    }

    #[test]
    fn the_steps_can_be_read() {
        let all = steps(10_000_092, 11_730_034).unwrap();
        assert!(all.windows(2).all(|w| w[0].to_version == w[1].from_version));
        assert!(steps(1, 11_730_034).is_err() && steps(10_000_092, 99_999_999).is_err());
    }
}
