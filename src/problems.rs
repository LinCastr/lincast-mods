//! What the mod loader wrote about the last run: which mods didn't load and why, and which
//! ones had errors. Reads the logs of SMAPI, BepInEx and MelonLoader.

use crate::games::{Game, Loader};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// What it needs, with the page to get it when the loader says one.
    Missing(Vec<(String, Option<String>)>),
    /// What it needs is there, but didn't load.
    Blocked,
    Incompatible(String),
    /// The loader's own words.
    Failed(String),
    /// Its scripts don't match the ones of the installed game. The names where they differ.
    Scripts(String),
    /// Script that another mod changes too, and that mod.
    SameScript(String, String),
    /// The game itself keeps it off.
    OffInGame,
    /// It loaded, and wrote this many errors. The first one.
    Errors(usize, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub name: String,
    pub why: Why,
}

impl Problem {
    pub fn text(&self) -> String {
        match &self.why {
            Why::Missing(l) => {
                let names = l.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ");
                tr!("Didn't load. It needs: {names}", "Não carregou. Precisa de: {names}")
            }
            Why::Blocked => tr!("Didn't load, because a mod it needs didn't load either", "Não carregou, porque um mod de que ele precisa também não carregou"),
            Why::Incompatible(with) => tr!("Didn't load. It doesn't work together with: {with}", "Não carregou. Não funciona junto com: {with}"),
            Why::Failed(why) => tr!("Didn't load: {why}", "Não carregou: {why}"),
            Why::Scripts(what) => tr!("Won't work with the version of the game you have: their scripts don't match in {what}. Look for a newer version, or for a mod that it needs.", "Não funciona na versão do jogo que você tem: os scripts não batem em {what}. Procure uma versão mais nova, ou um mod de que ele precisa."),
            Why::SameScript(file, with) => tr!("Changes the same script as {with} ({file}), and the two aren't joined: the game uses the one higher in the Order tab.", "Muda o mesmo script que {with} ({file}), e os dois não estão juntados: o jogo usa o que está mais acima na aba Ordem."),
            Why::OffInGame => tr!("It is off in the game's own list of mods. The game does that when the scripts don't fit. Turning it off and on here turns it on there too.", "Está desligado na lista de mods do próprio jogo. O jogo faz isso quando os scripts não servem. Desligar e ligar aqui liga ele lá também."),
            Why::Errors(1, first) => tr!("1 error: {first}", "1 erro: {first}"),
            Why::Errors(n, first) => tr!("{n} errors. The first: {first}", "{n} erros. O primeiro: {first}"),
        }
    }

    pub fn loaded(&self) -> bool {
        matches!(self.why, Why::Errors(..))
    }

    pub fn page(&self) -> Option<&str> {
        match &self.why {
            Why::Missing(l) => l.iter().find_map(|(_, p)| p.as_deref()),
            Why::Failed(t) => t.split_whitespace().find(|w| w.starts_with("https://")).map(|w| w.trim_end_matches(['.', ','])),
            _ => None,
        }
    }
}

/// The log of the last run.
pub fn log_file(g: &Game) -> Option<PathBuf> {
    let inside = |p: PathBuf| crate::deploy::exists(&p).then_some(p);
    match g.loader {
        Loader::BepInEx => inside(g.dir().join("BepInEx/LogOutput.log")),
        Loader::MelonLoader => inside(g.dir().join("MelonLoader/Latest.log")),
        Loader::Smapi => {
            let rel = "StardewValley/ErrorLogs/SMAPI-latest.txt";
            let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
            let native = config.unwrap_or_else(|| crate::steam::home().join(".config")).join(rel);
            let windows = crate::plugins::user_dir(g).map(|u| u.join("AppData/Roaming").join(rel));
            // The version of the game that is installed says which of the two is of now.
            if g.dir().join("Stardew Valley.exe").is_file() { windows.and_then(inside) } else { inside(native) }
        }
        Loader::Files => None,
    }
}

/// The problems of the last run and when it was. `None` without a log.
pub fn last_run(g: &Game) -> Option<(SystemTime, Vec<Problem>)> {
    let file = log_file(g)?;
    let when = std::fs::metadata(&file).ok()?.modified().ok()?;
    // Mods load at the start; the rest of a huge log is the same error over and over.
    let mut bytes = Vec::new();
    std::fs::File::open(&file).ok()?.take(16 * 1024 * 1024).read_to_end(&mut bytes).ok()?;
    // Paths are easier to read from the mods folder on.
    let log = String::from_utf8_lossy(&bytes).replace(&format!("{}/", g.mods_dir().display()), "");
    Some((when, read(g.loader, &log)))
}

pub fn read(loader: Loader, log: &str) -> Vec<Problem> {
    let mut out = Found::default();
    match loader {
        Loader::Smapi => smapi(log, &mut out),
        Loader::BepInEx => bepinex(log, &mut out),
        Loader::MelonLoader => melon(log, &mut out),
        Loader::Files => {}
    }
    // The ones that didn't load first, and those that others wait for before them.
    out.0.sort_by_key(|p| (p.loaded(), p.why == Why::Blocked));
    out.0
}

#[derive(Default)]
struct Found(Vec<Problem>);

impl Found {
    fn failed(&mut self, name: &str, why: Why) {
        let name = name.trim();
        if !name.is_empty() && !self.0.iter().any(|p| p.name == name && !p.loaded()) {
            self.0.push(Problem { name: name.into(), why });
        }
    }

    fn error(&mut self, name: &str, first: &str) {
        let name = name.trim();
        match self.0.iter_mut().find(|p| p.name == name && p.loaded()) {
            Some(Problem { why: Why::Errors(n, _), .. }) => *n += 1,
            _ => self.0.push(Problem { name: name.into(), why: Why::Errors(1, short(first)) }),
        }
    }
}

/// One line that fits in the window.
fn short(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let cut: String = line.chars().take(300).collect();
    if cut.len() < line.len() { cut + "…" } else { cut }
}

/// "Some Mod 1.2.0" → "Some Mod".
fn without_version(name: &str) -> &str {
    match name.trim().rsplit_once(' ') {
        Some((n, v)) if v.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit()) && v.contains('.') => n,
        _ => name.trim(),
    }
}

/// The file's name in a path of Windows or Linux.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// "[20:48:43 ERROR Some Mod] text".
fn smapi_line(l: &str) -> Option<(&str, &str, &str)> {
    let (head, text) = l.strip_prefix('[')?.split_once("] ")?;
    let (time, rest) = head.split_once(' ')?;
    let (level, source) = rest.split_once(' ')?;
    (time.len() == 8 && time.as_bytes()[2] == b':').then_some((level, source.trim(), text))
}

fn smapi(log: &str, out: &mut Found) {
    let mut skipped = false;
    let mut lines = log.lines().peekable();
    while let Some(l) = lines.next() {
        let Some((level, source, text)) = smapi_line(l) else { continue };
        if source == "SMAPI" {
            let t = text.trim();
            // A section's title has less space before it than what is in it.
            if t == "Skipped mods" {
                skipped = true;
            } else if skipped && level != "ERROR" {
                skipped = false;
            } else if skipped && let Some((name, why)) = t.strip_prefix("- ").and_then(|t| t.split_once(" because ")) {
                // A folder inside of a mod that SMAPI took for another mod.
                let of_a_mod = name.contains('/') && (why.starts_with("it's an empty folder") || why.starts_with("it contains files, but none"));
                if !of_a_mod {
                    out.failed(without_version(name), smapi_reason(why));
                }
            }
        } else if level == "ERROR" && source != "game" {
            // What went wrong comes on the next line, without a time before it.
            let detail = lines.peek().filter(|n| text.trim_end().ends_with(':') && smapi_line(n).is_none());
            out.error(source, detail.map_or(text, |d| d));
        }
    }
}

fn smapi_reason(why: &str) -> Why {
    if let Some(list) = why.strip_prefix("it requires mods which aren't installed (") {
        let list = list.trim_end_matches('.').trim_end_matches(')');
        let one = |m: &str| match m.split_once(": http") {
            Some((n, page)) => (n.trim().to_string(), Some(format!("http{page}"))),
            None => (m.trim().to_string(), None),
        };
        return Why::Missing(list.split(", ").map(one).collect());
    }
    if let Some(list) = why.strip_prefix("it needs newer versions of some mods: ") {
        return Why::Missing(list.trim_end_matches('.').split(", ").map(|m| (m.to_string(), None)).collect());
    }
    if why.starts_with("it needs the '") && why.contains("couldn't be loaded") {
        return Why::Blocked;
    }
    if why.starts_with("it's an empty folder") {
        return Why::Failed(tr!("its folder is empty", "a pasta dele está vazia"));
    }
    if why.starts_with("it contains files, but none") {
        return Why::Failed(tr!("it has no manifest.json, so it isn't a SMAPI mod or was unpacked in the wrong place", "não tem manifest.json: não é um mod do SMAPI ou foi extraído no lugar errado"));
    }
    Why::Failed(short(why))
}

/// "[Error  :  Some Mod] text".
fn bepinex_line(l: &str) -> Option<(&str, &str, &str)> {
    let (level, rest) = l.strip_prefix('[')?.split_once(':')?;
    let (source, text) = rest.split_once(']')?;
    let level = level.trim();
    ["Fatal", "Error", "Warning", "Message", "Info", "Debug"].contains(&level).then_some((level, source.trim(), text.trim()))
}

fn bepinex(log: &str, out: &mut Found) {
    // Not mods: the loader, its libraries, and the game itself.
    const NOT_MODS: [&str; 9] = ["BepInEx", "Preloader", "Unity Log", "Unity", "HarmonyX", "Harmony", "Il2CppInterop", "InteropManager", "Console"];
    for l in log.lines() {
        let Some((level, source, text)) = bepinex_line(l) else { continue };
        if !matches!(level, "Fatal" | "Error" | "Warning") {
            continue;
        }
        if source != "BepInEx" {
            if level != "Warning" && !NOT_MODS.contains(&source) {
                out.error(source, text);
            }
            continue;
        }
        if let Some((name, why)) = text.strip_prefix("Could not load [").and_then(|t| t.split_once("] because ")) {
            let why = if let Some(list) = why.strip_prefix("it has missing dependencies: ") {
                let list = list.split(". Install the listed").next().unwrap_or(list);
                Why::Missing(list.split(", ").map(|d| (d.trim().to_string(), None)).collect())
            } else if let Some(with) = why.strip_prefix("it is incompatible with: ") {
                Why::Incompatible(short(with))
            } else {
                Why::Failed(short(why))
            };
            out.failed(without_version(name), why);
        } else if let Some((name, _)) = text.strip_prefix("Skipping [").and_then(|t| t.split_once("] because it has a dependency that was not loaded")) {
            out.failed(without_version(name), Why::Blocked);
        } else if let Some((name, why)) = text.strip_prefix("Error loading [").and_then(|t| t.split_once(']')) {
            out.failed(without_version(name), Why::Failed(short(why.trim_start_matches([' ', ':']))));
        }
    }
}

/// "[12:00:00.000] [Some Mod] [ERROR] text", with the two in any order, or without the mod.
fn melon_line(l: &str) -> Option<(bool, &str, &str)> {
    let (time, mut rest) = l.strip_prefix('[')?.split_once("] ")?;
    if time.len() < 8 || time.as_bytes()[2] != b':' {
        return None;
    }
    let (mut error, mut source) = (false, "");
    for _ in 0..2 {
        let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once("] ")) else { break };
        match tag {
            "ERROR" => error = true,
            "WARNING" => {}
            _ if source.is_empty() => source = tag,
            _ => break,
        }
        rest = after;
    }
    Some((error, source, rest))
}

fn melon(log: &str, out: &mut Found) {
    /// The list the lines are in, and the mod it is about.
    enum List<'a> {
        Missing(&'a str, Vec<(String, Option<String>)>),
        Incompatible(&'a str, Vec<String>),
    }
    let mut list: Option<List> = None;
    let done = |l: Option<List>, out: &mut Found| match l {
        Some(List::Missing(n, v)) if !v.is_empty() => out.failed(n, Why::Missing(v)),
        Some(List::Incompatible(n, v)) if !v.is_empty() => out.failed(n, Why::Incompatible(v.join(", "))),
        _ => {}
    };
    let quoted = |t: &str| t.split_once('\'').and_then(|(_, r)| r.rsplit_once('\'')).map(|(n, _)| n.to_string());
    let mut lines = log.lines().peekable();
    while let Some(l) = lines.next() {
        let line = melon_line(l);
        let text = line.map_or(l, |(_, _, t)| t).trim_end();
        let t = text.trim_start();
        if let Some((name, _)) = t.strip_prefix("- '").and_then(|r| r.split_once("' is missing the following dependencies:")) {
            done(list.replace(List::Missing(name, Vec::new())), out);
            continue;
        }
        if let Some((name, _)) = t.strip_prefix("- '").and_then(|r| r.split_once("' is incompatible with the following Melons:")) {
            done(list.replace(List::Incompatible(name, Vec::new())), out);
            continue;
        }
        if t.starts_with("- '") && list.is_some() {
            match (list.as_mut(), quoted(t)) {
                (Some(List::Missing(_, v)), Some(n)) => v.push((n, None)),
                (Some(List::Incompatible(_, v)), Some(n)) => v.push(n),
                _ => {}
            }
            continue;
        }
        done(list.take(), out);
        let Some((error, source, _)) = line else { continue };
        // "Failed to load Melon Assembly from '…/X.dll':" and "Failed to register Mod '…/X.dll': why".
        let failed = t.strip_prefix("Failed to ").filter(|r| r.starts_with("load Melon") || r.starts_with("register "));
        if let Some((_, r)) = failed.and_then(|r| r.split_once('\''))
            && let Some((path, why)) = r.split_once("':")
        {
            let next = lines.peek().filter(|n| why.trim().is_empty() && melon_line(n).is_none());
            out.failed(file_name(path).trim_end_matches(".dll"), Why::Failed(short(next.map_or(why, |n| n))));
        } else if error && !source.is_empty() && !["MelonLoader", "Il2CppInterop", "Il2CppAssemblyGenerator", "Bootstrap"].contains(&source) {
            out.error(source, t);
        }
    }
    done(list.take(), out);
}

/// The mod of the list a problem is about, when the names say so.
pub fn of_mod<'a>(p: &Problem, mods: &'a [crate::mods::Mod]) -> Option<&'a crate::mods::Mod> {
    let key = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let k = key(&p.name);
    let stem = |id: &str| key(Path::new(id).file_name().and_then(|n| n.to_str()).unwrap_or(id).trim_end_matches(".dll"));
    let mut same = mods.iter().filter(|m| !k.is_empty() && (key(&m.name) == k || stem(&m.id) == k || m.id.rsplit_once('-').is_some_and(|(_, n)| key(n) == k)));
    let first = same.next()?;
    same.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing(l: &[(&str, Option<&str>)]) -> Why {
        Why::Missing(l.iter().map(|(n, p)| (n.to_string(), p.map(String::from))).collect())
    }

    #[test]
    fn reads_the_log_of_smapi() {
        let log = "\
[20:48:43 INFO  SMAPI] Loaded 2 mods:
[20:48:43 ERROR SMAPI]    Skipped mods
[20:48:43 ERROR SMAPI]    --------------------------------------------------
[20:48:43 ERROR SMAPI]       These mods could not be added to your game.

[20:48:43 ERROR SMAPI]       - Bigger Farm 1.2.0 because it requires mods which aren't installed (Content Patcher: https://www.nexusmods.com/stardewvalley/mods/1915, x.lib).
[20:48:43 ERROR SMAPI]       - Farm Extras 2.0.0-beta because it needs the 'Bigger Farm' mod, which couldn't be loaded.
[20:48:43 ERROR SMAPI]       - Some Pack/[CP] Pack/assets because it's an empty folder.
[20:48:43 ERROR SMAPI]       - Outfits because it's an empty folder.
[20:48:43 ERROR SMAPI]       - Old because it's no longer compatible. Please check for a new version at https://smapi.io/mods

[20:48:43 WARN  SMAPI]    Changed save serializer
[20:48:43 WARN  SMAPI]       - SpaceCore because of nothing
[20:48:44 ERROR Bundles] Mod crashed on entry and might not work correctly. Technical details:
Newtonsoft.Json.JsonReaderException: Can't parse JSON file
   at X.Y()
[20:48:45 ERROR Bundles] Again
[20:48:45 ERROR game] not a mod's
";
        let p = read(Loader::Smapi, log);
        let names: Vec<_> = p.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Bigger Farm", "Outfits", "Old", "Farm Extras", "Bundles"]);
        assert_eq!(p[0].why, missing(&[("Content Patcher", Some("https://www.nexusmods.com/stardewvalley/mods/1915")), ("x.lib", None)]));
        assert_eq!(p[0].page(), Some("https://www.nexusmods.com/stardewvalley/mods/1915"));
        assert_eq!(p[2].page(), Some("https://smapi.io/mods"));
        assert_eq!(p[3].why, Why::Blocked);
        assert_eq!(p[4].why, Why::Errors(2, "Newtonsoft.Json.JsonReaderException: Can't parse JSON file".into()));
    }

    #[test]
    fn reads_the_log_of_bepinex() {
        let log = "\
[Message:   BepInEx] BepInEx 5.4.23.2 - Game
[Info   :   BepInEx] Loading [Fine 1.0.0]
[Error  :   BepInEx] Could not load [Big Items 1.4.0] because it has missing dependencies: com.lib.items (v2.0.0 or newer), com.other
[Error  :   BepInEx] Could not load [New 1.0.0] because it has missing dependencies: com.six (>=1.0). Install the listed plugin(s) and restart the game.
[Warning:   BepInEx] Skipping [Big Items Addon 0.1.0] because it has a dependency that was not loaded. See previous errors for details.
[Warning:   BepInEx] Skipping [Fine 0.9.0] because a newer version exists (1.0.0)
[Error  :   BepInEx] Could not load [A 1.0.0] because it is incompatible with: com.b
[Error  :   BepInEx] Error loading [Broken 1.0.0] : Method not found: Void Player.Jump()
[Error  : Unity Log] NullReferenceException: Object reference not set
[Error  :  Loud Mod] first
[Error  :  Loud Mod] second
[Warning:  Loud Mod] only a warning
";
        let p = read(Loader::BepInEx, log);
        let got: Vec<_> = p.iter().map(|p| (p.name.as_str(), p.why.clone())).collect();
        assert_eq!(
            got,
            [
                ("Big Items", missing(&[("com.lib.items (v2.0.0 or newer)", None), ("com.other", None)])),
                ("New", missing(&[("com.six (>=1.0)", None)])),
                ("A", Why::Incompatible("com.b".into())),
                ("Broken", Why::Failed("Method not found: Void Player.Jump()".into())),
                ("Big Items Addon", Why::Blocked),
                ("Loud Mod", Why::Errors(2, "first".into())),
            ]
        );
    }

    #[test]
    fn reads_the_log_of_melonloader() {
        let log = "\
[20:00:00.100] MelonLoader v0.6.6 Open-Beta
[20:00:01.000] [WARNING] Some Melons are missing dependencies, which you may have to install.
If these are optional dependencies, mark them as optional using the MelonOptionalDependencies attribute.
This warning will turn into an error and Melons with missing dependencies will not be loaded in future versions of MelonLoader.
- 'Slime Tools' is missing the following dependencies:
    - 'SR2E' v3.0.0
    - 'Other' v1.0
- 'Second' is missing the following dependencies:
    - 'SR2E' v3.0.0

[20:00:01.200] [ERROR] Failed to load Melon Assembly from 'Z:\\games\\Mods\\Old Mod.dll':
System.BadImageFormatException: Bad image
[20:00:01.300] [ERROR] Failed to register Mod 'Z:\\games\\Mods\\Late.dll': Melon failed to initialize!
[20:00:02.000] [Slime Rain] [ERROR] System.NullReferenceException: nothing
[20:00:02.100] [ERROR] [Slime Rain] again
[20:00:02.200] [Slime Rain] fine
";
        let p = read(Loader::MelonLoader, log);
        let got: Vec<_> = p.iter().map(|p| (p.name.as_str(), p.why.clone())).collect();
        assert_eq!(
            got,
            [
                ("Slime Tools", missing(&[("SR2E", None), ("Other", None)])),
                ("Second", missing(&[("SR2E", None)])),
                ("Old Mod", Why::Failed("System.BadImageFormatException: Bad image".into())),
                ("Late", Why::Failed("Melon failed to initialize!".into())),
                ("Slime Rain", Why::Errors(2, "System.NullReferenceException: nothing".into())),
            ]
        );
    }

    #[test]
    fn finds_the_mod_a_problem_is_about() {
        let mods: Vec<_> = ["Author-BigItems", "Loud Mod", "Loud_Mod"].map(crate::mods::Mod::bare).into();
        let of = |n: &str| of_mod(&Problem { name: n.into(), why: Why::Blocked }, &mods).map(|m| m.id.as_str());
        assert_eq!(of("Big Items"), Some("Author-BigItems"));
        assert_eq!((of("Loud Mod"), of("?")), (None, None));
    }
}
