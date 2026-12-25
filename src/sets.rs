//! Settings and saves of their own for a profile. The set in use is where the game looks for
//! it; the others wait in a store, by number. Number 0 is the one the profiles share.

use crate::deploy::{Deploy, exists};
use crate::games::{Game, Loader};
use crate::records::{self, Records};
use crate::{mods, steam};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Settings wait in the game folder, where most of them live.
const STORE: &str = ".lin-mods-profiles";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Settings,
    Saves,
}

pub const ALL: [What; 2] = [What::Settings, What::Saves];

/// The sets a profile uses.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
    settings: u64,
    saves: u64,
}

impl Own {
    pub fn is_shared(&self) -> bool {
        *self == Own::default()
    }

    pub fn of(&self, w: What) -> u64 {
        match w {
            What::Settings => self.settings,
            What::Saves => self.saves,
        }
    }

    pub fn put(&mut self, w: What, n: u64) {
        match w {
            What::Settings => self.settings = n,
            What::Saves => self.saves = n,
        }
    }
}

fn store(g: &Game, w: What) -> PathBuf {
    match w {
        What::Settings => g.dir().join(STORE),
        What::Saves => records::data_dir().join("saves").join(g.steam.appid.to_string()),
    }
}

/// "~/..." is in the user's home; the rest is in the Windows user's folder.
fn resolve(g: &Game, path: &str) -> Option<PathBuf> {
    match path.strip_prefix("~/") {
        Some(p) => Some(steam::home().join(p)),
        None => Some(crate::plugins::user_dir(g)?.join(path)),
    }
}

/// Where a Unity game keeps its data: <company>/<game>, which it writes in app.info.
fn unity(g: &Game) -> Option<(String, PathBuf)> {
    let data = fs::read_dir(g.dir()).ok()?.flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with("_Data") && p.join("app.info").is_file())?;
    let text = fs::read_to_string(data.join("app.info")).ok()?;
    let mut lines = text.lines().map(str::trim);
    let rel = format!("{}/{}", lines.next()?, lines.next()?);
    if !records::is_safe(&rel) || rel.starts_with('/') || rel.ends_with('/') {
        return None;
    }
    let at = if g.steam.uses_proton() { crate::plugins::user_dir(g)?.join("AppData/LocalLow").join(&rel) } else { steam::home().join(".config/unity3d").join(&rel) };
    Some((rel, at))
}

/// What makes the set: a name in the store and the place where the game looks for it. `kept`:
/// a set in the store, whose files may be of mods that have none in use.
pub fn places(g: &Game, w: What, kept: Option<&Path>) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    if let Some(d) = g.def {
        let list = if w == What::Saves { &d.saves } else { &d.settings };
        out.extend(list.iter().filter_map(|p| Some((p.replace("~/", "home/"), resolve(g, p)?))));
    }
    match (w, g.loader) {
        (What::Saves, _) if out.is_empty() => out.extend(unity(g)),
        (What::Settings, Loader::BepInEx) => out.push(("config".into(), g.dir().join("BepInEx/config"))),
        (What::Settings, Loader::MelonLoader) => out.push(("UserData".into(), g.dir().join("UserData"))),
        // SMAPI mods keep theirs in their own folder, wherever that is now.
        (What::Settings, Loader::Smapi) => {
            let both = [g.mods_dir(), g.disabled_dir()];
            for root in kept.map_or(both.to_vec(), |k| vec![k.to_path_buf()]) {
                let mut files = Vec::new();
                crate::install::walk(&root, &mut files);
                for f in files.iter().filter(|f| f.file_name().is_some_and(|n| n == "config.json")) {
                    let Ok(rel) = f.strip_prefix(&root) else { continue };
                    let Some(home) = both.iter().find(|r| rel.parent().is_some_and(|p| r.join(p).is_dir())) else { continue };
                    out.push((rel.to_string_lossy().to_string(), home.join(rel)));
                }
            }
        }
        _ => {}
    }
    out
}

/// Does the app know where this game keeps them, and is there something there?
pub fn known(g: &Game, w: What) -> bool {
    places(g, w, None).iter().any(|(_, p)| exists(p)) || records::load(g.steam.appid).own.of(w) != 0
}

/// Puts the set `from` away and brings the set `to`.
pub fn swap(g: &Game, tx: &mut Deploy, w: What, from: u64, to: u64) -> Result<()> {
    if from == to {
        return Ok(());
    }
    let store = store(g, w);
    for (name, at) in places(g, w, None).iter().filter(|(_, p)| exists(p)) {
        tx.move_to(at, &store.join(from.to_string()).join(name))?;
    }
    let new = store.join(to.to_string());
    for (name, at) in places(g, w, Some(&new)).iter().filter(|(n, _)| exists(&new.join(n))) {
        tx.move_to(&new.join(name), at)?;
    }
    Ok(())
}

/// Sets that no profile uses any more go to the trash.
pub fn discard(g: &Game, own: Own) {
    for w in ALL.into_iter().filter(|w| own.of(*w) != 0) {
        let at = store(g, w).join(own.of(w).to_string());
        if exists(&at)
            && let Err(e) = mods::trash(&at)
        {
            crate::log::line(&format!("profiles of {}: {e:#}", g.steam.name));
        }
        tidy(g, w);
    }
}

fn tidy(g: &Game, w: What) {
    let store = store(g, w);
    for e in fs::read_dir(&store).into_iter().flatten().flatten() {
        mods::remove_empty(&e.path());
    }
    let _ = fs::remove_dir(store);
}

/// Puts these settings files (by lower-case name) in place of the ones of the profile in use,
/// which gets its own.
pub fn replace(g: &Game, files: &std::collections::BTreeMap<String, String>) -> Result<()> {
    let mine: Vec<(PathBuf, &String)> = places(g, What::Settings, None).into_iter().filter_map(|(_, at)| Some((at.clone(), files.get(&at.file_name()?.to_string_lossy().to_lowercase())?))).collect();
    if mine.is_empty() {
        return Ok(());
    }
    set_own(g, What::Settings, true)?;
    for (at, text) in mine {
        fs::create_dir_all(at.parent().unwrap_or(Path::new("/")))?;
        fs::write(&at, text).with_context(|| tr!("saving {}", "salvando {}", at.display()))?;
    }
    Ok(())
}

pub fn copy_all(tx: &mut Deploy, from: &Path, to: &Path) -> Result<()> {
    tx.copy_tree(from, to)?;
    // Games list the saves by date.
    let mut files = if from.is_dir() { Vec::new() } else { vec![from.to_path_buf()] };
    if from.is_dir() {
        crate::install::walk(from, &mut files);
    }
    for f in files {
        let rel = f.strip_prefix(from)?;
        let copy = if rel.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rel) };
        if let (Ok(time), Ok(c)) = (fs::metadata(&f).and_then(|m| m.modified()), fs::File::options().write(true).open(copy)) {
            let _ = c.set_modified(time);
        }
    }
    Ok(())
}

/// Gives the profile in use a set of its own, which starts as a copy, or goes back to the
/// shared one.
pub fn set_own(g: &Game, w: What, on: bool) -> Result<()> {
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let now = recs.own.of(w);
    if (now != 0) == on {
        return Ok(());
    }
    let mut tx = Deploy::new(g.dir());
    if on {
        let there: Vec<_> = places(g, w, None).into_iter().filter(|(_, p)| exists(p)).collect();
        if places(g, w, None).is_empty() && !(w == What::Settings && g.loader == Loader::Smapi) {
            bail!("{}", tr!("the app doesn't know where this game keeps them", "o app não sabe onde este jogo guarda isso"));
        }
        for (name, at) in there {
            copy_all(&mut tx, &at, &store(g, w).join("0").join(name))?;
        }
        recs.kept += 1;
        recs.own.put(w, recs.kept);
    } else {
        swap(g, &mut tx, w, now, 0)?;
        recs.own.put(w, 0);
    }
    records::save(g.steam.appid, &recs)?;
    tx.commit();
    if !on {
        let mut old = Own::default();
        old.put(w, now);
        discard(g, old);
    }
    tidy(g, w);
    Ok(())
}

/// Before "Restore to vanilla": the shared sets come back. The settings of the profiles go to
/// the trash; their saves stay in the store.
pub fn restore(g: &Game, recs: &mut Records) -> Result<()> {
    if recs.own.is_shared() && recs.profiles.is_empty() {
        return Ok(());
    }
    let mut tx = Deploy::new(g.dir());
    for w in ALL {
        swap(g, &mut tx, w, recs.own.of(w), 0)?;
    }
    if recs.own.saves != 0 {
        crate::log::line(&format!("{}: the saves of the profile in use are in {}", g.steam.name, store(g, What::Saves).join(recs.own.saves.to_string()).display()));
    }
    recs.own = Own::default();
    for p in recs.profiles.values_mut() {
        p.own.settings = 0;
    }
    records::save(g.steam.appid, recs)?;
    tx.commit();
    let settings = store(g, What::Settings);
    if exists(&settings) {
        mods::trash(&settings).with_context(|| settings.display().to_string())?;
    }
    tidy(g, What::Saves);
    Ok(())
}
