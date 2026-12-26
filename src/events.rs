//! ELDEN RING's events (event/*.emevd.dcx): what happens in each map, as lists of instructions with a number. This joins
//! the changes of several mods over the game's own, event by event: the first mod wins, and the app says so. Only the two
//! events that start the others are joined line by line, because almost every mod adds its own there. The format was
//! learned from SoulsFormats.

use crate::bnd::{array, set, u64_at};
use crate::dcx;
use crate::texts::Clash;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;

/// They only start other events, when the map loads.
const STARTERS: [u64; 2] = [0, 50];
const HEADER: usize = 0x90;

#[derive(Debug, Clone)]
struct Instruction {
    bank: u32,
    id: u32,
    args: Vec<u8>,
    layer: Option<u32>,
    params: Vec<Param>,
}

/// Bytes of the arguments that come from who started the event.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Param {
    to: u64,
    from: u64,
    count: u32,
    /// Nobody knows what it is, and each tool writes another number.
    other: u32,
}

impl Instruction {
    #[allow(clippy::type_complexity)]
    fn key(&self) -> (u32, u32, &[u8], Option<u32>, Vec<(u64, u64, u32)>) {
        (self.bank, self.id, &self.args, self.layer, self.params.iter().map(|p| (p.to, p.from, p.count)).collect())
    }
}

impl PartialEq for Instruction {
    fn eq(&self, o: &Instruction) -> bool {
        self.key() == o.key()
    }
}

impl Eq for Instruction {}

impl std::hash::Hash for Instruction {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.key().hash(h);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Event {
    id: u64,
    rest: u32,
    /// What the file says of the place of the parameters, in an event without them.
    nowhere: u64,
    lines: Vec<Instruction>,
}

impl Event {
    fn same(&self, other: &Event) -> bool {
        self.rest == other.rest && self.lines == other.lines
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Events {
    list: Vec<Event>,
    /// Places in `strings` of the names of other files with events.
    linked: Vec<u64>,
    strings: Vec<u8>,
}

/// The sections, in the order of the header: how many there are, and where they start.
const EVENTS: usize = 0;
const INSTRUCTIONS: usize = 1;
const LAYERS: usize = 3;
const PARAMS: usize = 4;
const LINKED: usize = 5;
const ARGS: usize = 6;
const STRINGS: usize = 7;

fn read(b: &[u8]) -> Result<Events> {
    // Little endian, 64 bits, of the games since Sekiro.
    if array::<12>(b, 0)? != *b"EVD\0\0\xFF\x01\xFF\xCD\0\0\0" {
        bail!("{}", tr!("the app doesn't know this kind of file", "o app não conhece este tipo de arquivo"));
    }
    let count = |s: usize| u64_at(b, 0x10 + s * 16);
    let place = |s: usize, more: usize| u64_at(b, 0x18 + s * 16)?.checked_add(more).context("bad offset");
    let size = |n: usize, one: usize| n.checked_mul(one).filter(|s| *s <= b.len()).context("bad count");
    let long = |at: usize| -> Result<u64> { Ok(u64::from_le_bytes(array(b, at)?)) };
    let int = |at: usize| -> Result<u32> { Ok(u32::from_le_bytes(array(b, at)?)) };
    size(count(EVENTS)?, 48)?;
    let mut list = Vec::new();
    for i in 0..count(EVENTS)? {
        let at = place(EVENTS, i * 48)?;
        let (lines, params) = (u64_at(b, at + 8)?, u64_at(b, at + 24)?);
        size(lines, 32)?;
        size(params, 32)?;
        let mut event = Event { id: long(at)?, rest: int(at + 40)?, nowhere: if params == 0 { long(at + 32)? } else { u64::MAX }, lines: Vec::new() };
        for n in 0..lines {
            let at = place(INSTRUCTIONS, u64_at(b, at + 16)?)?.checked_add(n * 32).context("bad offset")?;
            let args = match u64_at(b, at + 8)? {
                0 => Vec::new(),
                n => {
                    let from = place(ARGS, u64_at(b, at + 16)?)?;
                    b.get(from..from.checked_add(n).context("bad offset")?).context("bad offset")?.to_vec()
                }
            };
            let layer = match long(at + 24)? {
                u64::MAX => None,
                l => Some(int(place(LAYERS, usize::try_from(l)?)?.checked_add(4).context("bad offset")?)?),
            };
            event.lines.push(Instruction { bank: int(at)?, id: int(at + 4)?, args, layer, params: Vec::new() });
        }
        for n in 0..params {
            let at = place(PARAMS, u64_at(b, at + 32)?)?.checked_add(n * 32).context("bad offset")?;
            let line = event.lines.get_mut(u64_at(b, at)?).context("bad line")?;
            line.params.push(Param { to: long(at + 8)?, from: long(at + 16)?, count: int(at + 24)?, other: int(at + 28)? });
        }
        event.lines.iter_mut().for_each(|l| l.params.sort_unstable());
        list.push(event);
    }
    size(count(LINKED)?, 8)?;
    let linked = (0..count(LINKED)?).map(|i| long(place(LINKED, i * 8)?)).collect::<Result<_>>()?;
    let strings = match count(STRINGS)? {
        0 => Vec::new(),
        n => {
            let at = place(STRINGS, 0)?;
            b.get(at..at.checked_add(n).context("bad offset")?).context("bad offset")?.to_vec()
        }
    };
    Ok(Events { list, linked, strings })
}

fn write(all: &Events) -> Result<Vec<u8>> {
    let mut out = vec![0; HEADER];
    out[..12].copy_from_slice(b"EVD\0\0\xFF\x01\xFF\xCD\0\0\0");
    let section = |out: &mut Vec<u8>, s: usize, count: usize| {
        let at = out.len() as u64;
        set(out, 0x10 + s * 16, (count as u64).to_le_bytes());
        set(out, 0x18 + s * 16, at.to_le_bytes());
    };
    let long = |out: &mut Vec<u8>, v: u64| out.extend(v.to_le_bytes());
    let int = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let lines = || all.list.iter().flat_map(|e| &e.lines);
    let mut layers: Vec<u32> = Vec::new();
    for l in lines().filter_map(|l| l.layer) {
        if !layers.contains(&l) {
            layers.push(l);
        }
    }

    section(&mut out, EVENTS, all.list.len());
    let (mut line, mut param) = (0u64, 0u64);
    for e in &all.list {
        let params: usize = e.lines.iter().map(|l| l.params.len()).sum();
        long(&mut out, e.id);
        long(&mut out, e.lines.len() as u64);
        long(&mut out, if e.lines.is_empty() { u64::MAX } else { line * 32 });
        long(&mut out, params as u64);
        long(&mut out, if params == 0 { e.nowhere } else { param * 32 });
        int(&mut out, e.rest);
        int(&mut out, 0);
        line += e.lines.len() as u64;
        param += params as u64;
    }
    section(&mut out, INSTRUCTIONS, line as usize);
    let mut args = 0u64;
    for l in lines() {
        int(&mut out, l.bank);
        int(&mut out, l.id);
        long(&mut out, l.args.len() as u64);
        long(&mut out, if l.args.is_empty() { u64::MAX } else { args });
        long(&mut out, l.layer.and_then(|l| layers.iter().position(|o| *o == l)).map_or(u64::MAX, |p| p as u64 * 32));
        args += l.args.len().next_multiple_of(4) as u64;
    }
    section(&mut out, 2, 0);
    section(&mut out, LAYERS, layers.len());
    for l in &layers {
        int(&mut out, 2);
        int(&mut out, *l);
        [0, u64::MAX, 1].into_iter().for_each(|v| long(&mut out, v));
    }
    let start = out.len();
    section(&mut out, ARGS, 0);
    for l in lines() {
        out.extend(&l.args);
        out.resize(start + (out.len() - start).next_multiple_of(4), 0);
    }
    out.resize(start + (out.len() - start).next_multiple_of(16), 0);
    let size = (out.len() - start) as u64;
    set(&mut out, 0x10 + ARGS * 16, size.to_le_bytes());
    section(&mut out, PARAMS, param as usize);
    for e in &all.list {
        for (n, l) in e.lines.iter().enumerate() {
            for p in &l.params {
                long(&mut out, n as u64);
                long(&mut out, p.to);
                long(&mut out, p.from);
                int(&mut out, p.count);
                int(&mut out, p.other);
            }
        }
    }
    section(&mut out, LINKED, all.linked.len());
    all.linked.iter().for_each(|l| long(&mut out, *l));
    section(&mut out, STRINGS, all.strings.len());
    out.extend(&all.strings);
    let size = u32::try_from(out.len())?;
    set(&mut out, 12, size.to_le_bytes());
    Ok(out)
}

/// The lines of the two, or `None` when they change the same ones. New lines in the same place all stay.
fn join_lines(base: &[Instruction], ours: &[Instruction], theirs: &[Instruction]) -> Option<Vec<Instruction>> {
    let mut numbers: HashMap<&Instruction, usize> = HashMap::new();
    let mut all: Vec<&Instruction> = Vec::new();
    for l in base.iter().chain(ours).chain(theirs) {
        numbers.entry(l).or_insert_with(|| {
            all.push(l);
            all.len() - 1
        });
    }
    let text = |lines: &[Instruction]| lines.iter().map(|l| format!("{}\n", numbers[l])).collect::<String>();
    let marked = match diffy::MergeOptions::new().merge(&text(base), &text(ours), &text(theirs)) {
        Ok(t) | Err(t) => t,
    };
    let (mut out, mut part): (Vec<usize>, usize) = (Vec::new(), 0);
    let mut parts: [Vec<usize>; 3] = Default::default();
    for l in marked.lines() {
        match (l.get(..7), l.parse::<usize>()) {
            (_, Ok(n)) if part == 0 => out.push(n),
            (_, Ok(n)) => parts[part - 1].push(n),
            (Some("<<<<<<<"), _) => part = 1,
            (Some("|||||||"), _) => part = 2,
            (Some("======="), _) => part = 3,
            _ => {
                let [ours, base, theirs] = std::mem::take(&mut parts);
                if !base.is_empty() {
                    return None;
                }
                out.extend(&ours);
                out.extend(theirs.iter().filter(|l| !ours.contains(l)));
                part = 0;
            }
        }
    }
    Some(out.into_iter().map(|n| all[n].clone()).collect())
}

/// The names of the one that has more: lines say where in them each name is.
fn join_names(base: &Events, mods: &[Events]) -> Result<(Vec<u64>, Vec<u8>)> {
    let mut best = base;
    for m in mods {
        let (long, short) = if m.strings.len() > best.strings.len() { (m, best) } else { (best, m) };
        if !long.strings.starts_with(&short.strings) || !short.linked.iter().all(|l| long.linked.contains(l)) {
            bail!("{}", tr!("they add names of their own to the same list", "eles acrescentam nomes próprios na mesma lista"));
        }
        best = long;
    }
    Ok((best.linked.clone(), best.strings.clone()))
}

fn join(base: &Events, mods: &[Events], clashes: &mut Vec<Clash>) -> Result<Events> {
    let (linked, strings) = join_names(base, mods)?;
    let mut list = base.list.clone();
    let mut places: HashMap<u64, usize> = list.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    let old: HashMap<u64, &Event> = base.list.iter().map(|e| (e.id, e)).collect();
    let mut by: HashMap<u64, usize> = HashMap::new();
    for (i, m) in mods.iter().enumerate() {
        for e in &m.list {
            if old.get(&e.id).is_some_and(|o| o.same(e)) {
                continue;
            }
            let Some(w) = by.get(&e.id).copied() else {
                by.insert(e.id, i);
                match places.get(&e.id) {
                    Some(at) => list[*at] = e.clone(),
                    None => {
                        places.insert(e.id, list.len());
                        list.push(e.clone());
                    }
                }
                continue;
            };
            let there = &mut list[places[&e.id]];
            if there.same(e) {
                continue;
            }
            let from = old.get(&e.id).map_or(&[][..], |o| &o.lines);
            match join_lines(from, &there.lines, &e.lines).filter(|_| STARTERS.contains(&e.id) && there.rest == e.rest) {
                Some(lines) => there.lines = lines,
                None => clashes.push(Clash { place: e.id.to_string(), wins: w, loses: i }),
            }
        }
    }
    Ok(Events { list, linked, strings })
}

/// The changes of the mods over the game's own file, all of them packed. The first mod wins.
pub fn merge(base: &[u8], mods: &[Vec<u8>]) -> Result<(Vec<u8>, Vec<Clash>)> {
    let open = |b: &[u8]| if dcx::is(b) { read(&dcx::unpack(b)?) } else { read(b) };
    let mods = mods.iter().map(|m| open(m)).collect::<Result<Vec<_>>>()?;
    let mut clashes = Vec::new();
    let all = join(&open(base)?, &mods, &mut clashes)?;
    Ok((dcx::deflate(&write(&all)?)?, clashes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: u8) -> Instruction {
        Instruction { bank: 2000, id: 0, args: vec![n; 5], layer: (n > 200).then_some(4), params: if n > 100 { vec![Param { to: 0, from: 4, count: 4, other: 0 }, Param { to: 4, from: 8, count: 1, other: 0 }] } else { Vec::new() } }
    }

    fn event(id: u64, lines: &[u8]) -> Event {
        Event { id, rest: 1, nowhere: u64::MAX, lines: lines.iter().map(|n| line(*n)).collect() }
    }

    fn events(list: Vec<Event>) -> Events {
        Events { list, linked: vec![0], strings: b"c\0o\0\0\0".to_vec() }
    }

    fn joined(base: Vec<Event>, mods: Vec<Vec<Event>>) -> (Vec<Event>, Vec<Clash>) {
        let pack = |l| dcx::deflate(&write(&events(l)).unwrap()).unwrap();
        let (out, clashes) = merge(&pack(base), &mods.into_iter().map(pack).collect::<Vec<_>>()).unwrap();
        (read(&dcx::unpack(&out).unwrap()).unwrap().list, clashes)
    }

    #[test]
    fn reads_what_it_writes() {
        let all = events(vec![event(0, &[1, 101, 2]), event(50, &[]), event(700, &[201, 1, 202])]);
        let b = write(&all).unwrap();
        assert_eq!(read(&b).unwrap(), all);
        for n in 0..b.len() {
            let _ = read(&b[..n]);
        }
    }

    #[test]
    fn each_event_comes_from_who_changed_it() {
        let base = vec![event(0, &[1, 2]), event(700, &[1, 2]), event(701, &[3])];
        let a = vec![event(0, &[1, 2, 10]), event(700, &[1]), event(701, &[3]), event(9000, &[7])];
        let b = vec![event(0, &[1, 2, 10, 11]), event(700, &[1, 2]), event(701, &[4]), event(9001, &[8])];
        let (list, clashes) = joined(base, vec![a, b]);
        assert_eq!(list, [event(0, &[1, 2, 10, 11]), event(700, &[1]), event(701, &[4]), event(9000, &[7]), event(9001, &[8])]);
        assert!(clashes.is_empty());
    }

    #[test]
    fn the_same_event_is_not_guessed() {
        let base = vec![event(0, &[1, 2, 3]), event(700, &[1, 2, 3])];
        let a = vec![event(0, &[1, 9, 3]), event(700, &[1, 2, 3, 4])];
        let b = vec![event(0, &[1, 8, 3]), event(700, &[0, 1, 2, 3])];
        let (list, clashes) = joined(base, vec![a.clone(), b]);
        assert_eq!(list, a);
        assert_eq!(clashes, [Clash { place: "0".into(), wins: 0, loses: 1 }, Clash { place: "700".into(), wins: 0, loses: 1 }]);
    }

    #[test]
    fn names_stay_where_the_lines_look_for_them() {
        let base = events(vec![event(0, &[1])]);
        let more = Events { linked: vec![0, 6], strings: [&base.strings[..], b"x\0\0\0"].concat(), ..base.clone() };
        assert_eq!(join_names(&base, &[base.clone(), more.clone()]).unwrap(), (more.linked.clone(), more.strings.clone()));
        let other = Events { strings: [&base.strings[..], b"y\0\0\0"].concat(), ..more.clone() };
        assert!(join_names(&base, &[more, other]).is_err());
    }
}
