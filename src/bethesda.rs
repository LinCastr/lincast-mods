//! What the Elder Scrolls and Fallout games need besides files in Data: their script extender
//! (SKSE and its siblings) has to start the game, and most of them ignore loose files until an
//! .ini says otherwise.

use crate::deploy::{Deploy, Names, exists};
use crate::games::Game;
use crate::plugins::{Kind, kind};
use crate::records::{self, Records, is_safe};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Extender {
    name: &'static str,
    /// The program that starts the game with the extender.
    pub loader: &'static str,
    /// What Steam starts. The loader takes its place, so the game runs with the extender from
    /// anywhere. Empty: Steam starts the game itself, which the loader needs under its own name.
    launchers: &'static [&'static str],
    /// The game itself, for the ones without a launcher.
    program: &'static str,
}

pub fn extender(k: Kind) -> Extender {
    let (name, loader, launchers): (_, _, &'static [&'static str]) = match k {
        Kind::Oblivion => ("OBSE", "obse_loader.exe", &["OblivionLauncher.exe"]),
        Kind::Skyrim => ("SKSE", "skse_loader.exe", &["SkyrimLauncher.exe"]),
        Kind::SkyrimSe => ("SKSE64", "skse64_loader.exe", &["SkyrimSELauncher.exe"]),
        Kind::Fallout3 => ("FOSE", "fose_loader.exe", &["Fallout3Launcher.exe", "FalloutLauncher.exe"]),
        Kind::FalloutNv => ("NVSE", "nvse_loader.exe", &["FalloutNVLauncher.exe"]),
        Kind::Fallout4 => ("F4SE", "f4se_loader.exe", &["Fallout4Launcher.exe"]),
        Kind::Starfield => ("SFSE", "sfse_loader.exe", &[]),
        Kind::SkyrimVr => ("SKSEVR", "sksevr_loader.exe", &[]),
        Kind::Fallout4Vr => ("F4SEVR", "f4sevr_loader.exe", &[]),
        // It comes with the game, whose launcher starts it.
        Kind::Enderal | Kind::EnderalSe => ("SKSE", "", &[]),
        // Its place and its launch option are in the game's definition.
        Kind::OblivionRemastered => ("OBSE64", "", &[]),
        // It loads by itself, with MGE XE.
        Kind::Morrowind => ("MWSE", "", &[]),
    };
    let program = match k {
        Kind::Starfield => "Starfield.exe",
        Kind::SkyrimVr => "SkyrimVR.exe",
        Kind::Fallout4Vr => "Fallout4VR.exe",
        _ => "",
    };
    Extender { name, loader, launchers, program }
}

/// The game's folder in "My Games". It exists once the game was opened: before that its own
/// launcher has to run, to write the first settings.
fn my_games(g: &Game, k: Kind) -> Option<PathBuf> {
    let names: &[&str] = match k {
        Kind::Oblivion => &["Oblivion", "Oblivion GOG"],
        Kind::Skyrim => &["Skyrim", "Skyrim GOG"],
        Kind::SkyrimSe => &["Skyrim Special Edition", "Skyrim Special Edition GOG", "Skyrim Special Edition EPIC"],
        Kind::SkyrimVr => &["Skyrim VR"],
        Kind::Enderal => &["Enderal", "Enderal GOG"],
        Kind::EnderalSe => &["Enderal Special Edition", "Enderal Special Edition GOG"],
        Kind::Fallout4Vr => &["Fallout4VR"],
        Kind::Fallout3 => &["Fallout3", "Fallout3 GOG"],
        Kind::FalloutNv => &["FalloutNV", "FalloutNV_Epic"],
        Kind::Fallout4 => &["Fallout4", "Fallout4 GOG", "Fallout4 EPIC"],
        Kind::Starfield => &["Starfield"],
        Kind::OblivionRemastered => &["Oblivion Remastered"],
        Kind::Morrowind => return None,
    };
    let user = crate::plugins::user_dir(g)?;
    let docs = ["Documents", "My Documents"].map(|d| user.join(d).join("My Games"));
    docs.iter().flat_map(|d| names.iter().map(|n| d.join(n))).find(|p| p.is_dir())
}

/// The launchers this game has, spelled as they are in its folder.
fn launchers(g: &Game, k: Kind) -> Vec<String> {
    // The 4 GB patch makes the game load NVSE by itself, and NVSE's loader refuses that copy.
    if k == Kind::FalloutNv && fs::read(g.dir().join("FalloutNV.exe")).is_ok_and(|b| b.windows(21).any(|w| w == b"nvse_steam_loader.dll")) {
        return Vec::new();
    }
    let mut names = Names::new(g.dir());
    let found = extender(k).launchers.iter().map(|l| names.fit(Path::new(l)).to_string_lossy().to_string());
    found.filter(|l| g.dir().join(l).is_file()).collect()
}

/// For the install of an extender: its loader also goes in the place of the game's launcher,
/// which is kept like any other file of the game. Returns what the user should know.
pub fn add_launcher(g: &Game, files: &mut Vec<(PathBuf, PathBuf)>) -> Option<String> {
    let k = kind(g)?;
    let ext = extender(k);
    let src = files.iter().find(|(_, rel)| rel.as_os_str().eq_ignore_ascii_case(ext.loader))?.0.clone();
    if ext.launchers.is_empty() {
        return g.steam.other.is_none().then(|| tr!("to play with {}, put this in the game's launch options on Steam: {}", "para jogar com o {}, coloque isto nas opções de inicialização do jogo na Steam: {}", ext.name, option(&ext)));
    }
    let recs = records::load(g.steam.appid);
    let opened = my_games(g, k).is_some();
    let all = launchers(g, k);
    files.extend(all.into_iter().filter(|l| opened || recs.owner(l).is_some()).map(|l| (src.clone(), l.into())));
    let (game, name) = (&g.steam.name, ext.name);
    (!opened).then(|| tr!("open {game} once so it writes its settings; from then on, Play here starts it with {name}", "abra o {game} uma vez para ele criar as configurações; depois disso, o Jogar daqui abre com o {name}"))
}

/// Steam's launch option that swaps the game's program for another.
pub fn swap(program: &str, with: &str, args: &str) -> String {
    let args = if args.is_empty() { String::new() } else { format!(" {args}") };
    format!("bash -c 'exec \"${{@/%{program}/{with}}}\"{args}' -- %command%")
}

fn option(e: &Extender) -> String {
    swap(e.program, e.loader, "")
}

/// The launch option that is missing for the extender to load.
pub fn missing_option(g: &Game) -> Option<(&'static str, String)> {
    let def = g.def.filter(|_| g.loader == crate::games::Loader::Files && !crate::me3::starts(g))?;
    if let Some(l) = def.launch.iter().find(|l| g.dir().join(&l.has).is_file()) {
        let set = crate::steam::launch_options(g.steam.appid).iter().any(|o| o.contains(&l.with));
        return (g.steam.other.is_none() && !set).then(|| (l.name.as_str(), swap(&l.program, &l.with, &l.args)));
    }
    let ext = extender(kind(g)?);
    let there = !ext.program.is_empty() && g.steam.other.is_none() && g.dir().join(ext.loader).is_file();
    (there && !crate::steam::launch_options(g.steam.appid).iter().any(|o| o.contains(ext.loader))).then(|| (ext.name, option(&ext)))
}

/// The mod with the extender and the launchers its loader isn't in the place of: the extender
/// came before the game was opened, or an update of the game brought its launcher back.
fn to_swap(g: &Game, recs: &Records) -> Option<(usize, String, Vec<String>)> {
    let k = kind(g)?;
    let loader = Names::new(g.dir()).fit(Path::new(extender(k).loader)).to_string_lossy().to_string();
    let i = recs.owner(&loader)?;
    my_games(g, k)?;
    let mine = |l: &String| recs.owner(l).is_none_or(|o| o == i);
    let wrong: Vec<String> = launchers(g, k).into_iter().filter(|l| mine(l) && !crate::install::same_content(&g.dir().join(l), &g.dir().join(&loader))).collect();
    (!wrong.is_empty()).then_some((i, loader, wrong))
}

/// Name of the extender, when it is installed but the game would start without it.
pub fn not_started(g: &Game) -> Option<&'static str> {
    to_swap(g, &records::load(g.steam.appid)).and_then(|_| kind(g)).map(|k| extender(k).name)
}

/// Brings the launcher and the .ini in line with the mods that are on. The caller holds the
/// game's lock.
pub fn sync(g: &Game) -> Result<()> {
    if crate::reloaded::applies(g) {
        crate::reloaded::sync(g)?;
    }
    if crate::larian::applies(g) {
        return crate::larian::sync(g);
    }
    if crate::dragonage::applies(g) {
        return crate::dragonage::sync(g);
    }
    if crate::patches::applies(g) {
        return crate::patches::sync(g);
    }
    if crate::folders::applies(g) {
        return crate::folders::sync(g);
    }
    if crate::hades::applies(g) {
        return crate::hades::sync(g);
    }
    if crate::me3::is_for(g) {
        return crate::me3::sync(g);
    }
    let Some(k) = kind(g) else { return Ok(()) };
    let mut recs = records::load(g.steam.appid);
    let swap = to_swap(g, &recs);
    let loose = rules(k).is_some() && uses_loose_files(g, &recs);
    if swap.is_none() && !loose && recs.loose.is_none() {
        return Ok(());
    }
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    if let Some((i, loader, wrong)) = swap {
        let mut tx = Deploy::new(g.dir());
        for l in wrong {
            let at = g.dir().join(&l);
            let kept = recs.keep_path(&l);
            tx.move_to(&at, &g.dir().join(&kept))?;
            tx.copy(&g.dir().join(&loader), &at)?;
            // The launcher of before the game's update has no use anymore.
            if let Some(old) = recs.originals.insert(l.clone(), kept).filter(|o| is_safe(o) && exists(&g.dir().join(o))) {
                tx.set_aside(&g.dir().join(old))?;
            }
            if !recs.mods[i].files.contains(&l) {
                recs.mods[i].files.push(l);
            }
        }
        records::save(g.steam.appid, &recs)?;
        tx.commit();
    }
    if loose { allow_loose_files(g, k, &mut recs) } else { undo_loose_files(g, k, &mut recs) }
}

/// `sync` for the end of an operation that already succeeded.
pub fn tidy(g: &Game) {
    if let Err(e) = sync(g) {
        crate::log::line(&format!("settings of {}: {e:#}", g.steam.name));
    }
}

/// `sync` for who doesn't hold the lock.
pub fn prepare(g: &Game) -> Result<()> {
    if !crate::reloaded::applies(g) && kind(g).is_none() && !crate::larian::applies(g) && !crate::dragonage::applies(g) && !crate::patches::applies(g) && !crate::folders::applies(g) && !crate::hades::applies(g) && !crate::me3::is_for(g) {
        return Ok(());
    }
    let _lock = records::lock(g.steam.appid)?;
    sync(g)?;
    crate::darktide::patch(g)
}

// ---- Loose files ---------------------------------------------------------------

/// What was in the .ini before the app allowed loose files, to put it back.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Loose {
    old: BTreeMap<String, Option<String>>,
    /// The app made the .ini.
    #[serde(default)]
    new_ini: bool,
    /// The app made the empty archive.
    #[serde(default)]
    archive: bool,
}

struct Rules {
    ini: &'static str,
    /// Where the game's first .ini comes from, in its folder.
    default: Option<&'static str>,
    keys: &'static [(&'static str, &'static str)],
    /// The older games compare dates with the first archive of the list: an empty one that is
    /// newer than the game's goes there (what Mod Organizer does). Name and format version.
    archive: Option<(&'static str, u8)>,
}

/// Skyrim always prefers loose files.
fn rules(k: Kind) -> Option<Rules> {
    const NEW: &[(&str, &str)] = &[("bInvalidateOlderFiles", "1"), ("sResourceDataDirsFinal", "")];
    const OLD: &[(&str, &str)] = &[("bInvalidateOlderFiles", "1"), ("SInvalidationFile", "")];
    Some(match k {
        Kind::Morrowind | Kind::Skyrim | Kind::SkyrimSe | Kind::SkyrimVr | Kind::Enderal | Kind::EnderalSe | Kind::OblivionRemastered => return None,
        Kind::Fallout4 => Rules { ini: "Fallout4Custom.ini", default: None, keys: NEW, archive: None },
        Kind::Fallout4Vr => Rules { ini: "Fallout4Custom.ini", default: None, keys: NEW, archive: None },
        Kind::Starfield => Rules { ini: "StarfieldCustom.ini", default: None, keys: NEW, archive: None },
        Kind::Fallout3 | Kind::FalloutNv => Rules { ini: "Fallout.ini", default: Some("Fallout_default.ini"), keys: OLD, archive: Some(("Fallout - Invalidation.bsa", 0x68)) },
        Kind::Oblivion => Rules { ini: "Oblivion.ini", default: Some("Oblivion_default.ini"), keys: OLD, archive: Some(("Oblivion - Invalidation.bsa", 0x67)) },
    })
}

const LIST: &str = "SArchiveList";

/// An archive with nothing in it but an empty "dummy.dds", as Mod Organizer writes it.
fn empty_archive(version: u8) -> Vec<u8> {
    let mut b = b"BSA\0\x68\0\0\0\x24\0\0\0\x03\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\0\0\x0a\0\0\0\x02\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0\x3e\0\0\0\0\xf9\xed\x05\x64\xfd\xc6\x50\x8e\0\0\0\0\x52\0\0\0dummy.dds\0\0\0\0\0".to_vec();
    b[4] = version;
    b
}

/// Does a mod that is on have files of its own in Data, outside archives?
fn uses_loose_files(g: &Game, recs: &Records) -> bool {
    let packed = |f: &str| [".esp", ".esm", ".esl", ".bsa", ".ba2"].iter().any(|e| f.to_lowercase().ends_with(e));
    let inside = |f: &String| records::is_inside(f, g.mods_rel()) && !packed(f);
    recs.mods.iter().filter(|r| r.off.is_none()).any(|r| r.files.iter().any(inside))
}

/// The .ini files are in Windows' encoding: read byte by byte, so that nothing is lost.
fn read(p: &Path) -> Result<String> {
    Ok(fs::read(p).with_context(|| tr!("opening {}", "abrindo {}", p.display()))?.into_iter().map(char::from).collect())
}

fn write(p: &Path, text: &str) -> Result<()> {
    let tmp = p.with_extension("lin-mods-tmp");
    fs::write(&tmp, text.chars().map(|c| c as u8).collect::<Vec<u8>>())?;
    if let Ok(m) = fs::metadata(p) {
        fs::set_permissions(&tmp, m.permissions())?;
    }
    fs::rename(&tmp, p).with_context(|| tr!("saving {}", "salvando {}", p.display()))
}

fn allow_loose_files(g: &Game, k: Kind, recs: &mut Records) -> Result<()> {
    let (Some(r), Some(dir)) = (rules(k), my_games(g, k)) else { return Ok(()) };
    let ini = dir.join(Names::new(&dir).fit(Path::new(r.ini)));
    let default = r.default.map(|d| g.dir().join(Names::new(g.dir()).fit(Path::new(d))));
    let mut text = match default.filter(|_| !ini.exists()) {
        Some(d) => read(&d)?,
        None if ini.exists() => read(&ini)?,
        None => String::new(),
    };
    let before = text.clone();
    let mut state = recs.loose.clone().unwrap_or_else(|| Loose { new_ini: !ini.exists(), ..Default::default() });
    let mut set = |text: &mut String, key: &str, value: &str| {
        state.old.entry(key.into()).or_insert_with(|| get(text, key).map(String::from));
        *text = with(text, key, Some(value));
    };
    if let Some((name, _)) = r.archive {
        // Without the game's own archives in it, the list would leave the game with none.
        let list = get(&text, LIST).filter(|l| !l.is_empty()).with_context(|| tr!("{} has no {LIST}", "{} não tem {LIST}", ini.display()))?;
        let rest = list.split(',').map(str::trim).filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case(name));
        let list = std::iter::once(name).chain(rest).collect::<Vec<_>>().join(", ");
        set(&mut text, LIST, &list);
    }
    for (key, value) in r.keys {
        set(&mut text, key, value);
    }
    let mut tx = Deploy::new(g.dir());
    if let Some((name, version)) = r.archive {
        let to = g.mods_dir().join(name);
        if !exists(&to) {
            let tmp = crate::install::TempDir::new()?;
            fs::write(tmp.0.join("a"), empty_archive(version))?;
            tx.copy(&tmp.0.join("a"), &to)?;
            state.archive = true;
        }
    }
    recs.loose = Some(state);
    records::save(g.steam.appid, recs)?;
    tx.commit();
    if text != before || !ini.exists() { write(&ini, &text) } else { Ok(()) }
}

/// Puts the .ini back, except what somebody changed after the app.
fn undo_loose_files(g: &Game, k: Kind, recs: &mut Records) -> Result<()> {
    let (Some(state), Some(r)) = (recs.loose.clone(), rules(k)) else { return Ok(()) };
    if let Some(dir) = my_games(g, k) {
        let ini = dir.join(Names::new(&dir).fit(Path::new(r.ini)));
        if ini.exists() {
            let before = read(&ini)?;
            let mut text = before.clone();
            for (key, value) in r.keys {
                if get(&text, key) == Some(*value) {
                    text = with(&text, key, state.old.get(*key).and_then(|v| v.as_deref()));
                }
            }
            if let (Some((name, _)), Some(list)) = (r.archive, get(&text, LIST))
                && !state.old.get(LIST).and_then(|v| v.as_deref()).is_some_and(|l| l.to_lowercase().contains(&name.to_lowercase()))
            {
                let list = list.split(',').map(str::trim).filter(|a| !a.eq_ignore_ascii_case(name)).collect::<Vec<_>>().join(", ");
                text = with(&text, LIST, Some(&list));
            }
            if state.new_ini && r.default.is_none() && text.trim().eq_ignore_ascii_case("[archive]") {
                fs::remove_file(&ini)?;
            } else if text != before {
                write(&ini, &text)?;
            }
        }
    }
    if let Some((name, _)) = r.archive.filter(|_| state.archive) {
        let p = g.mods_dir().join(name);
        if p.is_file() {
            fs::remove_file(p)?;
        }
    }
    recs.loose = None;
    records::save(g.steam.appid, recs)
}

/// The lines of [Archive], header included, as a range of the text.
fn section(text: &str) -> Option<std::ops::Range<usize>> {
    let mut at = 0;
    let mut start = None;
    for l in text.split_inclusive('\n') {
        if l.trim_start().starts_with('[') {
            if let Some(s) = start {
                return Some(s..at);
            }
            if l.trim().eq_ignore_ascii_case("[Archive]") {
                start = Some(at);
            }
        }
        at += l.len();
    }
    start.map(|s| s..at)
}

fn is_key(line: &str, key: &str) -> bool {
    line.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
}

/// Value of a key of [Archive]. The first one counts, as in Windows.
fn get<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let line = text[section(text)?].lines().find(|l| is_key(l, key))?;
    Some(line.split_once('=')?.1.trim())
}

/// The text with a key of [Archive] set to `value`, or without it.
fn with(text: &str, key: &str, value: Option<&str>) -> String {
    let nl = if text.is_empty() || text.contains("\r\n") { "\r\n" } else { "\n" };
    let line = value.map(|v| format!("{key}={v}{nl}")).unwrap_or_default();
    let Some(s) = section(text) else {
        let gap = if text.is_empty() || text.ends_with('\n') { "" } else { nl };
        return if line.is_empty() { text.into() } else { format!("{text}{gap}[Archive]{nl}{line}") };
    };
    let mut new = String::new();
    let mut put = false;
    for l in text[s.clone()].split_inclusive('\n') {
        if !put && is_key(l, key) {
            // The key keeps its spelling.
            new += &value.map(|v| format!("{}={v}{nl}", l.split_once('=').map_or(key, |(k, _)| k))).unwrap_or_default();
            put = true;
        } else {
            new += l;
        }
    }
    if !put && value.is_some() {
        let header = new.find('\n').map(|i| i + 1);
        match header {
            Some(i) => new.insert_str(i, &line),
            None => new = format!("{new}{nl}{line}"),
        }
    }
    format!("{}{new}{}", &text[..s.start], &text[s.end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_keys_change_only_in_their_section() {
        let ini = "[General]\r\nbInvalidateOlderFiles=9\r\n[archive]\r\nsArchiveList = A.bsa, B.bsa\r\n\r\n[Z]\r\nx=\u{e9}\r\n";
        assert_eq!(get(ini, "SArchiveList"), Some("A.bsa, B.bsa"));
        assert_eq!(get(ini, "bInvalidateOlderFiles"), None, "another section's");
        let new = with(ini, "bInvalidateOlderFiles", Some("1"));
        assert_eq!(new, ini.replace("[archive]\r\n", "[archive]\r\nbInvalidateOlderFiles=1\r\n"));
        assert_eq!(with(&new, "BINVALIDATEOLDERFILES", None), ini);
        assert_eq!(with(ini, "SArchiveList", Some("C")), ini.replace(" = A.bsa, B.bsa", " =C"));
        assert_eq!(with("", "a", Some("")), "[Archive]\r\na=\r\n");
        assert_eq!(with("[X]\nb=1", "a", Some("2")), "[X]\nb=1\n[Archive]\na=2\n");
        assert_eq!(with("[Archive]", "a", Some("2")), "[Archive]\na=2\n");
    }

    #[test]
    fn the_empty_archive_adds_up() {
        let b = empty_archive(0x67);
        assert_eq!((b.len(), b[4]), (83, 0x67));
        let at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!((at(8), at(16), at(20), at(28)), (36, 1, 1, "dummy.dds".len() + 1));
    }
}
