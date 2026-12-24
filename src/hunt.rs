//! Finds the mod behind a problem of the game: half of the suspects go off, the user says
//! whether the problem is still there, and so on until one is left. At the end, or when the
//! user gives up, the mods are as they were.

use crate::games::{Game, Loader};
use crate::profiles::{self, Profile};
use crate::records::{self, Records};
use crate::{deps, mods, plugins};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hunt {
    /// The profile it is in, and how it was.
    profile: String,
    before: Profile,
    /// The suspects (ids), the ones that others need last.
    left: Vec<String>,
    /// The mods that are off at this moment.
    off: Vec<String>,
    /// The problem went away once with all of `left` off.
    proved: bool,
    /// Every mod there was at the start: one that comes later is left alone.
    known: Vec<String>,
    needed: Needed,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    /// Open the game and look: names of the mods that are off, suspects left.
    Try { off: Vec<String>, left: usize },
    /// The problem goes away without this mod (its id and name).
    Found(String, String),
    /// No mod alone does it.
    NotOne,
}

/// How many times the game has to be opened, at most, for this many suspects.
pub fn tries(left: usize) -> u32 {
    left.next_power_of_two().trailing_zeros().max(1)
}

/// Mod → the mods that need it. Read once: a plugin of a mod that is off can't be read.
type Needed = HashMap<String, HashSet<String>>;

fn needed(g: &Game) -> Needed {
    let mut out = Needed::new();
    let links = match g.loader {
        Loader::Smapi => deps::smapi_links(g),
        Loader::Files => plugins::links(g),
        _ => packages(g),
    };
    for (id, needs) in links.into_iter().filter(|(a, b)| a != b) {
        out.entry(needs).or_default().insert(id);
    }
    out
}

/// Thunderstore packages: a mod and one it needs.
fn packages(g: &Game) -> Vec<(String, String)> {
    let list = mods::list(g);
    let by_name: HashMap<String, &String> = list.iter().filter_map(|m| m.ts_key.as_ref().map(|(ns, n)| (format!("{ns}-{n}").to_lowercase(), &m.id))).collect();
    let mut out = Vec::new();
    for m in &list {
        let Some(man) = mods::mod_path(g, &m.id).and_then(|p| mods::manifest(&p)) else { continue };
        for d in man["dependencies"].as_array().into_iter().flatten().filter_map(|d| d.as_str()) {
            // "Author-Name-1.0.0"
            if let Some(id) = d.rsplit_once('-').and_then(|(n, _)| by_name.get(&n.to_lowercase())) {
                out.push((m.id.clone(), id.to_string()));
            }
        }
    }
    out
}

/// These mods and all that need them: with a mod off, the ones that need it don't work.
fn with_dependents(ids: &[String], needed: &Needed) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut todo: Vec<String> = ids.to_vec();
    while let Some(id) = todo.pop() {
        if !out.contains(&id) {
            todo.extend(needed.get(&id).into_iter().flatten().cloned());
            out.push(id);
        }
    }
    out
}

/// A mod comes before the ones it needs, so the first ones can go off without others stopping.
fn sorted(ids: Vec<String>, needed: &Needed) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = ids;
    while !rest.is_empty() {
        let free = |id: &String| needed.get(id).is_none_or(|by| by.iter().all(|b| b == id || !rest.contains(b)));
        let (now, later): (Vec<String>, Vec<String>) = rest.iter().cloned().partition(free);
        if now.is_empty() {
            // They need each other.
            out.extend(later);
            break;
        }
        out.extend(now);
        rest = later;
    }
    out
}

/// What to turn off next.
fn half(left: &[String], needed: &Needed) -> Vec<String> {
    with_dependents(&left[..left.len().div_ceil(2)], needed)
}

enum Next {
    Try(Vec<String>),
    Found(String),
    NotOne,
}

/// `still`: the problem is there with the mods of `off` off.
fn next(h: &mut Hunt, still: bool) -> Next {
    let off: HashSet<&String> = h.off.iter().collect();
    h.left.retain(|id| off.contains(id) != still);
    h.proved |= !still;
    match h.left.as_slice() {
        [] => Next::NotOne,
        [one] if h.proved => Next::Found(one.clone()),
        left => Next::Try(half(left, &h.needed)),
    }
}

pub fn start(g: &Game) -> Result<Step> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    if recs.hunt.is_some() {
        bail!("{}", tr!("already looking for a mod: answer or stop first", "já estou procurando um mod: responda ou pare antes"));
    }
    let needed = needed(g);
    let list = mods::list(g);
    let known = list.iter().map(|m| m.id.clone()).collect();
    let left = sorted(list.into_iter().filter(|m| m.enabled).map(|m| m.id).collect(), &needed);
    if left.len() < 2 {
        bail!("{}", tr!("this needs at least two mods that are on", "é preciso ter pelo menos dois mods ligados"));
    }
    let off = half(&left, &needed);
    let hunt = Hunt { profile: recs.profile.clone(), before: profiles::current(g, &mut recs), left, off: Vec::new(), proved: false, known, needed };
    go(g, recs, hunt, off)
}

/// Leaves only the mods of `off` off, of the ones that were on at the start.
fn go(g: &Game, mut recs: Records, mut hunt: Hunt, off: Vec<String>) -> Result<Step> {
    let now = profiles::current(g, &mut recs);
    let to = hunt.before.with_new_of(&now, g, &recs, &hunt.known).without(g, &recs, &off);
    hunt.off = off;
    let step = step_of(g, &hunt);
    recs.hunt = Some(hunt);
    profiles::become_(g, recs, to)?;
    Ok(step)
}

fn name(g: &Game, id: &str) -> String {
    mods::list(g).into_iter().find(|m| m.id == id).map_or(id.into(), |m| m.name)
}

fn step_of(g: &Game, h: &Hunt) -> Step {
    let list = mods::list(g);
    Step::Try { off: list.into_iter().filter(|m| h.off.contains(&m.id)).map(|m| m.name).collect(), left: h.left.len() }
}

/// Where it is, when there is one going on.
pub fn status(g: &Game) -> Option<Step> {
    records::load(g.steam.appid).hunt.map(|h| step_of(g, &h))
}

pub fn answer(g: &Game, still: bool) -> Result<Step> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let mut hunt = recs.hunt.take().with_context(none)?;
    if recs.profile != hunt.profile {
        bail!("{}", tr!("go back to the profile where this started, or stop", "volte para o perfil em que isto começou, ou pare"));
    }
    // One that was removed meanwhile isn't a suspect.
    let there: HashSet<String> = mods::list(g).into_iter().map(|m| m.id).collect();
    hunt.left.retain(|id| there.contains(id));
    match next(&mut hunt, still) {
        Next::Try(off) => go(g, recs, hunt, off),
        Next::Found(id) => {
            restore(g, recs, hunt)?;
            let name = name(g, &id);
            Ok(Step::Found(id, name))
        }
        Next::NotOne => restore(g, recs, hunt).map(|()| Step::NotOne),
    }
}

fn none() -> String {
    tr!("not looking for a mod now", "não há busca em andamento")
}

pub fn stop(g: &Game) -> Result<()> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let hunt = recs.hunt.take().with_context(none)?;
    restore(g, recs, hunt)
}

fn restore(g: &Game, mut recs: Records, hunt: Hunt) -> Result<()> {
    if recs.profile != hunt.profile {
        // It isn't on the disk: only the list has to change.
        if let Some(p) = recs.profiles.get(&hunt.profile) {
            let to = hunt.before.with_new_of(p, g, &recs, &hunt.known);
            recs.profiles.insert(hunt.profile, to);
        }
        return records::save(g.steam.appid, &recs);
    }
    let now = profiles::current(g, &mut recs);
    let to = hunt.before.with_new_of(&now, g, &recs, &hunt.known);
    profiles::become_(g, recs, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    /// Answers as a game that has the problem while all of `bad` work, and says what is found.
    fn play(all: &[String], needed: &Needed, bad: &[&str]) -> (Option<String>, u32) {
        let left = sorted(all.to_vec(), needed);
        let off = half(&left, needed);
        let mut h = Hunt { profile: String::new(), before: Profile::default(), left, off, proved: false, known: Vec::new(), needed: needed.clone() };
        for runs in 1.. {
            // Nothing that is on lacks what it needs.
            assert!(with_dependents(&h.off, needed).len() == h.off.len());
            let still = bad.iter().any(|b| !h.off.contains(&b.to_string()));
            match next(&mut h, still) {
                Next::Try(off) => h.off = off,
                Next::Found(id) => return (Some(id), runs),
                Next::NotOne => return (None, runs),
            }
            assert!(runs < 50);
        }
        unreachable!()
    }

    #[test]
    fn finds_any_mod_of_any_list() {
        for n in 2..40 {
            let all: Vec<String> = (0..n).map(|i| format!("m{i}")).collect();
            for bad in &all {
                let (found, runs) = play(&all, &Needed::new(), &[bad]);
                assert_eq!(found.as_ref(), Some(bad), "{n}");
                assert!(runs <= tries(n) + 1, "{n} mods took {runs}");
            }
        }
    }

    #[test]
    fn a_library_never_goes_off_alone() {
        let mut needed = Needed::new();
        needed.insert("lib".into(), ids(&["a", "b"]).into_iter().collect());
        needed.insert("a".into(), ids(&["addon"]).into_iter().collect());
        let all = ids(&["lib", "a", "b", "addon", "c", "d"]);
        assert_eq!(sorted(all.clone(), &needed), ids(&["b", "addon", "c", "d", "a", "lib"]));
        for bad in &all {
            assert_eq!(play(&all, &needed, &[bad]).0.as_ref(), Some(bad));
        }
        // Two that need each other don't hang it.
        needed.insert("d".into(), ids(&["c"]).into_iter().collect());
        needed.insert("c".into(), ids(&["d"]).into_iter().collect());
        assert!(play(&all, &needed, &["b"]).0.is_some_and(|f| f == "b"));
    }

    #[test]
    fn says_when_it_is_not_one_mod() {
        let all: Vec<String> = (0..8).map(|i| format!("m{i}")).collect();
        // Two mods that each have the problem, in different halves.
        assert_eq!(play(&all, &Needed::new(), &["m0", "m7"]).0, None);
    }
}
