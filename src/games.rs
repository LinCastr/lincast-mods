//! Which games can be modded, and with which loader.

use crate::defs::{self, GameDef};
use crate::steam::{self, SteamGame};
use std::path::{Path, PathBuf};

// "MelonLoader" is the product's name, not a stutter.
#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Loader {
    MelonLoader,
    BepInEx,
    Smapi,
    /// No loader: mods are files the game reads from its own folder (see `defs`).
    Files,
}

impl Loader {
    pub fn label(self) -> &'static str {
        match self {
            Loader::MelonLoader => "MelonLoader",
            Loader::BepInEx => "BepInEx",
            Loader::Smapi => "SMAPI",
            Loader::Files => "",
        }
    }

    /// Folder (relative to the game) holding the enabled mods.
    pub fn mods_dir(self) -> &'static str {
        match self {
            Loader::MelonLoader => "Mods",
            Loader::BepInEx => "BepInEx/plugins",
            Loader::Smapi => "Mods",
            Loader::Files => "",
        }
    }

    /// DLL that Proton must load from the game folder (`WINEDLLOVERRIDES`).
    pub fn proxy_dll(self) -> Option<&'static str> {
        match self {
            Loader::MelonLoader => Some("version"),
            Loader::BepInEx => Some("winhttp"),
            Loader::Smapi | Loader::Files => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Game {
    pub steam: SteamGame,
    /// Loader actually installed in the game folder.
    pub installed_loader: Option<Loader>,
    /// Loader the game uses (the installed one or, for a known game, the expected one).
    pub loader: Loader,
    pub nexus: Option<String>,
    /// Definition of a game the app knows.
    pub def: Option<&'static GameDef>,
}

/// "Slime Rancher 2" → "slimerancher2": how the Nexus builds the domain of most
/// games (stardewvalley, bloonstd6, megabonk...).
fn as_nexus_domain(name: &str) -> String {
    name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
}

impl Game {
    /// Is this the game of that Nexus domain? Uses the known table and, for the rest,
    /// the Steam name in domain form.
    pub fn matches_nexus(&self, domain: &str) -> bool {
        let d = domain.to_lowercase();
        self.nexus.as_ref().is_some_and(|n| *n == d) || as_nexus_domain(&self.steam.name) == d
    }

    /// The game of a Nexus domain. Two may share one (Skyrim VR uses the mods of Special Edition): then the one that
    /// is open.
    pub fn of_nexus(games: &[Game], domain: &str, open: Option<usize>) -> Option<usize> {
        open.filter(|i| games.get(*i).is_some_and(|g| g.matches_nexus(domain))).or_else(|| games.iter().position(|g| g.matches_nexus(domain)))
    }

    /// Game "domain" on the Nexus (stardewvalley, slimerancher2...).
    pub fn nexus_domain(&self) -> String {
        self.nexus.clone().unwrap_or_else(|| as_nexus_domain(&self.steam.name))
    }

    pub fn dir(&self) -> &Path {
        &self.steam.dir
    }

    /// Folder of the enabled mods, relative to the game.
    pub fn mods_rel(&self) -> &str {
        match self.def {
            Some(d) if self.loader == Loader::Files => &d.mods,
            _ => self.loader.mods_dir(),
        }
    }

    /// What loads the mods: the loader or, without one, the folder they go to.
    pub fn kind(&self) -> String {
        match (self.loader, self.mods_rel()) {
            (Loader::Files, "") => tr!("Game folder", "Pasta do jogo"),
            (Loader::Files, dir) => {
                let dir = dir.strip_prefix(crate::deploy::USER).map_or(dir, |d| d.trim_start_matches('/'));
                tr!("{dir} folder", "Pasta {dir}")
            }
            (l, _) => l.label().to_string(),
        }
    }

    /// DLLs that Proton must load from the game folder instead of its own.
    pub fn dlls(&self) -> Vec<String> {
        match self.def {
            Some(d) if self.loader == Loader::Files => {
                let there = d.dlls.iter().map(Path::new).filter(|p| self.dir().join(p).is_file());
                there.filter_map(|p| p.file_stem()).map(|s| s.to_string_lossy().to_lowercase()).chain(crate::reloaded::proxy(self)).collect()
            }
            _ => self.loader.proxy_dll().map(String::from).into_iter().collect(),
        }
    }

    /// What the mods that are on need and isn't in the game folder.
    pub fn missing(&self) -> Vec<&'static crate::defs::Need> {
        // me3 does what these do.
        let Some(d) = self.def.filter(|d| self.loader == Loader::Files && !d.needs.is_empty() && !crate::me3::applies(self)) else { return Vec::new() };
        let mods = crate::records::load(self.steam.appid).mods;
        let files: Vec<String> = mods.iter().filter(|r| r.off.is_none()).flat_map(|r| &r.files).map(|f| f.to_lowercase()).collect();
        // In the letter case of what is there: it may not be the one of the definition.
        let there = |n: &crate::defs::Need| n.has.iter().any(|h| crate::deploy::exists(&self.dir().join(crate::deploy::Names::new(self.dir()).fit(Path::new(h)))));
        let used = |n: &crate::defs::Need| {
            let k = n.mods.to_lowercase();
            files.iter().any(|f| k.strip_prefix('*').map_or_else(|| f.starts_with(&k), |ext| f.ends_with(ext)))
        };
        let mut out: Vec<&crate::defs::Need> = d.needs.iter().filter(|n| used(n) && !there(n)).collect();
        out.dedup_by(|a, b| a.name == b.name);
        out
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.dir().join(self.mods_rel())
    }

    /// Where the link to the user's folder leads, for the games that have one. A Linux game has the same folder in
    /// the home, and Unity's own place for AppData/LocalLow.
    pub fn user_dir(&self) -> Option<PathBuf> {
        let rel = self.def.filter(|_| self.loader == Loader::Files)?.user.as_ref()?;
        if !self.steam.uses_proton() {
            return Some(crate::steam::home().join(rel.strip_prefix("AppData/LocalLow/").map_or(rel.clone(), |r| format!(".config/unity3d/{r}"))));
        }
        Some(crate::plugins::user_dir(self)?.join(rel))
    }

    /// Where disabled mods live (out of the loader's sight, never deleted).
    pub fn disabled_dir(&self) -> PathBuf {
        self.dir().join(crate::deploy::DISABLED).join(self.mods_rel())
    }
}

pub fn detect_loader(dir: &Path) -> Option<Loader> {
    if dir.join("StardewModdingAPI.dll").is_file() || dir.join("StardewModdingAPI").is_file() {
        Some(Loader::Smapi)
    } else if dir.join("MelonLoader").is_dir() {
        Some(Loader::MelonLoader)
    } else if dir.join("BepInEx").is_dir() {
        Some(Loader::BepInEx)
    } else {
        None
    }
}

fn from_steam(s: SteamGame) -> Option<Game> {
    let def = defs::find(&s);
    let installed = detect_loader(&s.dir).or(def.map(|d| d.loader).filter(|l| *l == Loader::Files));
    let loader = installed.or(def.map(|d| d.loader))?;
    Some(Game { installed_loader: installed, loader, nexus: def.and_then(|d| d.nexus.clone()), def, steam: s })
}

/// Every installed game: Steam's, then the other launchers' (a game that is in both, such as a
/// Steam game added to Lutris, counts as Steam's).
pub fn installed() -> Vec<SteamGame> {
    let real = |g: &SteamGame| std::fs::canonicalize(&g.dir).unwrap_or_else(|_| g.dir.clone());
    let mut all = steam::installed_games();
    let dirs: std::collections::HashSet<_> = all.iter().map(real).collect();
    all.extend(crate::launchers::installed_games().into_iter().filter(|g| !dirs.contains(&real(g))));
    all.sort_by_key(|g| g.name.to_lowercase());
    all
}

/// Installed games that have a loader or that the app knows how to mod.
pub fn moddable_games() -> Vec<Game> {
    installed().into_iter().filter_map(from_steam).collect()
}

pub fn find(query: &str) -> Option<Game> {
    let games = moddable_games();
    if let Ok(id) = query.parse::<u32>() {
        return games.into_iter().find(|g| g.steam.appid == id);
    }
    let q = query.to_lowercase();
    games.into_iter().find(|g| g.steam.name.to_lowercase().contains(&q))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_from_name() {
        assert_eq!(as_nexus_domain("Slime Rancher 2"), "slimerancher2");
        assert_eq!(as_nexus_domain("Megabonk"), "megabonk");
        assert_eq!(as_nexus_domain("Bloons TD 6"), "bloonstd6");
    }
}
