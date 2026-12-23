//! The files of one mod, and turning a single one off: it goes to where replaced files are kept,
//! and whatever it had replaced comes back.

use crate::deploy::{DISABLED, Deploy, KEPT, exists};
use crate::games::{Game, Loader};
use crate::mods;
use crate::records::{self, Records, is_inside, is_safe};
use anyhow::{Context, Result, bail};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum Use {
    Here,
    /// The game uses this mod's copy instead.
    Covered(String),
    Off,
}

pub struct Files {
    pub list: Vec<(String, Use)>,
    /// A mod that is off, or that the app has no record of, can only be looked at.
    pub fixed: bool,
}

fn record(game: &Game, recs: &Records, id: &str) -> Option<usize> {
    if game.loader == Loader::Files {
        return recs.mods.iter().position(|r| mods::id_of(r) == id);
    }
    recs.owner(&unit(game, id))
}

fn unit(game: &Game, id: &str) -> String {
    format!("{}/{id}", game.mods_rel())
}

pub fn list(game: &Game, id: &str) -> Result<Files> {
    let recs = records::load(game.steam.appid);
    let found = record(game, &recs, id);
    let on = mods::list(game).into_iter().find(|m| m.id == id).with_context(|| tr!("mod not found: {id}", "mod não encontrado: {id}"))?.enabled;
    let dir = game.dir();
    let root = match found.and_then(|i| recs.mods[i].off.clone()).filter(|o| is_safe(o)) {
        Some(off) => dir.join(off),
        None if on => dir.to_path_buf(),
        None => dir.join(DISABLED),
    };
    let roots = found.map_or(vec![unit(game, id)], |i| recs.mods[i].files.clone());
    let mut out: Vec<(String, Use)> = Vec::new();
    for r in roots.iter().filter(|r| is_safe(r)) {
        let mut inside = Vec::new();
        if root.join(r).is_dir() {
            crate::install::walk(&root.join(r), &mut inside);
        } else if exists(&root.join(r)) {
            inside.push(root.join(r));
        }
        for f in inside {
            let rel = f.strip_prefix(&root)?.to_string_lossy().to_string();
            // Another mod's file in this folder, or in the place of this one.
            if found.is_none_or(|i| !on || recs.owner(&rel) == Some(i)) {
                out.push((rel, Use::Here));
            }
        }
    }
    if let Some(i) = found {
        let by = |rel: &str| recs.owner(rel).map_or(String::new(), |j| recs.mods[j].name.clone());
        out.extend(recs.mods[i].replaced.keys().map(|f| (f.clone(), Use::Covered(by(f)))));
        out.extend(recs.mods[i].hidden.keys().map(|f| (f.clone(), Use::Off)));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    Ok(Files { list: out, fixed: found.is_none() || !on })
}

/// Turns one file of a mod on or off. Returns what the user should know.
pub fn set(game: &Game, id: &str, rel: &str, on: bool) -> Result<Option<String>> {
    let appid = game.steam.appid;
    let _lock = records::lock(appid)?;
    let mut recs = records::load(appid);
    let i = record(game, &recs, id).with_context(|| tr!("mod not found: {id}", "mod não encontrado: {id}"))?;
    if recs.mods[i].off.is_some() || game.loader != Loader::Files && !exists(&game.mods_dir().join(id)) {
        bail!("{}", tr!("enable the mod first", "ligue o mod antes"));
    }
    if !is_safe(rel) || !recs.mods[i].files.iter().any(|f| f == rel || is_inside(rel, f)) {
        bail!("{}", tr!("this mod has no file {rel}", "este mod não tem o arquivo {rel}"));
    }
    if game.loader != Loader::Files && rel == unit(game, id) {
        bail!("{}", tr!("this file is the mod itself: turn the mod off instead", "este arquivo é o próprio mod: desligue o mod"));
    }
    if recs.mods[i].hidden.contains_key(rel) != on {
        return Ok(None);
    }
    let dir = game.dir();
    let before = crate::plugins::present(game);
    let mut tx = Deploy::new(dir);
    if on {
        turn_on(dir, &mut recs, &mut tx, i, rel)?;
    } else {
        turn_off(dir, &mut recs, &mut tx, i, rel)?;
    }
    records::save(appid, &recs)?;
    tx.commit();
    mods::prune(dir, &dir.join(rel));
    mods::remove_empty(&dir.join(KEPT));
    crate::bethesda::tidy(game);
    if !on {
        crate::plugins::tidy(game);
    } else if let Err(e) = crate::plugins::turn_on_new(game, &before) {
        return Ok(Some(tr!("the file is on, but the plugin is off: {e:#}", "o arquivo está ligado, mas o plugin não: {e:#}")));
    }
    Ok(None)
}

fn turn_off(dir: &Path, recs: &mut Records, tx: &mut Deploy, i: usize, rel: &str) -> Result<()> {
    if let Some(kept) = recs.mods[i].replaced.remove(rel) {
        recs.mods[i].hidden.insert(rel.into(), kept);
        return Ok(());
    }
    if !exists(&dir.join(rel)) {
        bail!("{}", tr!("{rel} is not there any more", "{rel} não está mais lá"));
    }
    let kept = recs.keep_path(rel);
    tx.move_to(&dir.join(rel), &dir.join(&kept))?;
    recs.mods[i].hidden.insert(rel.into(), kept);
    if let Some(back) = recs.take_kept(rel).filter(|k| exists(&dir.join(k))) {
        tx.move_to(&dir.join(back), &dir.join(rel))?;
    }
    Ok(())
}

fn turn_on(dir: &Path, recs: &mut Records, tx: &mut Deploy, i: usize, rel: &str) -> Result<()> {
    let Some(ours) = recs.mods[i].hidden.get(rel).cloned().filter(|k| is_safe(k)) else { return Ok(()) };
    if exists(&dir.join(rel)) {
        let owner = recs.owner(rel);
        let kept = recs.keep_path(rel);
        tx.move_to(&dir.join(rel), &dir.join(&kept))?;
        match owner {
            Some(j) => recs.mods[j].replaced.insert(rel.into(), kept),
            None => recs.originals.insert(rel.into(), kept),
        };
    }
    recs.mods[i].hidden.remove(rel);
    tx.move_to(&dir.join(ours), &dir.join(rel))
}
