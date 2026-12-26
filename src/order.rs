//! Which mod wins, in general: the order of the records. When two mods have the same file, the
//! game uses the copy of the one that comes later. What the user sees is the other way around: the
//! mod at the top wins.

use crate::deploy::{Deploy, KEPT};
use crate::games::{Game, Loader};
use crate::records::{self, Records};
use crate::{mods, profiles};
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;

/// Only mods whose files are mixed in the game folder replace each other; with a loader each
/// one has its own folder.
pub fn applies(g: &Game) -> bool {
    g.loader == Loader::Files
}

/// Ids of the mods as the user sees them, the one that wins first.
pub fn list(g: &Game) -> Vec<String> {
    records::load(g.steam.appid).mods.iter().rev().map(mods::id_of).collect()
}

/// Puts the copies of the files this mod shares in the order of the list.
pub fn arrange(g: &Game, recs: &mut Records, tx: &mut Deploy, i: usize) -> Result<()> {
    profiles::number(recs);
    let uids: Vec<u64> = recs.mods.iter().map(|r| r.uid).collect();
    let shared = |f: &&String| recs.mods.iter().any(|r| r.replaced.contains_key(*f)) && !recs.mods[i].hidden.contains_key(*f);
    let stacks: BTreeMap<String, Vec<u64>> = recs.mods[i].files.iter().filter(shared).map(|f| (f.clone(), uids.clone())).collect();
    profiles::restack(g, recs, tx, &stacks)
}

/// Puts these mods in this order, the one that wins last. The others keep their places.
pub fn set(g: &Game, ids: &[String]) -> Result<()> {
    let appid = g.steam.appid;
    let _lock = records::lock(appid)?;
    let mut recs = records::load(appid);
    let at = |r: &records::Record| ids.iter().position(|i| *i == mods::id_of(r));
    let places: Vec<usize> = (0..recs.mods.len()).filter(|i| at(&recs.mods[*i]).is_some()).collect();
    let mut moved: Vec<records::Record> = places.iter().map(|i| recs.mods[*i].clone()).collect();
    moved.sort_by_key(|r| at(r));
    for (i, r) in places.into_iter().zip(moved) {
        recs.mods[i] = r;
    }
    let mut tx = Deploy::new(g.dir());
    for i in 0..recs.mods.len() {
        if recs.mods[i].off.is_none() {
            arrange(g, &mut recs, &mut tx, i)?;
        }
    }
    records::save(appid, &recs)?;
    tx.commit();
    mods::remove_empty(&g.dir().join(KEPT));
    crate::bethesda::tidy(g);
    Ok(())
}

/// Moves a mod to the place `to` (from 0) of `list`: 0 wins.
pub fn move_to(g: &Game, id: &str, to: usize) -> Result<()> {
    if !applies(g) {
        bail!("{}", tr!("the mods of {} don't replace each other's files", "os mods de {} não substituem arquivos uns dos outros", g.steam.name));
    }
    let appid = g.steam.appid;
    let _lock = records::lock(appid)?;
    let mut recs = records::load(appid);
    let i = recs.mods.iter().position(|r| mods::id_of(r) == id).with_context(|| tr!("mod not found: {id}", "mod não encontrado: {id}"))?;
    let rec = recs.mods.remove(i);
    let to = recs.mods.len().saturating_sub(to);
    recs.mods.insert(to, rec);
    let mut tx = Deploy::new(g.dir());
    if recs.mods[to].off.is_none() {
        arrange(g, &mut recs, &mut tx, to)?;
    }
    records::save(appid, &recs)?;
    tx.commit();
    mods::remove_empty(&g.dir().join(KEPT));
    crate::bethesda::tidy(g);
    Ok(())
}
