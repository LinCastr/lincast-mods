//! Profiles: several lists of mods for one game. The mods have a single copy, in the game
//! folder; a profile only says which are on and, for files that several have, whose is in use.
//! The profile in use is what is on disk; the others are in the record.

use crate::deploy::{Deploy, exists};
use crate::games::{Game, Loader};
use crate::{desktop, mods, sets};
use crate::records::{self, Records, is_safe};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Profile {
    /// The mods that are on (see `Unit::key`).
    on: BTreeSet<String>,
    /// Files that several mods have → those mods (`Record::uid`), the one in use last.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    stacks: BTreeMap<String, Vec<u64>>,
    /// The mods (`Record::uid`) in the order of the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    order: Vec<u64>,
    /// The game's plugins in load order, and which are on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plugins: Option<Vec<(String, bool)>>,
    #[serde(default, skip_serializing_if = "sets::Own::is_shared")]
    pub own: sets::Own,
}

impl Profile {
    /// The same, with these mods (ids) off.
    pub fn without(&self, g: &Game, recs: &Records, ids: &[String]) -> Profile {
        let off: BTreeSet<String> = units(g, recs).into_iter().filter(|u| ids.contains(&u.id)).map(|u| u.key).collect();
        Profile { on: self.on.difference(&off).cloned().collect(), ..self.clone() }
    }

    /// The same, with the mods of `now` that are on and weren't there then (`known`, ids).
    pub fn with_new_of(&self, now: &Profile, g: &Game, recs: &Records, known: &[String]) -> Profile {
        let mut out = self.clone();
        out.on.extend(units(g, recs).into_iter().filter(|u| !known.contains(&u.id) && now.on.contains(&u.key)).map(|u| u.key));
        out
    }
}

/// A mod, as the switch in the list sees it.
struct Unit {
    /// What the profiles call it: the name in the mods folder or, in a game without a loader,
    /// the number of its record.
    key: String,
    id: String,
    on: bool,
    /// Its record, in a game without a loader.
    record: Option<usize>,
}

fn units(g: &Game, recs: &Records) -> Vec<Unit> {
    if g.loader == Loader::Files {
        let unit = |(i, r): (usize, &records::Record)| Unit { key: format!("#{}", r.uid), id: mods::id_of(r), on: r.off.is_none(), record: Some(i) };
        return recs.mods.iter().enumerate().map(unit).collect();
    }
    mods::list(g).into_iter().map(|m| Unit { key: m.id.clone(), id: m.id, on: m.enabled, record: None }).collect()
}

/// Gives a number to the records that have none.
pub fn number(recs: &mut Records) {
    let listed = recs.profiles.values().flat_map(|p| p.on.iter().filter_map(|k| k.strip_prefix('#')?.parse().ok()).chain(p.stacks.values().flatten().copied()));
    let mut last = recs.mods.iter().map(|r| r.uid).chain(listed).max().unwrap_or(0);
    for r in recs.mods.iter_mut().filter(|r| r.uid == 0) {
        last += 1;
        r.uid = last;
    }
}

/// The mods with a copy of `rel` at this moment, the one in use last.
fn stack(recs: &Records, rel: &str) -> Option<Vec<usize>> {
    let top = recs.owner(rel)?;
    let mut all: Vec<usize> = (0..recs.mods.len()).filter(|i| recs.mods[*i].replaced.contains_key(rel)).collect();
    all.sort_by_key(|i| &recs.mods[*i].replaced[rel]);
    all.push(top);
    Some(all)
}

/// The game folder as a profile.
pub fn current(g: &Game, recs: &mut Records) -> Profile {
    number(recs);
    let files: BTreeSet<&String> = recs.mods.iter().flat_map(|r| r.replaced.keys()).collect();
    let stacks = files.into_iter().filter_map(|f| Some((f.clone(), stack(recs, f)?.into_iter().map(|i| recs.mods[i].uid).collect()))).collect();
    Profile { on: units(g, recs).into_iter().filter(|u| u.on).map(|u| u.key).collect(), stacks, order: recs.mods.iter().map(|r| r.uid).collect(), plugins: crate::plugins::order(g), own: recs.own }
}

/// Puts the copies of the files that several mods have in the order the profile had them.
pub fn restack(g: &Game, recs: &mut Records, tx: &mut Deploy, stacks: &BTreeMap<String, Vec<u64>>) -> Result<()> {
    let dir = g.dir();
    for (f, saved) in stacks.iter().filter(|(f, _)| is_safe(f) && exists(&dir.join(f))) {
        let Some(now) = stack(recs, f) else { continue };
        if now.iter().filter_map(|i| recs.mods[*i].replaced.get(f)).any(|k| !is_safe(k) || !exists(&dir.join(k))) {
            continue;
        }
        let mut order = now.clone();
        order.sort_by_key(|i| saved.iter().position(|u| *u == recs.mods[*i].uid).map_or(0, |p| p + 1));
        if order == now {
            continue;
        }
        let (Some(old), Some(new)) = (now.last().copied(), order.pop()) else { continue };
        let kept: Vec<(usize, String)> = order.into_iter().map(|i| (i, recs.keep_path(f))).collect();
        if let Some((_, to)) = kept.iter().find(|(i, _)| *i == old) {
            tx.move_to(&dir.join(f), &dir.join(to))?;
        }
        for (i, to) in kept {
            if let Some(from) = recs.mods[i].replaced.insert(f.clone(), to.clone()) {
                tx.move_to(&dir.join(from), &dir.join(to))?;
            }
        }
        if let Some(from) = recs.mods[new].replaced.remove(f) {
            tx.move_to(&dir.join(from), &dir.join(f))?;
        }
    }
    Ok(())
}

/// Makes the game folder what the profile `to` says. Either everything changes or nothing.
/// Returns what the user should know.
fn enter(g: &Game, mut recs: Records, to: String, keep: bool) -> Result<Option<String>> {
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    // It was the order of the profile that is left.
    recs.before_sort = None;
    let left = current(g, &mut recs);
    let target = recs.profiles.remove(&to).with_context(|| tr!("profile not found: {}", "perfil não encontrado: {}", label(&to)))?;
    // Mods this profile hasn't seen go to the end, like new ones.
    recs.mods.sort_by_key(|r| target.order.iter().position(|u| *u == r.uid).unwrap_or(usize::MAX));
    let all = units(g, &recs);
    let before = crate::plugins::present(g);
    let mut tx = Deploy::new(g.dir());
    let mut moved = Vec::new();
    for on in [false, true] {
        for u in all.iter().filter(|u| u.on != on && target.on.contains(&u.key) == on) {
            match u.record {
                Some(i) => mods::switch(g.dir(), &mut recs, &mut tx, i, on)?,
                // The same mod twice, on and off: the one that is on stays.
                None if on && left.on.contains(&u.key) => continue,
                None => mods::move_unit(g, &mut tx, &u.id, on)?,
            }
            moved.push(u);
        }
    }
    restack(g, &mut recs, &mut tx, &target.stacks)?;
    for w in sets::ALL {
        sets::swap(g, &mut tx, w, left.own.of(w), target.own.of(w))?;
    }
    recs.own = target.own;
    // Going to the same profile (a merge) drops nothing.
    let gone = if keep || recs.profile == to { sets::Own::default() } else { left.own };
    let from = std::mem::replace(&mut recs.profile, to);
    if keep {
        recs.profiles.insert(from, left);
    }
    records::save(g.steam.appid, &recs)?;
    tx.commit();
    for u in moved {
        mods::prune_unit(g, &recs, u.record, &u.id);
    }
    sets::discard(g, gone);
    crate::bethesda::tidy(g);
    crate::plugins::tidy(g);
    let plugins = crate::plugins::turn_on_new(g, &before).and_then(|()| target.plugins.map_or(Ok(()), |p| crate::plugins::set_order(g, &p)));
    Ok(plugins.err().map(|e| tr!("the mods changed, but the plugins aren't as this profile had them: {e:#}", "os mods mudaram, mas os plugins não ficaram como neste perfil: {e:#}")))
}

/// Changes the profile in use to `to`. The lock is held by who calls.
pub fn become_(g: &Game, mut recs: Records, to: Profile) -> Result<()> {
    let name = recs.profile.clone();
    recs.profiles.insert(name.clone(), Profile { own: recs.own, ..to });
    match enter(g, recs, name, false)? {
        Some(warning) => bail!(warning),
        None => Ok(()),
    }
}

/// The first profile has no name until the user gives it one.
fn label(key: &str) -> String {
    if key.is_empty() { tr!("Default", "Padrão") } else { key.into() }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn find(recs: &Records, name: &str) -> Result<String> {
    let mut all = std::iter::once(&recs.profile).chain(recs.profiles.keys());
    all.find(|k| same(&label(k), name) || same(k, name)).cloned().with_context(|| tr!("profile not found: {name}", "perfil não encontrado: {name}"))
}

fn new_name(recs: &Records, name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
        bail!("{}", tr!("the name needs 1 to 40 characters", "o nome precisa ter de 1 a 40 caracteres"));
    }
    if find(recs, name).is_ok() {
        bail!("{}", tr!("there is already a profile named {name}", "já existe um perfil com o nome {name}"));
    }
    Ok(name.into())
}

/// A name like this one that no profile has.
pub fn free_name(g: &Game, name: &str) -> String {
    let recs = records::load(g.steam.appid);
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(34).collect();
    let name = if name.is_empty() { tr!("Imported", "Importado") } else { name };
    (1..).map(|n| if n == 1 { name.clone() } else { format!("{name} {n}") }).find(|n| find(&recs, n).is_err()).unwrap_or(name)
}

/// The game's profiles, the one in use first.
pub fn names(g: &Game) -> Vec<String> {
    let recs = records::load(g.steam.appid);
    std::iter::once(&recs.profile).chain(recs.profiles.keys()).map(|k| label(k)).collect()
}

/// Starts a profile and goes to it: with the mods that are on now, or with none.
pub fn create(g: &Game, name: &str, empty: bool) -> Result<Option<String>> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let name = new_name(&recs, name)?;
    if empty {
        recs.profiles.insert(name.clone(), Profile::default());
        return enter(g, recs, name, true);
    }
    let now = current(g, &mut recs);
    if !recs.own.is_shared() {
        // The copy starts with the shared settings and saves: going there moves them.
        recs.profiles.insert(name.clone(), Profile { own: sets::Own::default(), ..now });
        return enter(g, recs, name, true);
    }
    let from = std::mem::replace(&mut recs.profile, name);
    recs.profiles.insert(from, now);
    records::save(g.steam.appid, &recs).map(|()| None)
}

pub fn switch_to(g: &Game, name: &str) -> Result<Option<String>> {
    let _lock = records::lock(g.steam.appid)?;
    let recs = records::load(g.steam.appid);
    let to = find(&recs, name)?;
    if to == recs.profile { Ok(None) } else { enter(g, recs, to, true) }
}

/// Turns on here what is on in another profile too. This profile's own choices stay: its order
/// of the mods, whose files win and the order of its plugins.
pub fn merge(g: &Game, other: &str) -> Result<Option<String>> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let key = find(&recs, other)?;
    let from = recs.profiles.get(&key).cloned().with_context(|| tr!("this is the profile in use", "este é o perfil em uso"))?;
    let mut to = current(g, &mut recs);
    to.on.extend(from.on);
    for (f, s) in from.stacks {
        to.stacks.entry(f).or_insert(s);
    }
    if let (Some(ours), Some(theirs)) = (&mut to.plugins, from.plugins) {
        for (name, on) in theirs {
            match ours.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                Some(p) => p.1 |= on,
                None => ours.push((name, on)),
            }
        }
    }
    let name = recs.profile.clone();
    let own = to.own;
    recs.profiles.insert(name.clone(), to);
    debug_assert_eq!(own, recs.own);
    enter(g, recs, name, false)
}

pub fn rename(g: &Game, name: &str, new: &str) -> Result<()> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let key = find(&recs, name)?;
    // Only the letter case may change.
    let new = if same(name, new.trim()) { new.trim().to_string() } else { new_name(&recs, new)? };
    match recs.profiles.remove(&key) {
        Some(p) => _ = recs.profiles.insert(new.clone(), p),
        None => recs.profile = new.clone(),
    }
    records::save(g.steam.appid, &recs)?;
    if desktop::has_profile(g, &key) {
        desktop::remove_profile(g, &key)?;
        desktop::add_profile(g, &new, &new)?;
    }
    Ok(())
}

/// Deletes the list; the mods stay installed. If it is the one in use, the next takes its place.
pub fn delete(g: &Game, name: &str) -> Result<Option<String>> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let key = find(&recs, name)?;
    if key == recs.profile {
        let to = recs.profiles.keys().next().cloned().with_context(|| tr!("this is the only profile", "este é o único perfil"))?;
        let warning = enter(g, recs, to, false)?;
        desktop::remove_profile(g, &key)?;
        return Ok(warning);
    }
    let own = recs.profiles.remove(&key).map(|p| p.own).unwrap_or_default();
    records::save(g.steam.appid, &recs)?;
    sets::discard(g, own);
    desktop::remove_profile(g, &key)?;
    Ok(None)
}

/// Is there an entry in the applications menu that opens the game with the profile in use?
pub fn in_menu(g: &Game) -> bool {
    desktop::has_profile(g, &records::load(g.steam.appid).profile)
}

pub fn set_in_menu(g: &Game, on: bool) -> Result<()> {
    let key = records::load(g.steam.appid).profile;
    if on { desktop::add_profile(g, &key, &label(&key)) } else { desktop::remove_profile(g, &key) }
}

/// The other profiles that have this mod on.
pub fn with_mod(g: &Game, id: &str) -> Vec<String> {
    let recs = records::load(g.steam.appid);
    if recs.profiles.is_empty() {
        return Vec::new();
    }
    let Some(key) = units(g, &recs).into_iter().find(|u| u.id == id).map(|u| u.key) else { return Vec::new() };
    recs.profiles.iter().filter(|(_, p)| p.on.contains(&key)).map(|(k, _)| label(k)).collect()
}

/// After mods were removed: they leave the other profiles too. The caller holds the lock.
pub fn forget_removed(g: &Game) {
    let mut recs = records::load(g.steam.appid);
    if recs.profiles.is_empty() && recs.labels.is_empty() {
        return;
    }
    let there = units(g, &recs).into_iter().map(|u| u.id).collect();
    recs.labels.keep_only(&there);
    let keys: BTreeSet<String> = units(g, &recs).into_iter().map(|u| u.key).collect();
    let uids: BTreeSet<u64> = recs.mods.iter().map(|r| r.uid).collect();
    for p in recs.profiles.values_mut() {
        p.on.retain(|k| keys.contains(k));
        p.stacks.values_mut().for_each(|s| s.retain(|u| uids.contains(u)));
        p.stacks.retain(|_, s| s.len() > 1);
    }
    if let Err(e) = records::save(g.steam.appid, &recs) {
        crate::log::line(&format!("profiles of {}: {e:#}", g.steam.name));
    }
}
