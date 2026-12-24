//! Games from other launchers: Heroic (Epic, GOG, Amazon, sideloaded), Lutris, Bottles
//! and Faugus Launcher.
//! They become the same `SteamGame` the rest of the app works with, plus how to start them
//! and where their Wine prefix is.

use crate::steam::SteamGame;
use std::fs;
use std::path::{Path, PathBuf};

/// What a game has when it isn't from Steam.
#[derive(Debug, Clone, PartialEq)]
pub struct Launcher {
    pub name: &'static str,
    /// Command that starts the game.
    pub run: Vec<String>,
    pub prefix: Option<PathBuf>,
    /// Start of the command that runs another program in the prefix, when the launcher has one.
    pub exe: Option<Vec<String>>,
}

/// Number that stands for the AppID in records and settings: the same every time for a game,
/// and above anything Steam uses (it still fits an i32).
fn id(launcher: &str, key: &str) -> u32 {
    let hash = format!("{launcher}/{key}").bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    0x4000_0000 | (hash & 0x3fff_ffff)
}

fn game(launcher: &'static str, key: &str, name: String, dir: PathBuf, run: Vec<String>, prefix: Option<PathBuf>) -> SteamGame {
    SteamGame { appid: id(launcher, key), name, dir, other: Some(Launcher { name: launcher, run, prefix, exe: None }) }
}

fn heroic_roots() -> Vec<PathBuf> {
    let h = crate::steam::home();
    [h.join(".config/heroic"), h.join(".var/app/com.heroicgameslauncher.hgl/config/heroic")]
        .into_iter()
        .filter(|p| p.is_dir())
        .collect()
}

fn lutris_dirs() -> Vec<PathBuf> {
    let h = crate::steam::home();
    [
        h.join(".local/share/lutris/games"),
        h.join(".config/lutris/games"),
        h.join(".var/app/net.lutris.Lutris/data/lutris/games"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect()
}

fn read_json(p: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string(p).ok()?).ok()
}

fn s(v: &serde_json::Value, k: &str) -> Option<String> {
    v[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

/// Titles of the games in Heroic's cached store lists (installed.json of GOG and Amazon has none).
fn heroic_title(root: &Path, list: &str, app: &str) -> Option<String> {
    let v = read_json(&root.join("store_cache").join(list))?;
    let games = v["games"].as_array().or_else(|| v["library"].as_array())?;
    games.iter().find(|g| g["app_name"] == app).and_then(|g| s(g, "title"))
}

fn heroic(root: &Path, out: &mut Vec<SteamGame>) {
    let mut push = |runner: &str, app: Option<String>, name: Option<String>, dir: Option<String>| {
        let (Some(app), Some(dir)) = (app, dir.map(PathBuf::from).filter(|d| d.is_dir())) else { return };
        let name = name.unwrap_or_else(|| dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        let prefix = read_json(&root.join(format!("GamesConfig/{app}.json"))).and_then(|c| s(&c[&app], "winePrefix")).map(PathBuf::from);
        let run = vec!["xdg-open".into(), format!("heroic://launch/{runner}/{app}")];
        out.push(game("Heroic", &format!("{runner}/{app}"), name, dir, run, prefix));
    };
    // Epic (legendary): { "<app>": { "title", "install_path", "is_dlc" } }
    if let Some(serde_json::Value::Object(m)) = read_json(&root.join("legendaryConfig/legendary/installed.json")) {
        for (app, g) in m.iter().filter(|(_, g)| !g["is_dlc"].as_bool().unwrap_or(false)) {
            push("legendary", Some(app.clone()), s(g, "title"), s(g, "install_path"));
        }
    }
    // GOG: { "installed": [ { "appName", "install_path", "is_dlc" } ] }; Amazon (nile): [ { "id", "path" } ]
    if let Some(v) = read_json(&root.join("gog_store/installed.json")) {
        for g in v["installed"].as_array().into_iter().flatten().filter(|g| !g["is_dlc"].as_bool().unwrap_or(false)) {
            let app = s(g, "appName");
            let title = app.as_ref().and_then(|a| heroic_title(root, "gog_library.json", a));
            push("gog", app, title, s(g, "install_path"));
        }
    }
    if let Some(v) = read_json(&root.join("nile_store/installed.json")) {
        for g in v.as_array().into_iter().flatten() {
            let app = s(g, "id");
            let title = app.as_ref().and_then(|a| heroic_title(root, "nile_library.json", a));
            push("nile", app, title, s(g, "path"));
        }
    }
    // Sideloaded: { "games": [ { "app_name", "title", "folder_name", "is_installed", "install": { "executable" } } ] }
    if let Some(v) = read_json(&root.join("sideload_apps/library.json")) {
        for g in v["games"].as_array().into_iter().flatten().filter(|g| g["is_installed"].as_bool().unwrap_or(true)) {
            let exe_dir = s(&g["install"], "executable").and_then(|e| Path::new(&e).parent().map(|p| p.to_string_lossy().to_string()));
            push("sideload", s(g, "app_name"), s(g, "title"), exe_dir.or_else(|| s(g, "folder_name")));
        }
    }
}

/// The parts of a Lutris game .yml we need: top-level `name:` and, inside the top-level
/// `game:` block, `exe:`, `working_dir:` and `prefix:`. Simple enough to read by line.
fn lutris_yml(text: &str) -> (Option<String>, Option<PathBuf>, Option<PathBuf>) {
    let (mut name, mut exe, mut work, mut prefix) = (None, None, None, None);
    let mut in_game = false;
    for line in text.lines() {
        let indented = line.starts_with(' ');
        let t = line.trim();
        let value = |k: &str| t.strip_prefix(k).map(|v| v.trim().trim_matches(['"', '\'']).to_string()).filter(|v| !v.is_empty());
        if !indented {
            in_game = t == "game:";
            if let Some(v) = value("name:") {
                name = Some(v);
            }
        } else if in_game && line.starts_with("  ") && !line.starts_with("   ") {
            exe = exe.or(value("exe:"));
            work = work.or(value("working_dir:"));
            prefix = prefix.or(value("prefix:"));
        }
    }
    let prefix: Option<PathBuf> = prefix.map(PathBuf::from);
    let dir = work.map(PathBuf::from).or_else(|| {
        let exe = PathBuf::from(exe?);
        // A relative exe is inside the Wine prefix.
        let exe = if exe.is_absolute() { exe } else { prefix.as_ref()?.join(exe) };
        exe.parent().map(Path::to_path_buf)
    });
    (name, dir, prefix)
}

fn lutris(dir: &Path, out: &mut Vec<SteamGame>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "yml") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&p) else { continue };
        let (name, dir, prefix) = lutris_yml(&text);
        let Some(dir) = dir.filter(|d| d.is_dir()) else { continue };
        // The file is "<slug>-1780182510.yml".
        let slug = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let slug = slug.rsplit_once('-').filter(|(_, n)| n.chars().all(|c| c.is_ascii_digit())).map(|(s, _)| s.to_string()).unwrap_or(slug);
        let run = vec!["xdg-open".into(), format!("lutris:rungame/{slug}")];
        out.push(game("Lutris", &slug, name.unwrap_or_else(|| slug.clone()), dir, run, prefix));
    }
}

/// Folders holding bottles, and the command that runs Bottles from there.
fn bottles_dirs() -> Vec<(PathBuf, Vec<String>)> {
    let h = crate::steam::home();
    let flatpak = ["flatpak", "run", "--command=bottles-cli", "com.usebottles.bottles"];
    [
        (h.join(".var/app/com.usebottles.bottles/data/bottles"), flatpak.map(String::from).to_vec()),
        (h.join(".local/share/bottles"), vec!["bottles-cli".to_string()]),
    ]
    .into_iter()
    .flat_map(|(root, cli)| {
        // The user can move the bottles to another folder.
        let custom = fs::read_to_string(root.join("data.yml")).ok().and_then(|t| {
            t.lines().find_map(|l| l.strip_prefix("custom_bottles_path:")).map(yml_text).filter(|p| p.starts_with('/')).map(PathBuf::from)
        });
        [Some(root.join("bottles")), custom].into_iter().flatten().map(move |d| (d, cli.clone()))
    })
    .filter(|(d, _)| d.is_dir())
    .collect()
}

fn yml_text(v: &str) -> String {
    v.trim().trim_matches(['"', '\'']).to_string()
}

/// A bottle's name and its programs (name, path of the .exe), from bottle.yml.
fn bottle_yml(text: &str) -> (Option<String>, Vec<(String, String)>) {
    let (mut bottle, mut programs) = (None, Vec::new());
    let mut inside = false;
    let (mut name, mut path, mut removed) = (String::new(), String::new(), false);
    // The extra line closes the last program.
    for line in text.lines().chain(["End:"]) {
        let depth = line.len() - line.trim_start().len();
        let Some((key, value)) = line.trim().split_once(':') else { continue };
        if depth < 4 {
            if inside && !name.is_empty() && !path.is_empty() && !removed {
                programs.push((std::mem::take(&mut name), std::mem::take(&mut path)));
            }
            (name, path, removed) = Default::default();
        }
        match (depth, key) {
            (0, _) => {
                inside = key == "External_Programs";
                if key == "Name" {
                    bottle = Some(yml_text(value));
                }
            }
            (4, "name") => name = yml_text(value),
            (4, "path") => path = yml_text(value),
            (4, "removed") => removed = value.trim() == "true",
            _ => {}
        }
    }
    (bottle, programs)
}

/// `C:\Games\X.exe` as a path of this system.
fn unix_path(path: &str, prefix: &Path) -> PathBuf {
    match path.split_at_checked(2) {
        Some((drive, rest)) if drive.ends_with(':') => {
            let rest = rest.replace('\\', "/");
            let rest = rest.trim_start_matches('/');
            if drive.eq_ignore_ascii_case("z:") { Path::new("/").join(rest) } else { prefix.join(format!("drive_{}", drive[..1].to_lowercase())).join(rest) }
        }
        _ => PathBuf::from(path),
    }
}

fn bottles(dir: &Path, cli: &[String], out: &mut Vec<SteamGame>) {
    for prefix in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        let Ok(text) = fs::read_to_string(prefix.join("bottle.yml")) else { continue };
        let (bottle, programs) = bottle_yml(&text);
        let Some(bottle) = bottle else { continue };
        for (name, path) in programs {
            let Some(dir) = unix_path(&path, &prefix).parent().map(Path::to_path_buf).filter(|d| d.is_dir()) else { continue };
            let args = ["run", "-b", &bottle, "-p", &name].map(String::from);
            let run = cli.iter().cloned().chain(args).collect();
            let mut g = game("Bottles", &format!("{bottle}/{name}"), name, dir, run, Some(prefix.clone()));
            if let Some(l) = &mut g.other {
                l.exe = Some(cli.iter().cloned().chain(["run", "-b", &bottle, "-e"].map(String::from)).collect());
            }
            out.push(g);
        }
    }
}

/// Where Faugus Launcher keeps its files (data, settings), and the command that runs it.
fn faugus_dirs() -> Vec<(PathBuf, PathBuf, Vec<String>)> {
    let h = crate::steam::home();
    let app = h.join(".var/app/io.github.Faugus.faugus-launcher");
    let flatpak = ["flatpak", "run", "io.github.Faugus.faugus-launcher"].map(String::from).to_vec();
    [(h.join(".local/share"), h.join(".config"), vec!["faugus-launcher".to_string()]), (app.join("data"), app.join("config"), flatpak)]
        .into_iter()
        .map(|(d, c, cmd)| (d.join("faugus-launcher"), c.join("faugus-launcher"), cmd))
        .collect()
}

/// `$HOME/x` and `~/x`, which Faugus accepts in its paths.
fn expanded(path: &str) -> PathBuf {
    let home = crate::steam::home();
    match ["~/", "$HOME/", "${HOME}/"].iter().find_map(|p| path.strip_prefix(p)) {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

/// games.json: [ { "gameid", "title", "path", "prefix", "epic_app", "gog_app" } ]. Older
/// versions have it with the settings.
fn faugus(data: &Path, config: &Path, cmd: &[String], out: &mut Vec<SteamGame>) {
    let Some(v) = read_json(&data.join("games.json")).or_else(|| read_json(&config.join("games.json"))) else { return };
    let store = |list: &str, app: Option<String>| s(&read_json(&config.join(list))?[&app?], "install_path").map(PathBuf::from);
    for g in v.as_array().into_iter().flatten() {
        let Some(id) = s(g, "gameid") else { continue };
        let dir = store("legendary/installed.json", s(g, "epic_app"))
            .or_else(|| store("gog/installed.json", s(g, "gog_app")))
            .or_else(|| expanded(&s(g, "path")?).parent().map(Path::to_path_buf));
        // A game that Faugus starts through Steam has a number for a path.
        let Some(dir) = dir.filter(|d| d.is_absolute() && d.is_dir()) else { continue };
        let run = cmd.iter().cloned().chain(["--game".into(), id.clone()]).collect();
        out.push(game("Faugus", &id, s(g, "title").unwrap_or_else(|| id.clone()), dir, run, s(g, "prefix").map(|p| expanded(&p))));
    }
}

/// Installed games from Heroic, Lutris, Bottles and Faugus, sorted by name.
pub fn installed_games() -> Vec<SteamGame> {
    let mut out = Vec::new();
    for r in heroic_roots() {
        heroic(&r, &mut out);
    }
    for d in lutris_dirs() {
        lutris(&d, &mut out);
    }
    for (d, cli) in bottles_dirs() {
        bottles(&d, &cli, &mut out);
    }
    for (data, config, cmd) in faugus_dirs() {
        faugus(&data, &config, &cmd, &mut out);
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|g| seen.insert(fs::canonicalize(&g.dir).unwrap_or_else(|_| g.dir.clone())));
    out.sort_by_key(|g| g.name.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lutris_yml() {
        let yml = "game:\n  exe: drive_c/Games/X/X.exe\n  prefix: /p\nname: My Game\nscript:\n  game:\n    exe: other.exe\n";
        let (name, dir, prefix) = lutris_yml(yml);
        assert_eq!(prefix, Some(PathBuf::from("/p")));
        assert_eq!(name.as_deref(), Some("My Game"));
        assert_eq!(dir, Some(PathBuf::from("/p/drive_c/Games/X")));
        let (name, dir, _) = lutris_yml("game:\n  exe: /g/Y/Y.exe\n  working_dir: /g/Y\n");
        assert_eq!((name, dir), (None, Some(PathBuf::from("/g/Y"))));
    }

    #[test]
    fn reads_bottle_yml() {
        let yml = "Arch: win64\nExternal_Programs:\n  aa-1:\n    arguments: ''\n    executable: X.exe\n    name: My Game\n    path: /g/X/X.exe\n    removed: false\n  bb-2:\n    name: Gone\n    path: /g/Y.exe\n    removed: true\n  cc-3:\n    name: Inside\n    path: C:\\Games\\Z\\Z.exe\nName: Gaming\nPath: Gaming\n";
        let (bottle, programs) = bottle_yml(yml);
        assert_eq!(bottle.as_deref(), Some("Gaming"));
        assert_eq!(programs, [("My Game".to_string(), "/g/X/X.exe".to_string()), ("Inside".into(), "C:\\Games\\Z\\Z.exe".into())]);
        assert_eq!(unix_path(&programs[1].1, Path::new("/b")), PathBuf::from("/b/drive_c/Games/Z/Z.exe"));
        assert_eq!(unix_path("Z:\\g\\a.exe", Path::new("/b")), PathBuf::from("/g/a.exe"));
    }

    #[test]
    fn reads_the_games_of_faugus() {
        let base = std::env::temp_dir().join(format!("lin-mods-faugus-{}", std::process::id()));
        let (data, config) = (base.join("data"), base.join("config"));
        for d in ["data", "config/legendary", "Games/X", "Games/Epic"] {
            fs::create_dir_all(base.join(d)).unwrap();
        }
        let at = |p: &str| base.join(p).display().to_string();
        fs::write(config.join("legendary/installed.json"), format!(r#"{{"Abc":{{"install_path":"{}"}}}}"#, at("Games/Epic"))).unwrap();
        let games = format!(
            r#"[{{"gameid":"x","title":"Game X","path":"{}","prefix":"{}","epic_app":""}},{{"gameid":"e","title":"Epic one","path":"","epic_app":"Abc"}},{{"gameid":"s","title":"Steam one","path":"413150","runner":"Steam"}},{{"gameid":"gone","title":"Gone","path":"/nowhere/g.exe"}}]"#,
            at("Games/X/x.exe"),
            at("prefix")
        );
        fs::write(data.join("games.json"), &games).unwrap();
        let mut out = Vec::new();
        faugus(&data, &config, &["faugus-launcher".into()], &mut out);
        let got: Vec<_> = out.iter().map(|g| (g.name.as_str(), g.dir.clone(), g.run_command().join(" "))).collect();
        assert_eq!(got, [("Game X", base.join("Games/X"), "faugus-launcher --game x".into()), ("Epic one", base.join("Games/Epic"), "faugus-launcher --game e".to_string())]);
        assert_eq!(out[0].other.as_ref().unwrap().prefix, Some(base.join("prefix")));
        // Where older versions had it.
        fs::rename(data.join("games.json"), config.join("games.json")).unwrap();
        let mut old = Vec::new();
        faugus(&data, &config, &["faugus-launcher".into()], &mut old);
        assert_eq!(old.len(), 2);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn ids_are_stable_and_out_of_steams_range() {
        assert_eq!(id("Heroic", "gog/1"), id("Heroic", "gog/1"));
        assert_ne!(id("Heroic", "gog/1"), id("Lutris", "gog/1"));
        assert!(id("Lutris", "x") >= 0x4000_0000 && i32::try_from(id("Lutris", "x")).is_ok());
    }
}
