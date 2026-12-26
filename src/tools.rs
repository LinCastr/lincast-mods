//! Programs of modding (xEdit, DynDOLOD, Pandora, BodySlide…) run in the game's own Windows: the
//! same prefix and the same Proton. What they create becomes a mod of the list.

use crate::games::{Game, Loader};
use crate::plugins::Kind;
use crate::records::{self, Record, is_inside, is_safe};
use crate::{deploy, generated, plugins, proton, steam};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Found among the mods, not added by the user.
    #[serde(skip)]
    pub found: bool,
}

impl Tool {
    /// `path` as in the game folder, or whole.
    pub fn place(&self, g: &Game) -> String {
        self.path.strip_prefix(g.dir()).unwrap_or(&self.path).display().to_string()
    }
}

/// Programs the app offers when a mod brings them: start of the file's name (lower case) and the
/// name to show.
const KNOWN: &[(&str, &str)] = &[
    ("sseedit", "SSEEdit"),
    ("fo4edit", "FO4Edit"),
    ("tes5edit", "TES5Edit"),
    ("tes4edit", "TES4Edit"),
    ("fo3edit", "FO3Edit"),
    ("fnvedit", "FNVEdit"),
    ("sf1edit", "SF1Edit"),
    ("xedit", "xEdit"),
    ("dyndolod", "DynDOLOD"),
    ("texgen", "TexGen"),
    ("xlodgen", "xLODGen"),
    ("pandora behaviour engine", "Pandora"),
    ("nemesis unlimited behavior engine", "Nemesis"),
    ("generatefnisforusers", "FNIS"),
    ("bodyslide", "BodySlide"),
    ("outfitstudio", "Outfit Studio"),
    ("wrye bash", "Wrye Bash"),
    ("synthesis", "Synthesis"),
    ("cathedral_assets_optimizer", "Cathedral Assets Optimizer"),
    ("creationkit", "Creation Kit"),
    ("loot", "LOOT"),
    ("octagon", "OCTAgon"),
    ("easynpc", "EasyNPC"),
    ("witcherscriptmerger", "Script Merger"),
];

/// Is there something to run Windows programs with, or anything already in the list?
pub fn applies(g: &Game) -> bool {
    g.steam.uses_proton() || !records::load(g.steam.appid).tools.is_empty()
}

/// Name of the program, when it is one that the app knows.
pub fn known(file: &str) -> Option<&'static str> {
    let l = file.to_lowercase();
    let stem = l.strip_suffix(".exe")?;
    KNOWN.iter().find(|(k, _)| stem.strip_prefix(k).is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphabetic() && c != 'x') || rest.is_empty())).map(|(_, n)| *n)
}

/// What these programs need to be told: which of the games it is.
fn args_for(g: &Game, file: &str) -> Vec<String> {
    let l = file.to_lowercase();
    if !["xedit", "dyndolod", "texgen", "xlodgen"].iter().any(|t| l.starts_with(t)) {
        return Vec::new();
    }
    let mode = match plugins::kind(g) {
        Some(Kind::Oblivion) => "-tes4",
        Some(Kind::Skyrim) => "-tes5",
        Some(Kind::SkyrimSe) => "-sse",
        Some(Kind::SkyrimVr) => "-tes5vr",
        Some(Kind::Enderal) => "-enderal",
        Some(Kind::EnderalSe) => "-enderalse",
        Some(Kind::Fallout4Vr) => "-fo4vr",
        Some(Kind::Fallout3) => "-fo3",
        Some(Kind::FalloutNv) => "-fnv",
        Some(Kind::Fallout4) => "-fo4",
        Some(Kind::Starfield) => "-sf1",
        Some(Kind::Morrowind | Kind::OblivionRemastered) | None => return Vec::new(),
    };
    vec![mode.into()]
}

/// The user's programs, then the ones that mods brought.
pub fn list(g: &Game) -> Vec<Tool> {
    let recs = records::load(g.steam.appid);
    let mut out = recs.tools.clone();
    let mut files: Vec<PathBuf> = Vec::new();
    for f in recs.mods.iter().filter(|m| m.off.is_none()).flat_map(|m| &m.files).filter(|f| is_safe(f)) {
        let p = g.dir().join(f);
        // In games with a mod loader the record has the folder of the mod.
        if p.is_dir() { crate::install::walk(&p, &mut files) } else { files.push(p) }
    }
    files.sort();
    for p in files {
        let Some(name) = p.file_name().and_then(|n| known(&n.to_string_lossy())) else { continue };
        if out.iter().any(|t| t.path == p) || !p.is_file() {
            continue;
        }
        let file = p.file_name().unwrap_or_default().to_string_lossy().to_string();
        // The 64-bit one is the only one of each program that matters; the other is for old PCs.
        let twin = out.iter_mut().find(|t: &&mut Tool| t.found && t.name == name && t.path.parent() == p.parent());
        let tool = Tool { name: name.into(), args: args_for(g, &file), path: p, found: true };
        match twin {
            Some(t) if file.contains("64") => *t = tool,
            Some(_) => {}
            None => out.push(tool),
        }
    }
    out
}

pub fn find(g: &Game, name: &str) -> Result<Tool> {
    list(g).into_iter().find(|t| t.name.eq_ignore_ascii_case(name)).with_context(|| tr!("program not found: {name}", "programa não encontrado: {name}"))
}

/// A program that the app can get from its author's page on GitHub.
pub struct Offer {
    pub name: &'static str,
    /// What it is for, in the window.
    pub what: String,
    repo: &'static str,
    /// Start and end of the file's name.
    file: (&'static str, &'static str),
    /// Start of the program's name (lower case).
    program: &'static str,
}

/// The programs to offer for this game: the ones it has a use for and that aren't in the list.
pub fn offers(g: &Game) -> Vec<Offer> {
    let mut all = Vec::new();
    let kind = plugins::kind(g);
    if !args_for(g, "xedit64.exe").is_empty() {
        let what = tr!("Looks inside plugins, finds conflicts and cleans them", "Olha dentro dos plugins, acha conflitos e os limpa");
        all.push(Offer { name: "xEdit", what, repo: "TES5Edit/TES5Edit", file: ("xEdit", ".7z"), program: "xedit" });
    }
    if matches!(kind, Some(Kind::Skyrim | Kind::SkyrimSe | Kind::SkyrimVr | Kind::Enderal | Kind::EnderalSe)) {
        let what = tr!("Makes the animations that mods add work, in the place of Nemesis and FNIS", "Faz funcionar as animações que os mods adicionam, no lugar do Nemesis e do FNIS");
        // The file without a system in its name brings everything it needs.
        all.push(Offer { name: "Pandora", what, repo: "Monitor221hz/Pandora-Behaviour-Engine-Plus", file: ("Pandora_Behaviour_Engine_v", ".zip"), program: "pandora behaviour engine" });
    }
    let have = list(g);
    let same = |o: &Offer, t: &Tool| t.name == o.name || o.name == "xEdit" && t.name.ends_with("Edit");
    all.retain(|o| !have.iter().any(|t| same(o, t)));
    all
}

fn home_of(name: &str) -> PathBuf {
    records::data_dir().join("tools").join(name)
}

/// Downloads a program, puts it in a folder of the app's own and adds it to the game's list.
pub fn get(g: &Game, o: &Offer, progress: &mut dyn FnMut(u64, u64)) -> Result<Tool> {
    let dir = home_of(o.name);
    // Another game may have it already.
    if program_in(&dir, o.program).is_none() {
        let (start, end) = o.file;
        let one_of_a_system = |n: &str| ["win-", "linux", "osx"].iter().any(|s| n.contains(s));
        let a = crate::loaders::github_asset(o.repo, None, |n| n.starts_with(start) && n.ends_with(end) && !one_of_a_system(n))?;
        if !crate::install::is_plain_name(&a.name) {
            bail!("GitHub: {:?}", a.name);
        }
        let parent = dir.parent().context("tools")?;
        fs::create_dir_all(parent)?;
        let work = crate::install::TempDir::within(parent)?;
        let file = work.0.join(&a.name);
        let want = crate::fetch::Expected { sha256: a.sha256, ..Default::default() };
        crate::fetch::file(&a.url, &file, &want, &|| true, progress).with_context(|| tr!("couldn't download {}", "falha ao baixar {}", a.name))?;
        let out = work.0.join("out");
        fs::create_dir(&out)?;
        crate::install::extract(&file, &out)?;
        program_in(&out, o.program).with_context(|| tr!("{} isn't in the file its author published", "o {} não está no arquivo que o autor publicou", o.name))?;
        fs::rename(&out, &dir)?;
    }
    let program = program_in(&dir, o.program).with_context(|| o.name.to_string())?;
    add(g, &program, None)
}

/// The program with this name in a folder; of several, the 64-bit one.
fn program_in(dir: &Path, start: &str) -> Option<PathBuf> {
    let mut files = Vec::new();
    crate::install::walk(dir, &mut files);
    let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    files.retain(|p| name(p).starts_with(start) && known(&name(p)).is_some());
    files.sort_by_key(|p| (!name(p).contains("64"), name(p).len()));
    files.into_iter().next()
}

/// Adds a program, or changes the options of one.
pub fn add(g: &Game, path: &Path, args: Option<Vec<String>>) -> Result<Tool> {
    let path = std::path::absolute(path)?;
    if !path.is_file() {
        bail!("{}", tr!("file not found: {}", "arquivo não encontrado: {}", path.display()));
    }
    let file = path.file_name().unwrap_or_default().to_string_lossy().to_string();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let old = recs.tools.iter().position(|t| t.path == path);
    let base = known(&file).map_or(stem, String::from);
    let taken = |n: &str| recs.tools.iter().any(|t| t.path != path && t.name == n);
    let name = std::iter::once(base.clone()).chain((2..).map(|i| format!("{base} {i}"))).find(|n| !taken(n)).unwrap_or(base);
    let tool = Tool { name, args: args.unwrap_or_else(|| args_for(g, &file)), path, found: false };
    match old {
        Some(i) => recs.tools[i] = tool.clone(),
        None => recs.tools.push(tool.clone()),
    }
    records::save(g.steam.appid, &recs)?;
    Ok(tool)
}

/// Takes it out of the list; the program stays where it is.
pub fn remove(g: &Game, path: &Path) -> Result<()> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    recs.tools.retain(|t| t.path != path);
    records::save(g.steam.appid, &recs)
}

/// Options as typed: separated by spaces, with quotes around the ones that have them.
pub fn split(text: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(word);
    }
    out
}

pub fn join(args: &[String]) -> String {
    args.iter().map(|a| if a.is_empty() || a.contains(char::is_whitespace) { format!("\"{a}\"") } else { a.clone() }).collect::<Vec<_>>().join(" ")
}

/// Folder of a Steam program (Proton, its runtime) by its AppID.
fn steam_program(appid: &str) -> Option<PathBuf> {
    steam::libraries().into_iter().map(|l| l.join("steamapps")).find_map(|s| {
        let text = fs::read_to_string(s.join(format!("appmanifest_{appid}.acf"))).ok()?;
        let dir = text.lines().find_map(|l| Some(l.trim().strip_prefix("\"installdir\"")?.trim().trim_matches('"').to_string()))?;
        Some(s.join("common").join(dir)).filter(|d| d.is_dir())
    })
}

/// The Proton that last opened the game: it wrote its own folder in the prefix.
fn proton_of(data: &Path) -> Option<PathBuf> {
    let info = fs::read_to_string(data.join("config_info")).ok()?;
    info.lines().skip(1).find_map(|l| ["/files/", "/dist/"].iter().find_map(|d| Some(PathBuf::from(&l[..l.find(d)?])))).filter(|p| p.join("proton").is_file())
}

/// The command that runs a Windows program in the game's prefix.
pub fn windows(g: &Game, exe: &Path) -> Result<Command> {
    let no_prefix = || tr!("open {} once so its Windows folder is created, then try again", "abra {} uma vez para a pasta do Windows dele ser criada e tente de novo", g.steam.name);
    let prefix = proton::prefix(&g.steam).with_context(no_prefix)?;
    if let Some(l) = &g.steam.other
        && let Some(cmd) = &l.exe
    {
        let mut c = Command::new(&cmd[0]);
        c.args(&cmd[1..]).arg(exe).env("WINEPREFIX", &prefix);
        return Ok(c);
    }
    let data = prefix.parent().filter(|_| prefix.ends_with("pfx"));
    let Some((data, proton)) = data.and_then(|d| Some((d, proton_of(d)?))) else {
        // Not from Steam: plain Wine.
        if g.steam.other.is_none() {
            bail!("{}", tr!("the Proton of {} wasn't found: open the game once and try again", "o Proton de {} não foi encontrado: abra o jogo uma vez e tente de novo", g.steam.name));
        }
        if !proton::have("wine") {
            bail!("{}", tr!("install Wine to run programs in games from {}", "instale o Wine para rodar programas em jogos do {}", g.steam.other.as_ref().map_or("", |l| l.name)));
        }
        let mut c = Command::new("wine");
        c.arg(exe).env("WINEPREFIX", &prefix);
        return Ok(c);
    };
    let manifest = fs::read_to_string(proton.join("toolmanifest.vdf")).unwrap_or_default();
    let needs = manifest.lines().find_map(|l| Some(l.trim().strip_prefix("\"require_tool_appid\"")?.trim().trim_matches('"').to_string()));
    // Proton is made to run inside Steam's runtime; without it, it mostly works too.
    let runtime = needs.and_then(|id| steam_program(&id)).map(|d| d.join("_v2-entry-point")).filter(|p| p.is_file());
    let mut c = match &runtime {
        Some(r) => {
            let mut c = Command::new(r);
            c.args(["--verb=run", "--"]).arg(proton.join("proton"));
            c
        }
        None => Command::new(proton.join("proton")),
    };
    let libraries = steam::libraries();
    let list = |p: Vec<&Path>| p.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(":");
    let id = if g.steam.other.is_some() { "0".to_string() } else { g.steam.appid.to_string() };
    // "run" goes through Steam's client; this one only needs the prefix, which is there.
    c.arg("runinprefix").arg(exe);
    c.env("STEAM_COMPAT_DATA_PATH", data)
        .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam::steam_roots().first().cloned().unwrap_or_default())
        .env("STEAM_COMPAT_INSTALL_PATH", g.dir())
        .env("STEAM_COMPAT_LIBRARY_PATHS", list(libraries.iter().map(PathBuf::as_path).collect()))
        // The runtime only sees the home folder and what is named here.
        .env("STEAM_COMPAT_MOUNTS", list([Some(proton.as_path()), exe.parent(), Some(g.dir())].into_iter().flatten().collect()))
        .env("STEAM_COMPAT_APP_ID", &id)
        .env("SteamAppId", &id)
        .env("SteamGameId", &id);
    Ok(c)
}

/// Runs a program and waits for it. Returns the files it made that are now a mod.
pub fn run(g: &Game, t: &Tool) -> Result<Vec<String>> {
    // Wine stays for some seconds after its last program closes.
    let asked = Instant::now();
    while proton::running(&g.steam) && asked.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(500));
    }
    if proton::running(&g.steam) {
        bail!("{}", tr!("close {} and the programs you opened in it first", "feche {} e os programas que abriu nele antes", g.steam.name));
    }
    if !t.path.is_file() {
        bail!("{}", tr!("file not found: {}", "arquivo não encontrado: {}", t.path.display()));
    }
    let is_windows = t.path.extension().is_some_and(|e| ["exe", "bat", "cmd", "msi"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let mut c = if is_windows {
        // These programs look for the game in the registry, where its installer would have put it.
        if let Some((key, value)) = plugins::kind(g).and_then(Kind::registry) {
            proton::set_value(&g.steam, "system.reg", &format!(r"Software\\Wow6432Node\\{key}"), value, &windows_path(g.dir()))?;
        }
        windows(g, &t.path)?
    } else {
        Command::new(&t.path)
    };
    let (before, plugins_before) = (generated::files(g), plugins::present(g));
    let folder = t.path.parent().unwrap_or(Path::new("/"));
    // What Wine says would fill the log.
    c.args(&t.args).current_dir(folder).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let status = c.status().with_context(|| t.path.display().to_string())?;
    let made = keep(g, t, &before)?;
    if !made.is_empty() {
        plugins::turn_on_new(g, &plugins_before)?;
        crate::bethesda::tidy(g);
    }
    if made.is_empty() && !status.success() {
        bail!("{}", tr!("{} closed with an error ({status})", "{} fechou com erro ({status})", t.name));
    }
    Ok(made)
}

/// `/home/x/Game` as Windows programs see it, the way the registry writes it.
pub fn windows_path(p: &Path) -> String {
    format!("Z:{}\\", p.display().to_string().replace('/', "\\"))
}

/// The files that weren't there `before`: the ones in the mods' folder become a mod, so they can
/// be turned off or removed. The rest (logs and settings of the program) goes with "Restore".
fn keep(g: &Game, t: &Tool, before: &BTreeSet<String>) -> Result<Vec<String>> {
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    let new: Vec<String> = generated::files(g).difference(before).filter(|f| !is_inside(f, deploy::KEPT) && !is_inside(f, deploy::DISABLED) && recs.owner(f).is_none()).cloned().collect();
    if new.is_empty() {
        return Ok(new);
    }
    let mods = g.mods_rel().to_string();
    // A program that is right in the mods' folder has no folder of its own.
    let own = t.path.parent().and_then(|p| p.strip_prefix(g.dir()).ok()).map(|p| p.to_string_lossy().to_string()).filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case(&mods));
    let is_result = |f: &String| g.loader == Loader::Files && !own.as_ref().is_some_and(|o| is_inside(f, o)) && (mods.is_empty() || is_inside(f, &mods)) && !f.to_lowercase().ends_with(".log");
    let (made, rest): (Vec<String>, Vec<String>) = new.into_iter().partition(is_result);
    recs.generated.extend(rest);
    if !made.is_empty() {
        let name = tr!("Output of {}", "Saída do {}", t.name);
        recs.put(Record { name, files: made.clone(), installed_at: records::now(), ..Default::default() });
    }
    records::save(g.steam.appid, &recs)?;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_programs() {
        assert_eq!(["SSEEdit64.exe", "DynDOLODx64.exe", "Pandora Behaviour Engine+.exe", "BodySlide x64.exe", "loot.exe"].map(known), [Some("SSEEdit"), Some("DynDOLOD"), Some("Pandora"), Some("BodySlide"), Some("LOOT")]);
        assert_eq!(["lootmaster.exe", "SSEEdit.txt", "setup.exe"].map(known), [None; 3]);
    }

    #[test]
    fn options_with_quotes() {
        let a = split(r#" -sse  -D:"Z:\My Games\Data" "" x"#);
        assert_eq!(a, ["-sse", r"-D:Z:\My Games\Data", "", "x"]);
        assert_eq!(split(&join(&a)), a);
        assert!(split("  ").is_empty());
    }
}
