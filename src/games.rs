//! Which games can be modded, and with which loader.

use crate::steam::{self, SteamGame};
use std::path::{Path, PathBuf};

// "MelonLoader" is the product's name, not a stutter.
#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loader {
    MelonLoader,
    BepInEx,
    Smapi,
}

impl Loader {
    pub fn label(self) -> &'static str {
        match self {
            Loader::MelonLoader => "MelonLoader",
            Loader::BepInEx => "BepInEx",
            Loader::Smapi => "SMAPI",
        }
    }

    /// Folder (relative to the game) holding the enabled mods.
    pub fn mods_dir(self) -> &'static str {
        match self {
            Loader::MelonLoader => "Mods",
            Loader::BepInEx => "BepInEx/plugins",
            Loader::Smapi => "Mods",
        }
    }

    /// DLL that Proton must load from the game folder (`WINEDLLOVERRIDES`).
    pub fn proxy_dll(self) -> Option<&'static str> {
        match self {
            Loader::MelonLoader => Some("version"),
            Loader::BepInEx => Some("winhttp"),
            Loader::Smapi => None,
        }
    }
}

/// Known games: the expected loader and the game's "domain" on the Nexus.
struct Known {
    appid: u32,
    loader: Loader,
    nexus: &'static str,
}

const KNOWN: &[Known] = &[
    Known { appid: 413150, loader: Loader::Smapi, nexus: "stardewvalley" },
    Known { appid: 1657630, loader: Loader::MelonLoader, nexus: "slimerancher2" },
    Known { appid: 960090, loader: Loader::MelonLoader, nexus: "bloonstd6" },
];

#[derive(Debug, Clone)]
pub struct Game {
    pub steam: SteamGame,
    /// Loader actually installed in the game folder.
    pub installed_loader: Option<Loader>,
    /// Loader the game uses (the installed one or, for a known game, the expected one).
    pub loader: Loader,
    pub nexus: Option<&'static str>,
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
        self.nexus.map(|n| n == d).unwrap_or(false) || as_nexus_domain(&self.steam.name) == d
    }

    /// Game "domain" on the Nexus (stardewvalley, slimerancher2...).
    pub fn nexus_domain(&self) -> String {
        self.nexus.map(String::from).unwrap_or_else(|| as_nexus_domain(&self.steam.name))
    }

    pub fn dir(&self) -> &Path {
        &self.steam.dir
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.dir().join(self.loader.mods_dir())
    }

    /// Where disabled mods live (out of the loader's sight, never deleted).
    pub fn disabled_dir(&self) -> PathBuf {
        self.dir().join(crate::deploy::DISABLED).join(self.loader.mods_dir())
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
    // Other launchers have no AppID to go by: the name in domain form is what's left.
    let domain = as_nexus_domain(&s.name);
    let known = KNOWN.iter().find(|k| if s.other.is_some() { k.nexus == domain } else { k.appid == s.appid });
    let installed = detect_loader(&s.dir);
    let loader = installed.or(known.map(|k| k.loader))?;
    Some(Game {
        installed_loader: installed,
        loader,
        nexus: known.map(|k| k.nexus),
        steam: s,
    })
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
