//! A text about the system, the game and its mods, to paste in a bug report. It has no keys,
//! and the home folder and the user's name are left out.

use crate::games::Game;
use crate::{log, mods, nexus, records, steam};
use std::fmt::Write;
use std::fs;

const LOG_LINES: usize = 40;

fn os_name() -> String {
    let text = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|n| n.trim_matches('"').to_string());
    name.unwrap_or_else(|| "Linux".into())
}

fn env(name: &str) -> String {
    std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "-".into())
}

/// Takes the home folder and the user's name out of the text.
fn anonymous(text: &str, home: &str, user: &str) -> String {
    let mut out = text.to_string();
    if home.len() > 1 {
        out = out.replace(home, "~");
    }
    // A short name could be part of any word.
    if user.len() > 3 {
        out = out.replace(user, "<user>");
    }
    out
}

pub fn report(game: Option<&Game>) -> String {
    let mut t = String::new();
    let kind = match (option_env!("LINMODS_RELEASE").is_some(), crate::update::appimage().is_some()) {
        (true, true) => "AppImage",
        (true, false) => "release",
        _ => "built from source",
    };
    let _ = writeln!(t, "lin-mods {} ({kind})", crate::update::VERSION);
    let _ = writeln!(t, "System: {}, {}, {}", os_name(), env("XDG_CURRENT_DESKTOP"), env("XDG_SESSION_TYPE"));
    let tools = ["7z", "bsdtar", "protontricks", "xdg-open", "wl-copy", "xclip"];
    let (have, lack): (Vec<&str>, Vec<&str>) = tools.into_iter().partition(|c| crate::install::have(c));
    let _ = writeln!(t, "Programs: {}; missing: {}", have.join(", "), if lack.is_empty() { "none".into() } else { lack.join(", ") });
    let _ = writeln!(t, "Steam folders: {}; other launchers' games: {}", steam::steam_roots().len(), crate::launchers::installed_games().len());
    let _ = writeln!(t, "Nexus account: {}", if nexus::load_key().is_some() { "yes" } else { "no" });
    if let Some(g) = game {
        let recs = records::load(g.steam.appid);
        let loader = if g.installed_loader.is_some() { g.kind() } else { format!("{} not installed", g.loader.label()) };
        let from = g.steam.other.as_ref().map_or("Steam", |o| o.name);
        let _ = writeln!(t, "\nGame: {} ({}, {from}{})", g.steam.name, g.steam.appid, if g.steam.uses_proton() { ", Proton" } else { "" });
        let _ = writeln!(t, "Loader: {loader}; installed by the app: {}", recs.loader.as_ref().map_or("no", |l| l.name.as_str()));
        if let Some((name, option)) = crate::bethesda::missing_option(g).or_else(|| crate::loaders::missing_option(g)) {
            let _ = writeln!(t, "Launch option missing for {name}: {option}");
        }
        for n in g.missing() {
            let _ = writeln!(t, "Missing for some mods: {}", n.name);
        }
        let list = mods::list(g);
        let _ = writeln!(t, "Mods: {}, conflicts: {}, profiles: {}", list.len(), mods::contests(g).len(), crate::profiles::names(g).len());
        for m in &list {
            let from = match m.source {
                mods::Source::Nexus => ", Nexus",
                mods::Source::Thunderstore => ", Thunderstore",
                mods::Source::GameBanana => ", GameBanana",
                mods::Source::Unknown => "",
            };
            let _ = writeln!(t, "  [{}] {} {}{from}", if m.enabled { "x" } else { " " }, m.name, m.version.as_deref().unwrap_or("-"));
        }
    }
    if let Some((_, found)) = game.and_then(crate::problems::last_run) {
        let _ = writeln!(t, "\nProblems in the last run: {}", found.len());
        for p in &found {
            let _ = writeln!(t, "  {}: {}", p.name, p.text());
        }
    }
    let scripts = game.map(crate::witcher::check).unwrap_or_default();
    if !scripts.is_empty() {
        let _ = writeln!(t, "\nMods with scripts that don't match the game: {}", scripts.len());
        for p in &scripts {
            let _ = writeln!(t, "  {}: {}", p.name, p.text());
        }
    }
    for (name, what) in game.into_iter().flat_map(|g| crate::hades::problems(g).into_iter().chain(crate::me3::problems(g))) {
        let _ = writeln!(t, "\n{name}: {what}");
    }
    let _ = writeln!(t, "\nLog:");
    let text = fs::read_to_string(log::path()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    for l in &lines[lines.len().saturating_sub(LOG_LINES)..] {
        let _ = writeln!(t, "  {l}");
    }
    anonymous(&t, &steam::home().to_string_lossy(), &std::env::var("USER").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_paths_are_left_out() {
        let t = anonymous("moving /home/maria/Games/a to /run/media/maria/x", "/home/maria", "maria");
        assert_eq!(t, "moving ~/Games/a to /run/media/<user>/x");
        assert_eq!(anonymous("banana", "/", "ana"), "banana");
    }
}
