//! Files of the mods that are gone or that the game took back: an update or "Verify integrity" of Steam writes the
//! game's own files over the ones that mods had replaced, and says nothing.

use crate::deploy::{DISABLED, Deploy, exists};
use crate::games::{Game, Loader};
use crate::install::{is_setting, same_content};
use crate::records::{self, Record, Records, is_safe, is_shared_dir};
use anyhow::Result;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Copying a big mod takes longer than it takes to record when it started.
const MARGIN: u64 = 600;

#[derive(Debug, Clone, PartialEq)]
pub struct Damage {
    /// The mod in the list, and its name.
    pub id: String,
    pub name: String,
    pub gone: Vec<String>,
    pub taken: Vec<String>,
}

impl Damage {
    pub fn text(&self) -> String {
        let few = |l: &[String]| l.iter().take(3).cloned().collect::<Vec<_>>().join(", ") + if l.len() > 3 { "…" } else { "" };
        let mut out = Vec::new();
        match self.taken.len() {
            0 => {}
            1 => out.push(tr!("The game's own copy of {} is in use, not the mod's: Steam put it back when it updated or checked the game.", "A cópia do próprio jogo de {} está em uso, não a do mod: a Steam colocou de volta ao atualizar ou conferir o jogo.", self.taken[0])),
            n => out.push(tr!("The game's own copies of {n} files are in use, not the mod's: Steam put them back when it updated or checked the game ({}).", "As cópias do próprio jogo de {n} arquivos estão em uso, não as do mod: a Steam colocou de volta ao atualizar ou conferir o jogo ({}).", few(&self.taken))),
        }
        match self.gone.len() {
            0 => {}
            1 => out.push(tr!("The file {} is gone.", "O arquivo {} sumiu.", self.gone[0])),
            n => out.push(tr!("{n} files are gone ({}).", "{n} arquivos sumiram ({}).", few(&self.gone))),
        }
        out.join(" ")
    }
}

fn written(p: &Path) -> u64 {
    p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// Files that this mod has in use in place of the game's, with where the game's are kept. Not settings: the game
/// writes those as you play.
fn in_place(recs: &Records, i: usize) -> impl Iterator<Item = (&String, &String)> {
    let r: &Record = &recs.mods[i];
    recs.originals
        .iter()
        .filter(move |(f, k)| is_safe(f) && is_safe(k) && r.off.is_none() && !r.replaced.contains_key(*f) && !r.hidden.contains_key(*f) && recs.owner(f) == Some(i))
        .filter(|(f, _)| !Path::new(f).extension().is_some_and(is_setting))
}

/// After an update of the game, what is kept to put back when a mod goes away has to be the new version of its files.
/// Says whether the game was updated since the last time.
pub fn after_update(g: &Game) -> Result<bool> {
    let Some(build) = g.steam.build() else { return Ok(false) };
    let known = records::load(g.steam.appid);
    if known.build.as_ref() == Some(&build) || (known.build.is_none() && known.mods.is_empty()) {
        return Ok(false);
    }
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let updated = recs.build.is_some();
    let mut tx = Deploy::new(g.dir());
    if updated {
        for i in 0..recs.mods.len() {
            for (f, kept) in in_place(&recs, i) {
                let (now, kept) = (g.dir().join(f), g.dir().join(kept));
                if now.is_file() && kept.is_file() && written(&now) > recs.mods[i].installed_at + MARGIN && !same_content(&now, &kept) {
                    tx.copy(&now, &kept)?;
                }
            }
        }
    }
    recs.build = Some(build);
    records::save(g.steam.appid, &recs)?;
    tx.commit();
    Ok(updated && !recs.mods.is_empty())
}

pub fn check(g: &Game) -> Vec<Damage> {
    let recs = records::load(g.steam.appid);
    let dir = g.dir();
    let mut out = Vec::new();
    for (i, r) in recs.mods.iter().enumerate().filter(|(_, r)| r.off.is_none()) {
        let there = |f: &str| exists(&dir.join(f)) || exists(&dir.join(DISABLED).join(f));
        let mine = |f: &&String| is_safe(f) && !is_shared_dir(f) && !r.replaced.contains_key(*f) && !r.hidden.contains_key(*f);
        // Nobody misses settings and texts.
        let gone: Vec<String> = r.files.iter().filter(mine).filter(|f| !there(f) && !Path::new(f).extension().is_some_and(is_setting)).cloned().collect();
        // The list of the other loaders is what is in their folder: a mod that isn't there was deleted on purpose.
        if g.loader != Loader::Files && gone.len() == r.files.iter().filter(mine).count() {
            continue;
        }
        let taken: Vec<String> = in_place(&recs, i)
            .filter(|(f, k)| written(&dir.join(f)) > r.installed_at + 60 && same_content(&dir.join(f), &dir.join(k)))
            .map(|(f, _)| f.clone())
            .collect();
        if !gone.is_empty() || !taken.is_empty() {
            out.push(Damage { id: id(g, r), name: r.name.clone(), gone, taken });
        }
    }
    out
}

/// What the list calls the mod of this record.
fn id(g: &Game, r: &Record) -> String {
    let unit = || r.files.iter().find_map(|f| f.strip_prefix(g.mods_rel())?.strip_prefix('/').map(|u| u.split('/').next().unwrap_or(u).to_string()));
    if g.loader == Loader::Files { crate::mods::id_of(r) } else { unit().unwrap_or_else(|| r.name.clone()) }
}
