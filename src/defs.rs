//! Game definitions: the ones in assets/games.toml and the user's, in
//! ~/.config/linmods/games/*.toml. The format is documented in docs/games.md.

use crate::games::Loader;
use crate::records::is_safe;
use crate::steam::SteamGame;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const BUILT_IN: &str = include_str!("../assets/games.toml");
/// By its number, the repository answers under any name.
const LATEST: &str = "https://api.github.com/repositories/1414533155/contents/assets/games.toml?ref=main";

/// The list as it is in the repository now, so a new game doesn't wait for a version of the
/// app. Each version has its own copy: what comes with a newer one is newer.
fn latest_file() -> PathBuf {
    crate::meta::cache_root().join(format!("games-{}.toml", crate::update::VERSION))
}

/// The number at the top of a list; the ones from before there was one have none.
fn revision(text: &str) -> i64 {
    toml::from_str::<toml::Table>(text).ok().and_then(|t| t.get("revision")?.as_integer()).unwrap_or(0)
}

/// Downloads the list. Test builds only read it from a server of their own.
pub fn update() -> Result<()> {
    let server = std::env::var("LINMODS_UPDATE_SERVER").ok().filter(|_| cfg!(debug_assertions)).map(|s| format!("{s}/games.toml"));
    if server.is_none() && cfg!(debug_assertions) {
        return Ok(());
    }
    let r = crate::fetch::agent().get(server.as_deref().unwrap_or(LATEST)).set("Accept", "application/vnd.github.raw+json").timeout(std::time::Duration::from_secs(30)).call();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(r.map_err(|e| anyhow::anyhow!(e.to_string()))?.into_reader(), 1 << 20), &mut text)?;
    if known(&text)?.is_empty() {
        bail!("no games in the list");
    }
    let at = latest_file();
    if fs::read_to_string(&at).is_ok_and(|t| t == text) {
        return Ok(());
    }
    fs::create_dir_all(crate::meta::cache_root())?;
    let tmp = at.with_extension("part");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &at)?;
    reload();
    Ok(())
}

/// The games of a list that this version understands: a newer one may use keys it doesn't know.
fn known(text: &str) -> Result<Vec<GameDef>> {
    let v: toml::Table = toml::from_str(text)?;
    let games = v.get("game").and_then(|g| g.as_array()).cloned().unwrap_or_default();
    Ok(games.into_iter().filter_map(|g| check(vec![g.try_into().ok()?]).ok()).flatten().collect())
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameDef {
    pub name: String,
    #[serde(default)]
    pub steam: Vec<u32>,
    pub loader: Loader,
    /// The game's "domain" on the Nexus.
    #[serde(default)]
    pub nexus: Option<String>,
    /// The game's number on GameBanana, for names that don't match.
    #[serde(default)]
    pub gamebanana: Option<u64>,

    // The rest is for `loader = "files"`: mods are files copied into the game folder.
    /// Where mods go, relative to the game folder ("" is the game folder itself).
    #[serde(default)]
    pub mods: String,
    /// Folders of the game folder. An archive with one of them is laid over the game folder.
    #[serde(default)]
    pub roots: Vec<String>,
    /// File or folder that every mod folder has: the folder holding it is the mod.
    #[serde(default)]
    pub marker: Option<String>,
    /// The same for games whose kinds of mod go to different folders. The first that a folder has says which.
    #[serde(default)]
    pub markers: Vec<Marker>,
    /// Put before the name of a mod folder the app has to name itself.
    #[serde(default)]
    pub prefix: String,
    /// Mod folders whose name starts with the key go to this folder instead of `mods`.
    #[serde(default)]
    pub folders: BTreeMap<String, String>,
    /// What a mod has directly in `mods`: names, or "*.ext".
    #[serde(default)]
    pub inside: Vec<String>,
    /// What lies beside this in the archive goes to that folder: file names, "folder/" or "*.ext".
    #[serde(default)]
    pub beside: BTreeMap<String, String>,
    /// A folder of the Windows user where the game reads mods, which the other paths call
    /// ".linmods-user".
    #[serde(default)]
    pub user: Option<String>,
    /// Baldur's Gate 3's list of mods, in the Windows user's folder.
    #[serde(default)]
    pub modsettings: Option<String>,
    /// An Unreal Engine game: fills in what they all have in common (see `expand`).
    #[serde(default)]
    pub unreal: bool,
    /// The game wants each mod in a folder of its own in `mods`: the one that has something of
    /// `inside`.
    #[serde(default)]
    pub wrap: bool,
    /// RE Engine: mods can be .pak files, which the game only reads under names of its own
    /// (see `patches`).
    #[serde(default)]
    pub patches: bool,
    /// Where an Unreal game reads plugins (folders with an .uplugin); `expand` fills it in.
    #[serde(skip)]
    pub uplugins: Option<String>,
    /// Where an Unreal game reads the player's settings (Engine.ini…); `expand` fills it in.
    #[serde(skip)]
    pub configs: Option<String>,
    /// Dragon Age: Origins' list of add-ins, in the Windows user's folder (see `dragonage`).
    #[serde(default)]
    pub addins: Option<String>,
    /// Red Dead Redemption 2: its mods come in kinds that these keys can't tell (see `rdr2`).
    #[serde(default)]
    pub lml: bool,
    /// What me3 calls the game: it can start it with the mods (see `me3`).
    #[serde(default)]
    pub me3: Option<String>,
    /// What some of the mods don't work without, and the player has to get.
    #[serde(default)]
    pub needs: Vec<Need>,
    /// Programs that have to start in the place of the game's: the first one that is there.
    #[serde(default)]
    pub launch: Vec<Launch>,
    /// Loose files by extension → their folder.
    #[serde(default)]
    pub loose: BTreeMap<String, String>,
    /// DLLs that Proton must load from the game folder, when a mod brings them.
    #[serde(default)]
    pub dlls: Vec<String>,
    /// Plugins with a load order (.esp, .esm, .esl), and which of LOOT's lists sorts them.
    #[serde(default)]
    pub plugins: Option<crate::plugins::Kind>,
    /// The game's own settings files and its saves, for profiles that have their own. In the
    /// Windows user's folder, or "~/..." for a Linux game.
    #[serde(default)]
    pub settings: Vec<String>,
    #[serde(default)]
    pub saves: Vec<String>,
}

/// The folder that holds `has` (a name or "*.ext") is a mod, and goes to the folder `to`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marker {
    pub has: String,
    pub to: String,
    /// It can be a folder further in, named as a version of the game.
    #[serde(default)]
    pub versions: bool,
    /// Two folders with the same name are two mods, not versions of one: both go in, with the folder above in the name.
    #[serde(default)]
    pub all: bool,
}

/// Mods with files like `mods` ("folder/" or "*.ext") need `name`, which is there when one of
/// the files of `has` is.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Need {
    pub name: String,
    pub mods: String,
    pub has: Vec<String>,
    pub page: String,
}

/// With `has` in the game folder, Steam must start `with` instead of `program`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    pub name: String,
    pub has: String,
    pub program: String,
    pub with: String,
    #[serde(default)]
    pub args: String,
}

#[derive(Deserialize)]
struct File {
    game: Vec<GameDef>,
}

fn parse(text: &str) -> Result<Vec<GameDef>> {
    check(toml::from_str::<File>(text)?.game)
}

fn check(games: Vec<GameDef>) -> Result<Vec<GameDef>> {
    for g in &games {
        let dirs = [&g.mods].into_iter().filter(|m| !m.is_empty()).chain(g.folders.values()).chain(g.loose.values()).chain(g.beside.values().filter(|b| !b.is_empty())).chain(&g.roots).chain(&g.dlls).chain(g.markers.iter().map(|m| &m.to));
        for d in dirs {
            if !is_safe(d) {
                bail!("{}: {}", g.name, tr!("{d:?} has to be a path inside the game folder", "{d:?} tem que ser um caminho dentro da pasta do jogo"));
            }
        }
        for p in g.settings.iter().chain(&g.saves).chain(&g.user).chain(&g.modsettings).chain(&g.addins) {
            let rel = p.strip_prefix("~/").unwrap_or(p);
            if rel.is_empty() || !is_safe(rel) {
                bail!("{}: {}", g.name, tr!("{p:?} has to be a path inside the user's folder", "{p:?} tem que ser um caminho dentro da pasta do usuário"));
            }
        }
        // These become part of a command.
        for l in &g.launch {
            let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "._-/ ".contains(c));
            if !is_safe(&l.has) || !is_safe(&l.with) || l.program.is_empty() || l.program.contains('/') || ![&l.program, &l.with, &l.args].into_iter().all(|s| plain(s)) {
                bail!("{}: {}", g.name, tr!("invalid `launch`: {}", "`launch` inválido: {}", l.name));
            }
        }
        for n in &g.needs {
            if n.has.is_empty() || !n.has.iter().all(|h| is_safe(h)) || !n.page.starts_with("https://") || !(n.mods.starts_with("*.") || n.mods.ends_with('/')) {
                bail!("{}: {}", g.name, tr!("invalid `needs`: {}", "`needs` inválido: {}", n.name));
            }
        }
        if let Some(n) = &g.nexus
            && (n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric()))
        {
            bail!("{}: {}", g.name, tr!("invalid Nexus name: {n:?}", "nome do Nexus inválido: {n:?}"));
        }
    }
    Ok(games)
}

pub fn user_dir() -> std::path::PathBuf {
    crate::config::dir().join("games")
}

struct Defs {
    games: Vec<GameDef>,
    problems: Vec<String>,
}

/// Read once and again when a file changes: what is replaced stays in memory, as games keep
/// pointing to it.
static ALL: Mutex<Option<&'static Defs>> = Mutex::new(None);

pub fn reload() {
    *ALL.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn all() -> &'static Defs {
    ALL.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| {
        let mut d = Defs { games: Vec::new(), problems: Vec::new() };
        let mut files: Vec<_> = fs::read_dir(user_dir()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
        files.sort();
        for p in files {
            let r = fs::read_to_string(&p).map_err(anyhow::Error::from).and_then(|t| parse(&t));
            match r.with_context(|| p.display().to_string()) {
                Ok(g) => d.games.extend(g),
                Err(e) => d.problems.push(format!("{e:#}")),
            }
        }
        d.games.extend(fs::read_to_string(latest_file()).ok().filter(|t| revision(t) >= revision(BUILT_IN)).and_then(|t| known(&t).ok()).unwrap_or_default());
        d.games.extend(parse(BUILT_IN).expect("assets/games.toml"));
        Box::leak(Box::new(d))
    })
}

/// Files of the user that couldn't be read, with the reason.
pub fn problems() -> &'static [String] {
    &all().problems
}

fn plain(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// Steam games go by AppID. The other launchers have none, and a definition may not list any:
/// then by name.
pub fn find(g: &SteamGame) -> Option<&'static GameDef> {
    let name = plain(&g.name);
    let d = all().games.iter().find(|d| match g.other.is_none() && !d.steam.is_empty() {
        true => d.steam.contains(&g.appid),
        false => plain(&d.name) == name,
    })?;
    if d.unreal { Some(expand(d, &g.dir)) } else { Some(d) }
}

/// The folder of an Unreal game's own files, beside "Engine".
pub fn unreal_project(dir: &Path) -> Option<String> {
    let names = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string());
    names.filter(|n| !n.eq_ignore_ascii_case("Engine") && dir.join(n).join("Content/Paks").is_dir()).min()
}

/// Unreal 4 names the folder of the settings like the .pak files: "WindowsNoEditor". Unreal 5 says "Windows".
fn config_folder(paks: &Path) -> &'static str {
    let mut names = fs::read_dir(paks).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string());
    if names.any(|n| n.contains("-WindowsNoEditor")) { "WindowsNoEditor" } else { "Windows" }
}

/// What every Unreal game has: .pak mods in Content/Paks/~mods, and UE4SS beside the program
/// with its own folder of mods.
fn expand(d: &'static GameDef, dir: &Path) -> &'static GameDef {
    static DONE: Mutex<Vec<(PathBuf, GameDef, &'static GameDef)>> = Mutex::new(Vec::new());
    let Some(p) = unreal_project(dir) else { return d };
    let bin = format!("{p}/Binaries/Win64");
    // UE4SS kept its mods beside the program until version 3.
    let scripts = if dir.join(&bin).join("Mods").is_dir() && !dir.join(&bin).join("ue4ss").is_dir() { format!("{bin}/Mods") } else { format!("{bin}/ue4ss/Mods") };
    let paks = format!("{p}/Content/Paks");
    let mut n = d.clone();
    if n.mods.is_empty() {
        n.mods = format!("{paks}/~mods");
    }
    n.roots.extend([p.clone(), "Engine".into()]);
    for (k, to) in [("LogicMods/", &paks), ("~mods/", &paks), ("Paks/", &format!("{p}/Content")), ("Content/", &p), ("Binaries/", &p), ("dwmapi.dll", &bin), ("ue4ss/", &bin)] {
        n.beside.entry(k.into()).or_insert_with(|| to.clone());
    }
    n.uplugins = Some(format!("{p}/Mods"));
    // Only the Windows version keeps them in the prefix.
    if n.user.is_none() && dir.join(&bin).is_dir() {
        n.user = Some(format!("AppData/Local/{p}"));
        n.configs = Some(format!("{}/Saved/Config/{}", crate::deploy::USER, config_folder(&dir.join(&paks))));
    }
    // DLLs that load others, under names that the game asks Windows for.
    for dll in ["xinput1_3.dll", "dsound.dll", "version.dll", "winmm.dll", "dxgi.dll"] {
        n.beside.entry(dll.into()).or_insert_with(|| bin.clone());
        n.dlls.push(format!("{bin}/{dll}"));
    }
    n.beside.entry("*.asi".into()).or_insert_with(|| bin.clone());
    for ext in ["pak", "ucas", "utoc"] {
        n.loose.entry(ext.into()).or_insert_with(|| format!("{paks}/~mods"));
    }
    if n.marker.is_none() {
        n.marker = Some("Scripts".into());
        n.folders.insert(String::new(), scripts.clone());
    }
    n.dlls.push(format!("{bin}/dwmapi.dll"));
    n.needs.push(Need {
        name: "UE4SS".into(),
        mods: format!("{scripts}/"),
        has: ["dwmapi.dll", "xinput1_3.dll", "UE4SS.dll"].map(|f| format!("{bin}/{f}")).into(),
        page: "https://github.com/UE4SS-RE/RE-UE4SS/releases".into(),
    });
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((.., known)) = done.iter().find(|(at, def, _)| at == dir && *def == n) {
        return known;
    }
    let new: &'static GameDef = Box::leak(Box::new(n.clone()));
    done.push((dir.to_path_buf(), n, new));
    new
}

/// Adds an Unreal game that the app doesn't know to the user's definitions.
pub fn add_unreal(g: &SteamGame) -> Result<()> {
    if unreal_project(&g.dir).is_none() {
        bail!("{}", tr!("{} isn't an Unreal Engine game", "{} não é um jogo de Unreal Engine", g.name));
    }
    if find(g).is_some() {
        return Ok(());
    }
    let name = plain(&g.name);
    fs::create_dir_all(user_dir())?;
    let steam = if g.other.is_none() { format!("steam = [{}]\n", g.appid) } else { String::new() };
    let text = format!("[[game]]\nname = {}\n{steam}loader = \"files\"\nunreal = true\n", toml::Value::from(g.name.as_str()));
    parse(&text)?;
    let at = user_dir().join(format!("{}.toml", if name.is_empty() { g.appid.to_string() } else { name }));
    fs::write(&at, text).with_context(|| at.display().to_string())?;
    reload();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_games_are_valid() {
        let g = parse(BUILT_IN).unwrap();
        // Daggerfall Unity is on no store.
        assert!(g.iter().all(|g| (!g.steam.is_empty() || g.name == "Daggerfall Unity") && g.nexus.is_some()));
        let mut ids: Vec<u32> = g.iter().flat_map(|g| g.steam.clone()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "two games with the same AppID");
    }

    #[test]
    fn a_newer_list_is_read_as_far_as_possible() {
        let g = known("[[game]]\nname = \"A\"\nloader = \"files\"\n[[game]]\nname = \"B\"\nloader = \"files\"\nnew_key = 1\n[[game]]\nname = \"C\"\nloader = \"files\"\nmods = \"../x\"\n").unwrap();
        assert_eq!(g.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["A"]);
        assert!(known("not toml").is_err());
    }

    #[test]
    fn bad_definitions_are_refused() {
        let def = |extra: &str| parse(&format!("[[game]]\nname = \"X\"\nloader = \"files\"\n{extra}\n"));
        assert!(def("mods = \"Data\"").is_ok());
        for bad in ["mods = \"../x\"", "mods = \"/etc\"", "loose = { a = \"..\" }", "dlls = [\"../a.dll\"]", "nexus = \"a/b\"", "saves = [\"../x\"]", "saves = [\"~/\"]", "typo = 1", "launch = [{ name = \"x\", has = \"a\", program = \"a.exe\", with = \"b.exe\'; rm\" }]"] {
            assert!(def(bad).is_err(), "{bad}");
        }
    }
}
