//! Plugins (.esp, .esm, .esl) of the Elder Scrolls and Fallout games: which ones the game
//! loads and in what order. The order files are read and written by libloadorder and sorted by
//! libloot, the libraries of LOOT itself, with LOOT's own lists.

use crate::games::Game;
use anyhow::{Context, Result, anyhow, bail};
use loadorder::{GameId, GameSettings, WritableLoadOrder};
use libloot::GameType;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Games with plugins, named as LOOT names its lists.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Oblivion,
    Skyrim,
    SkyrimSe,
    Fallout3,
    FalloutNv,
    Fallout4,
    Starfield,
}

impl Kind {
    fn ids(self) -> (GameId, GameType, &'static str) {
        match self {
            Kind::Oblivion => (GameId::Oblivion, GameType::Oblivion, "oblivion"),
            Kind::Skyrim => (GameId::Skyrim, GameType::Skyrim, "skyrim"),
            Kind::SkyrimSe => (GameId::SkyrimSE, GameType::SkyrimSE, "skyrimse"),
            Kind::Fallout3 => (GameId::Fallout3, GameType::Fallout3, "fallout3"),
            Kind::FalloutNv => (GameId::FalloutNV, GameType::FalloutNV, "falloutnv"),
            Kind::Fallout4 => (GameId::Fallout4, GameType::Fallout4, "fallout4"),
            Kind::Starfield => (GameId::Starfield, GameType::Starfield, "starfield"),
        }
    }

    /// Folder in AppData/Local. The GOG and Epic versions of some games have their own.
    fn local_dirs(self) -> &'static [&'static str] {
        match self {
            Kind::Oblivion => &["Oblivion"],
            Kind::Skyrim => &["Skyrim"],
            Kind::SkyrimSe => &["Skyrim Special Edition", "Skyrim Special Edition GOG", "Skyrim Special Edition EPIC"],
            Kind::Fallout3 => &["Fallout3"],
            Kind::FalloutNv => &["FalloutNV", "FalloutNV_Epic"],
            Kind::Fallout4 => &["Fallout4", "Fallout4 EPIC"],
            Kind::Starfield => &["Starfield"],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plugin {
    pub name: String,
    pub active: bool,
    /// The game always loads it (its own files): can't be turned off.
    pub fixed: bool,
    /// Plugins it needs that aren't on. The game closes at the start without them.
    pub missing: Vec<String>,
}

pub fn kind(g: &Game) -> Option<Kind> {
    g.def.filter(|_| g.loader == crate::games::Loader::Files)?.plugins
}

/// Plugins in the game's folder now, in lower case.
pub fn present(g: &Game) -> BTreeSet<String> {
    let is_plugin = |n: &String| [".esp", ".esm", ".esl"].iter().any(|e| n.ends_with(e));
    kind(g).into_iter().flat_map(|_| fs::read_dir(g.mods_dir())).flatten().flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).filter(is_plugin).collect()
}

/// The Windows user's folder in the game's prefix, once the game was opened.
pub fn user_dir(g: &Game) -> Option<PathBuf> {
    let users = crate::proton::prefix(&g.steam)?.join("drive_c/users");
    // Proton's user is always "steamuser"; Wine uses the login name.
    let mut names: Vec<PathBuf> = fs::read_dir(&users).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n != "Public") && p.is_dir()).collect();
    names.sort_by_key(|p| p.file_name().is_some_and(|n| n != "steamuser"));
    Some(names.into_iter().next().unwrap_or_else(|| users.join("steamuser")))
}

/// Where the game keeps its order: AppData/Local/<game> in the prefix.
fn local_dir(g: &Game, kind: Kind) -> Result<PathBuf> {
    let Some(user) = user_dir(g) else {
        bail!("{}", tr!("open {} once so its Windows folder is created, then try again", "abra {} uma vez para a pasta do Windows dele ser criada e tente de novo", g.steam.name));
    };
    let local = user.join("AppData/Local");
    let dirs = kind.local_dirs();
    Ok(local.join(dirs.iter().find(|d| local.join(d).is_dir()).unwrap_or(&dirs[0])))
}

fn open(g: &Game) -> Result<Box<dyn WritableLoadOrder + Send + Sync>> {
    let kind = kind(g).with_context(|| tr!("{} has no plugins", "{} não tem plugins", g.steam.name))?;
    let local = local_dir(g, kind)?;
    // Windows doesn't tell plugins.txt from Plugins.txt; the library does.
    for e in fs::read_dir(&local).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name != "Plugins.txt" && name.eq_ignore_ascii_case("Plugins.txt") && !local.join("Plugins.txt").exists() {
            fs::rename(e.path(), local.join("Plugins.txt"))?;
        }
    }
    let mut order = GameSettings::with_local_path(kind.ids().0, g.dir(), &local)?.into_load_order();
    order.load()?;
    // The older games only load what is in the file, their own masters included, and it is the
    // launcher that writes it. Without it, start as the launcher does.
    if !order.game_settings().active_plugins_file().exists() {
        let masters: Vec<String> = order.plugin_names().into_iter().filter(|n| n.to_lowercase().ends_with(".esm")).map(String::from).collect();
        for m in masters.iter().filter(|m| !order.is_active(m)).cloned().collect::<Vec<_>>() {
            order.activate(&m)?;
        }
    }
    Ok(order)
}

/// Every plugin in the game, in load order.
pub fn list(g: &Game) -> Result<Vec<Plugin>> {
    let order = open(g)?;
    let kind = kind(g).context("plugins")?;
    let names = order.plugin_names();
    let mut game = libloot::Game::with_local_path(kind.ids().1, g.dir(), &local_dir(g, kind)?)?;
    game.load_plugin_headers(&names.iter().map(Path::new).collect::<Vec<_>>())?;
    let missing = |n: &str| -> Vec<String> {
        let masters = game.plugin(n).and_then(|p| p.masters().ok()).unwrap_or_default();
        masters.into_iter().filter(|m| !order.is_active(m)).collect()
    };
    Ok(names
        .iter()
        .map(|n| Plugin { name: n.to_string(), active: order.is_active(n), fixed: order.game_settings().is_implicitly_active(n), missing: missing(n) })
        .collect())
}

pub fn set_active(g: &Game, name: &str, on: bool) -> Result<()> {
    let mut order = open(g)?;
    let real = order.plugin_names().into_iter().find(|n| n.eq_ignore_ascii_case(name)).map(String::from);
    let name = real.with_context(|| tr!("plugin not found: {name}", "plugin não encontrado: {name}"))?;
    if on { order.activate(&name)? } else { order.deactivate(&name)? }
    Ok(order.save()?)
}

/// After a mod was installed or turned on: its plugins, the ones that weren't `before`, are
/// turned on too. One that was already there stays as the user left it.
pub fn turn_on_new(g: &Game, before: &BTreeSet<String>) -> Result<()> {
    let new: Vec<String> = present(g).difference(before).cloned().collect();
    if new.is_empty() {
        return Ok(());
    }
    let mut order = open(g)?;
    let names: Vec<String> = order.plugin_names().into_iter().filter(|n| new.contains(&n.to_lowercase())).map(String::from).collect();
    for n in names {
        order.activate(&n)?;
    }
    Ok(order.save()?)
}

/// After a mod left: its plugins leave the game's list.
pub fn tidy(g: &Game) {
    let run = || -> Result<()> {
        if let Some(k) = kind(g)
            && crate::proton::prefix(&g.steam).is_some()
            && local_dir(g, k)?.is_dir()
        {
            open(g)?.save()?;
        }
        Ok(())
    };
    if let Err(e) = run() {
        crate::log::line(&format!("plugins of {}: {e:#}", g.steam.name));
    }
}

/// Version of the lists that this version of libloot reads.
const LISTS: &str = "v0.29";

/// LOOT's list for the game, downloaded at most once a day. Without network, the last one.
fn download(repo: &str, file: &str) -> Result<PathBuf> {
    let path = crate::meta::cache_root().join("loot").join(repo).join(file);
    let fresh = fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 24 * 3600));
    if fresh {
        return Ok(path);
    }
    let url = format!("https://raw.githubusercontent.com/loot/{repo}/{LISTS}/{file}");
    let get = || -> Result<()> {
        let text = crate::loaders::agent().get(&url).timeout(std::time::Duration::from_secs(30)).call()?.into_string()?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension("part");
        fs::write(&tmp, text)?;
        Ok(fs::rename(&tmp, &path)?)
    };
    match get() {
        Err(e) if !path.is_file() => Err(e.context(tr!("couldn't download LOOT's list", "não deu para baixar a lista do LOOT"))),
        _ => Ok(path),
    }
}

/// Puts the plugins in the order LOOT suggests. Returns how many moved.
pub fn sort(g: &Game) -> Result<usize> {
    let kind = kind(g).with_context(|| tr!("{} has no plugins", "{} não tem plugins", g.steam.name))?;
    let (_, game_type, repo) = kind.ids();
    let list = download(repo, "masterlist.yaml")?;
    let prelude = download("prelude", "prelude.yaml")?;
    sort_with(g, game_type, &local_dir(g, kind)?, &list, &prelude)
}

fn sort_with(g: &Game, game_type: GameType, local: &Path, list: &Path, prelude: &Path) -> Result<usize> {
    let mut game = libloot::Game::with_local_path(game_type, g.dir(), local)?;
    game.database().write().map_err(|_| anyhow!("database"))?.load_masterlist_with_prelude(list, prelude)?;
    game.load_current_load_order_state()?;
    let before: Vec<String> = game.load_order().into_iter().map(String::from).collect();
    let names: Vec<&str> = before.iter().map(String::as_str).collect();
    let paths: Vec<&Path> = names.iter().map(Path::new).collect();
    game.load_plugins(&paths)?;
    let after = game.sort_plugins(&names)?;
    let moved = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    if moved > 0 {
        game.set_load_order(&after.iter().map(String::as_str).collect::<Vec<_>>())?;
    }
    Ok(moved)
}
