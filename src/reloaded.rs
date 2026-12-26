//! Reloaded-II, the mod loader of the newer Persona games and others. The app puts the loader, the mods and what
//! they need in `Reloaded-II/` in the game folder, each one with its record, and writes the two lists its own
//! program would write: which mods load, in what order, and where everything is. In the prefix it needs .NET.
//!
//! An ASI loader with the name of a DLL that the game loads (`winmm.dll`) starts it with the game.

use crate::deploy::{Deploy, exists};
use crate::games::{Game, Loader};
use crate::install::{self, TempDir, walk};
use crate::loaders::{Asset, github_assets};
use crate::records::{self, Record, Records, is_safe};
use crate::{fetch, gamebanana, mods, plugins, proton};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const NAME: &str = "Reloaded-II";
/// Its folder in the game's.
pub const DIR: &str = "Reloaded-II";
const LOADER: &str = "Loader/X64/Reloaded.Mod.Loader.dll";
const RUNTIME: &str = "Loader/X64/Reloaded.Mod.Loader.runtimeconfig.json";
/// Where it looks for its settings, from the folder of the Windows user.
const SETTINGS: &str = "AppData/Roaming/Reloaded-Mod-Loader-II";
/// Says that the settings are the app's, and which DLL it set in the prefix.
const MARK: &str = "lin-mods.json";
const BACKUP: &str = "ReloadedII.json.lin-mods-backup";
/// The DLLs whose place the ASI loader can take. Not the ones of Direct3D, which Proton has its own of.
const PROXIES: [&str; 9] = ["winmm.dll", "version.dll", "dinput8.dll", "dsound.dll", "wininet.dll", "winhttp.dll", "xinput1_3.dll", "xinput1_4.dll", "xinput9_1_0.dll"];
const ASI: &str = "[GlobalSets]\nLoadPlugins=1\nLoadFromScriptsOnly=1\nLoadRecursively=1\nDontLoadFromDllMain=1\nLoadFromAPI=GetStartupInfoW\nDisableCrashDumps=0\n\n[FileLoader]\nOverloadFromFolder=update\n";

/// Servers of the tests' own.
fn server(var: &str, real: &str) -> String {
    std::env::var(var).ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| real.into())
}

// ---- What a mod says about itself ------------------------------------------------

/// `ModConfig.json`.
#[derive(Debug, Clone, Default)]
pub struct Config {
    id: String,
    name: String,
    version: String,
    needs: Vec<String>,
    /// The GitHub repository with its new versions.
    home: Option<String>,
    /// Programs it is for, in lower case.
    apps: Vec<String>,
    universal: bool,
    /// Where to get what it needs: id in lower case → places.
    from: Vec<(String, From)>,
}

#[derive(Debug, Clone, PartialEq)]
enum From {
    GitHub(String),
    GameBanana(u64),
}

fn low(s: &str) -> String {
    s.to_lowercase()
}

/// It becomes the name of a folder, in Windows too.
fn is_id(s: &str) -> bool {
    install::is_plain_name(s) && !s.contains(['\\', ':', '*', '?', '"', '<', '>', '|']) && !s.chars().any(char::is_control)
}

pub fn config(text: &str) -> Option<Config> {
    let v = mods::lenient_json(text)?;
    // Both, so that nothing else with a file of this name is taken for one.
    v.get("SupportedAppId")?;
    let list = |k: &str| v[k].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| is_id(s)).collect::<Vec<_>>();
    let id = v["ModId"].as_str().map(str::trim).filter(|s| is_id(s))?.to_string();
    let places = |kind: &str| v["PluginData"][kind]["IdToConfigMap"].as_object().into_iter().flatten().map(|(id, c)| (low(id), c["Config"].clone())).collect::<Vec<_>>();
    let plain = |s: &Value| s.as_str().filter(|s| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))).map(String::from);
    let repo = |c: &Value| Some(format!("{}/{}", plain(&c["UserName"])?, plain(&c["RepositoryName"])?));
    let mut from: Vec<(String, From)> = Vec::new();
    from.extend(places("GitHubDependencies").into_iter().filter_map(|(id, c)| Some((id, From::GitHub(repo(&c)?)))));
    from.extend(places("GameBananaDependencies").into_iter().filter(|(_, c)| c["ItemType"] == "Mod").filter_map(|(id, c)| Some((id, From::GameBanana(c["ItemId"].as_u64()?)))));
    Some(Config {
        name: v["ModName"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&id).to_string(),
        id,
        version: v["ModVersion"].as_str().unwrap_or_default().trim().to_string(),
        needs: list("ModDependencies"),
        home: repo(&v["PluginData"]["GitHubRelease"]),
        apps: list("SupportedAppId").iter().map(|s| low(s)).collect(),
        universal: v["IsUniversalMod"].as_bool().unwrap_or(false),
        from,
    })
}

/// The mods in a folder, each with the folder it is in.
pub fn inside(root: &Path) -> Vec<(PathBuf, Config)> {
    let mut files = Vec::new();
    walk(root, &mut files);
    files.sort_by_key(|f| f.components().count());
    let mut out: Vec<(PathBuf, Config)> = Vec::new();
    for f in files.iter().filter(|f| f.file_name().is_some_and(|n| n == "ModConfig.json")) {
        let dir = f.parent().unwrap_or(root);
        if out.iter().any(|(d, _)| dir.starts_with(d)) {
            continue;
        }
        if let Some(c) = fs::read(f).ok().and_then(|b| config(&String::from_utf8_lossy(&b))) {
            out.push((dir.to_path_buf(), c));
        }
    }
    out
}

/// The library that other mods change the game's code with. For its jumps it takes any address below 4 GB, but from
/// 2 GB up a jump is a byte longer than the room it was given, and breaks the instruction after it. In Wine it does get
/// those addresses, and the game crashes. This is Reloaded-Project/Reloaded.Hooks#32, not released yet: the two calls
/// that ask for an address, in .NET code and in the machine code beside it. Another version is left as it is.
fn mend_hooks(dll: &[u8]) -> Option<Vec<u8>> {
    // (1, uint.MaxValue, alignment 4), as `ldc.i4.1; conv.i; ldc.i4.m1; conv.u`, becomes (1, uint.MaxValue >> 1).
    const IL: (&[u8], &[u8]) = (&[0x17, 0xd3, 0x15, 0xe0, 0x1a, 0x28], &[0x17, 0x15, 0x17, 0x64, 0x1a, 0x28]);
    // mov ecx, 8; mov edx, 1; mov r8d, 0xffffffff; mov r9d, 4
    const X64: (&[u8], &[u8]) = (
        &[0xb9, 8, 0, 0, 0, 0xba, 1, 0, 0, 0, 0x41, 0xb8, 0xff, 0xff, 0xff, 0xff, 0x41, 0xb9, 4, 0, 0, 0],
        &[0xb9, 8, 0, 0, 0, 0xba, 1, 0, 0, 0, 0x41, 0xb8, 0xff, 0xff, 0xff, 0x7f, 0x41, 0xb9, 4, 0, 0, 0],
    );
    let mut out = dll.to_vec();
    for (old, new) in [IL, X64] {
        let at: Vec<usize> = dll.windows(old.len()).enumerate().filter(|(_, w)| *w == old).map(|(i, _)| i).collect();
        if at.len() != 2 {
            return None;
        }
        at.iter().for_each(|&i| out[i..i + new.len()].copy_from_slice(new));
    }
    Some(out)
}

/// Where each file of a mod goes in the game folder. The mods are still in a temporary folder.
pub fn files_of(found: &[(PathBuf, Config)]) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    for (dir, c) in found {
        let mut files = Vec::new();
        walk(dir, &mut files);
        if c.id.eq_ignore_ascii_case("reloaded.sharedlib.hooks") {
            let dll = dir.join("x64/Reloaded.Hooks.dll");
            match fs::read(&dll).ok().and_then(|b| mend_hooks(&b)) {
                Some(b) => fs::write(&dll, b).unwrap_or_else(|e| crate::log::line(&format!("{}: {e}", dll.display()))),
                None => crate::log::line(&format!("{} {}: not the version with the known problem", c.id, c.version)),
            }
        }
        let to = Path::new(DIR).join("Mods").join(&c.id);
        out.extend(files.into_iter().filter_map(|f| Some((f.clone(), to.join(f.strip_prefix(dir).ok()?)))));
    }
    out
}

// ---- What is in the game ----------------------------------------------------------

/// The rest of a path in `Reloaded-II/`.
fn within(f: &str) -> Option<&str> {
    let (top, rest) = f.split_once('/')?;
    top.eq_ignore_ascii_case(DIR).then_some(rest)
}

fn is_loader(r: &Record) -> bool {
    r.files.iter().any(|f| within(f).is_some_and(|f| f.eq_ignore_ascii_case(LOADER)))
}

/// Does this record have mods for Reloaded-II?
pub fn is_mod(r: &Record) -> bool {
    r.files.iter().any(|f| is_config_file(f))
}

fn is_config_file(f: &str) -> bool {
    let parts: Vec<&str> = f.split('/').collect();
    matches!(parts[..], [top, m, _, name] if top.eq_ignore_ascii_case(DIR) && m.eq_ignore_ascii_case("Mods") && name == "ModConfig.json")
}

/// Where the files of a record are now.
fn root(g: &Game, r: &Record) -> PathBuf {
    r.off.as_ref().filter(|o| is_safe(o)).map_or(g.dir().to_path_buf(), |o| g.dir().join(o))
}

/// The mods of a record.
fn configs(g: &Game, r: &Record) -> Vec<Config> {
    let at = root(g, r);
    r.files.iter().filter(|f| is_config_file(f) && is_safe(f)).filter_map(|f| config(&String::from_utf8_lossy(&fs::read(at.join(f)).ok()?))).collect()
}

fn there(g: &Game) -> bool {
    g.loader == Loader::Files && exists(&g.dir().join(DIR))
}

/// The DLL that Proton must take from the game folder.
pub fn proxy(g: &Game) -> Option<String> {
    if !there(g) {
        return None;
    }
    let recs = records::load(g.steam.appid);
    proxy_of(recs.mods.iter().find(|r| r.off.is_none() && is_loader(r))?)
}

fn proxy_of(loader: &Record) -> Option<String> {
    let f = loader.files.iter().find(|f| within(f).is_none() && low(f).ends_with(".dll"))?;
    Path::new(f).file_stem().map(|s| low(&s.to_string_lossy()))
}

/// The mods that need another one that is there, and all of them the loader.
pub fn links(g: &Game) -> Vec<(String, String)> {
    if !there(g) {
        return Vec::new();
    }
    let recs = records::load(g.steam.appid);
    let all: Vec<(String, Vec<Config>)> = recs.mods.iter().map(|r| (mods::id_of(r), configs(g, r))).collect();
    let loader = recs.mods.iter().find(|r| is_loader(r)).map(mods::id_of);
    let owner = |id: &str| all.iter().find(|(_, c)| c.iter().any(|c| c.id.eq_ignore_ascii_case(id))).map(|(o, _)| o.clone());
    let mut out = BTreeSet::new();
    for (user, cs) in all.iter().filter(|(_, c)| !c.is_empty()) {
        out.extend(loader.iter().map(|l| (user.clone(), l.clone())));
        out.extend(cs.iter().flat_map(|c| &c.needs).filter_map(|n| owner(n)).filter(|o| o != user).map(|o| (user.clone(), o)));
    }
    out.into_iter().collect()
}

/// The mods in the order they load: each one after what it needs. One that needs something that isn't there stays
/// out: with it, Reloaded-II would load none. Returns those too.
fn order(all: &[Config]) -> (Vec<String>, Vec<String>) {
    fn visit(c: &Config, by_id: &BTreeMap<String, &Config>, seen: &mut BTreeMap<String, bool>, out: &mut Vec<String>) -> bool {
        if let Some(ok) = seen.get(&low(&c.id)) {
            return *ok;
        }
        // Two that need each other are fine.
        seen.insert(low(&c.id), true);
        let ok = c.needs.iter().all(|n| by_id.get(&low(n)).is_some_and(|d| visit(d, by_id, seen, out)));
        seen.insert(low(&c.id), ok);
        if ok {
            out.push(c.id.clone());
        }
        ok
    }
    let by_id: BTreeMap<String, &Config> = all.iter().map(|c| (low(&c.id), c)).collect();
    let (mut seen, mut out, mut left) = (BTreeMap::new(), Vec::new(), Vec::new());
    for c in all {
        if !visit(c, &by_id, &mut seen, &mut out) {
            left.push(c.id.clone());
        }
    }
    (out, left)
}

// ---- The program of the game ---------------------------------------------------------

/// The program of the game that these mods are for, from the game folder.
fn program(g: &Game, wanted: &[Config]) -> Result<PathBuf> {
    let mut files = Vec::new();
    walk(g.dir(), &mut files);
    let ours = |p: &Path| p.strip_prefix(g.dir()).is_ok_and(|r| !r.starts_with(DIR) && !r.starts_with(crate::deploy::DISABLED) && !r.starts_with(crate::deploy::KEPT));
    files.retain(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && ours(f));
    // A small one of the same name may only start the real one.
    files.sort_by_key(|f| std::cmp::Reverse(f.metadata().map_or(0, |m| m.len())));
    let named = |a: &str| files.iter().find(|f| f.file_name().is_some_and(|n| low(&n.to_string_lossy()) == a));
    if let Some(c) = wanted.iter().find(|c| !c.apps.is_empty() && !c.universal) {
        let Some(exe) = c.apps.iter().find_map(|a| named(a)) else {
            bail!("{}", tr!("{} is a mod for another game ({})", "{} é um mod para outro jogo ({})", c.name, c.apps.join(", ")));
        };
        return Ok(exe.strip_prefix(g.dir())?.to_path_buf());
    }
    let any = wanted.iter().flat_map(|c| &c.apps).find_map(|a| named(a)).or(files.first());
    let exe = any.with_context(|| tr!("the program of {} wasn't found in its folder", "o programa de {} não foi encontrado na pasta dele", g.steam.name))?;
    Ok(exe.strip_prefix(g.dir())?.to_path_buf())
}

/// The DLLs that a 64-bit Windows program loads as it starts, in lower case. `None`: it isn't one.
fn imports(exe: &Path) -> Option<Vec<String>> {
    let mut f = fs::File::open(exe).ok()?;
    let mut read = |at: u64, n: usize| -> Option<Vec<u8>> {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut b = Vec::new();
        f.by_ref().take(n as u64).read_to_end(&mut b).ok()?;
        Some(b)
    };
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as u64);
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as u64);
    let pe = u32_at(&read(0, 64)?, 60)?;
    let head = read(pe, 24 + 128)?;
    if !head.starts_with(b"PE\0\0") || u16_at(&head, 4)? != 0x8664 || u16_at(&head, 24)? != 0x20b {
        return None;
    }
    let table = u32_at(&head, 24 + 120)?;
    let sections = read(pe + 24 + u16_at(&head, 20)?, u16_at(&head, 6)? as usize * 40)?;
    let place = |rva: u64| {
        sections.as_chunks::<40>().0.iter().find_map(|s| {
            let (start, size, raw) = (u32_at(s, 12)?, u32_at(s, 16)?.max(u32_at(s, 8)?), u32_at(s, 20)?);
            (start..start + size).contains(&rva).then(|| rva - start + raw)
        })
    };
    let mut out = Vec::new();
    for i in 0..512 {
        let Some(d) = place(table).and_then(|at| read(at + i * 20, 20)) else { break };
        let Some(name) = u32_at(&d, 12).filter(|n| *n != 0) else { break };
        let b = read(place(name)?, 64)?;
        out.push(String::from_utf8_lossy(b.split(|c| *c == 0).next()?).to_lowercase());
    }
    Some(out)
}

/// The DLL whose place the ASI loader takes.
fn proxy_for(g: &Game, exe: &Path) -> Result<&'static str> {
    let Some(loads) = imports(&g.dir().join(exe)) else {
        bail!("{}", tr!("Reloaded-II here only works with 64-bit games", "aqui o Reloaded-II só funciona com jogos de 64 bits"));
    };
    let beside = g.dir().join(exe.parent().unwrap_or(Path::new("")));
    let mut names = crate::deploy::Names::new(&beside);
    PROXIES.into_iter().find(|p| loads.iter().any(|l| l == p) && !exists(&beside.join(names.fit(Path::new(p))))).with_context(|| {
        tr!("{} loads none of the DLLs that can start Reloaded-II, or other mods took them", "{} não carrega nenhuma das DLLs que podem iniciar o Reloaded-II, ou outros mods já usam elas", g.steam.name)
    })
}

// ---- .NET ------------------------------------------------------------------------------

type Version = [u32; 3];

fn version(s: &str) -> Version {
    let mut n = s.split(['.', '-']).map(|p| p.parse().unwrap_or(0));
    std::array::from_fn(|_| n.next().unwrap_or(0))
}

/// The .NET that the loader asks for.
fn wanted_net(g: &Game) -> Version {
    let text = fs::read_to_string(g.dir().join(DIR).join(RUNTIME)).unwrap_or_default();
    let v = mods::lenient_json(&text).unwrap_or_default();
    v["runtimeOptions"]["frameworks"][0]["version"].as_str().map_or([9, 0, 0], version)
}

fn dotnet(g: &Game) -> Option<PathBuf> {
    proton::prefix(&g.steam).map(|p| p.join("drive_c/Program Files/dotnet"))
}

fn has_net(at: &Path, want: Version) -> bool {
    let has = |sub: &str| fs::read_dir(at.join(sub)).into_iter().flatten().flatten().map(|e| version(&e.file_name().to_string_lossy())).any(|v| v[0] == want[0] && v >= want);
    has("shared/Microsoft.NETCore.App") && has("shared/Microsoft.WindowsDesktop.App") && has("host/fxr")
}

/// Puts Microsoft's .NET in the prefix. Without it the game would open to a message about it.
fn install_net(g: &Game) -> Result<()> {
    let at = dotnet(g).with_context(|| not_opened(g))?;
    let want = wanted_net(g);
    if has_net(&at, want) {
        return Ok(());
    }
    let base = server("LINMODS_DOTNET", "https://builds.dotnet.microsoft.com/dotnet/release-metadata");
    let r = fetch::agent().get(&format!("{base}/{}.{}/releases.json", want[0], want[1])).call();
    let v: Value = r.map_err(|e| anyhow!(e.kind().to_string())).context(tr!("couldn't reach Microsoft's site for .NET", "falha ao consultar o site da Microsoft para o .NET"))?.into_json()?;
    let tmp = TempDir::new()?;
    for (kind, file) in [("runtime", "dotnet-runtime-win-x64.zip"), ("windowsdesktop", "windowsdesktop-runtime-win-x64.zip")] {
        let f = v["releases"][0][kind]["files"].as_array().into_iter().flatten().find(|f| f["name"] == file);
        let (url, sha512) = f.and_then(|f| Some((f["url"].as_str()?, f["hash"].as_str()?))).with_context(|| tr!("couldn't find .NET on Microsoft's site", "não achei o .NET no site da Microsoft"))?;
        let name = url.rsplit('/').next().unwrap_or(file);
        let want = fetch::Expected { sha512: Some(sha512.into()), ..Default::default() };
        let zip = get(url, &crate::loaders::cache_dir().join(name), &want, ".NET")?;
        install::extract_zip(&zip, &tmp.0)?;
    }
    let mut tx = Deploy::new(&at);
    tx.copy_tree(&tmp.0, &at)?;
    if !has_net(&at, want) {
        bail!("{}", tr!("the .NET from Microsoft's site is too old for Reloaded-II", "o .NET do site da Microsoft é antigo demais para o Reloaded-II"));
    }
    tx.commit();
    Ok(())
}

fn not_opened(g: &Game) -> String {
    tr!("open {} once so its Windows folder is created, then try again", "abra {} uma vez para a pasta do Windows dele ser criada e tente de novo", g.steam.name)
}

// ---- Downloads ----------------------------------------------------------------------------

/// Downloads a file, or takes the one from before.
fn get(url: &str, to: &Path, want: &fetch::Expected, what: &str) -> Result<PathBuf> {
    if !to.is_file() {
        let mut last = u64::MAX;
        let mut tell = |done: u64, all: u64| {
            let part = (done * 100).checked_div(all).unwrap_or(0);
            if part != last {
                last = part;
                crate::gui::progress(&tr!("Downloading {what}… {part}%", "Baixando {what}… {part}%"));
            }
        };
        fetch::file(url, to, want, &|| true, &mut tell).with_context(|| tr!("couldn't download {what}", "falha ao baixar {what}"))?;
    }
    Ok(to.to_path_buf())
}

/// The file of a release that has this mod. The names have the version in them, and a release can have many mods.
fn pick<'a>(names: &[&'a str], id: &str) -> Option<&'a str> {
    let simple = |s: &str| low(s).chars().filter(char::is_ascii_alphanumeric).collect::<String>();
    // "Name1.2.3.7z" → "name"
    let stem = |n: &str| {
        let s = n.rsplit_once('.').map_or(n, |(s, _)| s);
        simple(s.trim_end_matches(|c: char| c.is_ascii_digit() || ".-_ ".contains(c)))
    };
    // "Name1.0_to_1.1.7z" only has what changed.
    let whole: Vec<&'a str> = names.iter().copied().filter(|n| [".7z", ".zip", ".rar"].iter().any(|e| low(n).ends_with(e)) && !n.contains("_to_")).collect();
    let id = simple(id);
    let only = |l: Vec<&'a str>| if let [one] = l[..] { Some(one) } else { None };
    let named = |same: &dyn Fn(&str) -> bool| only(whole.iter().copied().filter(|n| same(&stem(n))).collect());
    named(&|s| s == id).or_else(|| named(&|s| s.len() > 5 && id.contains(s))).or_else(|| only(whole.clone()))
}

fn from_github(repo: &str, id: &str, dir: &Path) -> Result<PathBuf> {
    let all = github_assets(repo, None)?;
    let name = pick(&all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), id);
    let a = all.iter().find(|a| Some(a.name.as_str()) == name && install::is_plain_name(&a.name)).with_context(|| tr!("couldn't find the right file in the latest release of {repo}", "não achei o arquivo certo na versão mais nova de {repo}"))?;
    get(&a.url, &dir.join(&a.name), &fetch::Expected { sha256: a.sha256.clone(), ..Default::default() }, id)
}

fn from_gamebanana(item: u64, id: &str, dir: &Path) -> Result<PathBuf> {
    let newest = gamebanana::to_get(item, None)?.into_iter().find_map(|v| match v.from {
        crate::versions::From::Nexus { source, .. } => Some(source.file_id),
        _ => None,
    });
    let d = gamebanana::download(item, newest.context("GameBanana")?)?;
    get(&d.url, &dir.join(&d.file_name), &fetch::Expected { size: d.size, md5: d.md5, ..Default::default() }, id)
}

/// The packages of Reloaded-II's own site, for what isn't where the mods say, or when GitHub doesn't answer.
fn from_packages(id: &str, dir: &Path) -> Result<PathBuf> {
    let base = format!("{}/{}", server("LINMODS_RELOADED_PACKAGES", "https://packages.sewer56.moe/v3/package"), low(id));
    let v: Value = fetch::agent().get(&format!("{base}/index.json")).call().map_err(|e| anyhow!(e.kind().to_string()))?.into_json()?;
    let last = v["versions"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).filter(|v| !v.contains('-') && install::is_plain_name(v)).max_by_key(|v| version(v));
    let last = last.context("no versions")?;
    // A .nupkg is a .zip.
    get(&format!("{base}/{last}/{}.{last}.nupkg", low(id)), &dir.join(format!("{id}.{last}.zip")), &Default::default(), id)
}

/// Downloads a mod that others need. Returns the archive's name and the mod's folder.
fn fetch_mod(id: &str, places: &[From], tmp: &Path) -> Result<(String, PathBuf, Config)> {
    let mut why = anyhow!("{}", tr!("the mods don't say where to get it", "os mods não dizem de onde baixar"));
    for (i, from) in places.iter().map(Some).chain([None]).enumerate() {
        let dir = tmp.join(i.to_string());
        let got = (|| {
            let file = match from {
                Some(From::GitHub(repo)) => from_github(repo, id, &dir)?,
                Some(From::GameBanana(item)) => from_gamebanana(*item, id, &dir)?,
                None => from_packages(id, &dir)?,
            };
            let to = dir.join("files");
            fs::create_dir_all(&to)?;
            install::extract(&file, &to)?;
            let (at, c) = inside(&to).into_iter().find(|(_, c)| c.id.eq_ignore_ascii_case(id)).with_context(|| tr!("the file has another mod in it", "o arquivo tem outro mod dentro"))?;
            Ok((file.file_name().unwrap_or_default().to_string_lossy().to_string(), at, c))
        })();
        match got {
            Ok(g) => return Ok(g),
            Err(e) => {
                let e: anyhow::Error = e;
                crate::log::line(&format!("{id}, {from:?}: {e:#}"));
                // The first reason says more than the one of the last resort.
                if i == 0 && from.is_some() {
                    why = e;
                }
            }
        }
    }
    Err(why)
}

/// A newer version of a mod, from where its author publishes them.
pub struct Newer {
    pub version: String,
    asset: Asset,
}

/// The mods that others need come in their last version, which the authors only try with the last version of this one.
/// Reloaded-II's own program updates them all as it opens.
pub fn newer(new: &[Config]) -> Option<Newer> {
    let [c] = new else { return None };
    let mut all = github_assets(c.home.as_ref()?, None).inspect_err(|e| crate::log::line(&format!("{}: {e:#}", c.id))).ok()?;
    let name = pick(&all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), &c.id)?.to_string();
    let asset = all.swap_remove(all.iter().position(|a| a.name == name && install::is_plain_name(&name))?);
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
    let number = stem.trim_start_matches(|c: char| !c.is_ascii_digit()).rsplit(|c: char| !c.is_ascii_digit() && c != '.').next().unwrap_or_default().trim_matches('.').to_string();
    (!number.is_empty() && !c.version.is_empty() && version(&number) > version(&c.version)).then_some(Newer { version: number, asset })
}

/// Where the newer versions wait until they are installed.
pub fn newer_dir() -> PathBuf {
    crate::meta::cache_root().join("reloaded")
}

pub fn get_newer(n: &Newer) -> Result<PathBuf> {
    let want = fetch::Expected { sha256: n.asset.sha256.clone(), size: n.asset.size, ..Default::default() };
    get(&n.asset.url, &newer_dir().join(&n.asset.name), &want, &n.asset.name)
}

/// The loader's files, each with its place in the game folder.
fn loader_files(g: &Game, exe: &Path, tmp: &Path) -> Result<(String, Vec<(PathBuf, PathBuf)>)> {
    let proxy = proxy_for(g, exe)?;
    let a: Asset = github_assets("Reloaded-Project/Reloaded-II", None)?.into_iter().find(|a| a.name == "Release.zip").with_context(|| tr!("couldn't find the right file in the latest release of {}", "não achei o arquivo certo na versão mais nova de {}", NAME))?;
    let tag = a.url.rsplit('/').nth(1).filter(|t| install::is_plain_name(t)).unwrap_or("latest");
    let name = format!("{NAME} {tag}.zip");
    let zip = get(&a.url, &crate::loaders::cache_dir().join(&name), &fetch::Expected { sha256: a.sha256.clone(), ..Default::default() }, NAME)?;
    let (all, asi) = (tmp.join("loader"), tmp.join("asi"));
    [&all, &asi].iter().try_for_each(fs::create_dir_all)?;
    install::extract_zip(&zip, &all)?;
    install::extract(&all.join("Loader/Asi/UltimateAsiLoader.7z"), &asi)?;
    let mut files = Vec::new();
    walk(&all.join("Loader/X64"), &mut files);
    let mut out: Vec<(PathBuf, PathBuf)> = files.into_iter().chain([all.join("LICENSE.txt")]).filter(|f| f.is_file()).filter_map(|f| Some((f.clone(), Path::new(DIR).join(f.strip_prefix(&all).ok()?)))).collect();
    let beside = exe.parent().unwrap_or(Path::new(""));
    let program = low(&exe.file_name().unwrap_or_default().to_string_lossy());
    let (ini, app) = (tmp.join("global.ini"), tmp.join("AppConfig.json"));
    fs::write(&ini, ASI)?;
    // `sync` fills it in.
    fs::write(&app, "{}")?;
    out.extend([
        (asi.join("ASILoader64.dll"), beside.join(proxy)),
        (all.join("Loader/X64/Bootstrapper/Reloaded.Mod.Loader.Bootstrapper.dll"), beside.join("scripts/Reloaded.Mod.Loader.Bootstrapper.asi")),
        (ini, beside.join("scripts/global.ini")),
        (app, Path::new(DIR).join("Apps").join(program).join("AppConfig.json")),
    ]);
    Ok((name, out))
}

// ---- Installing a mod --------------------------------------------------------------------------

/// An install that stopped: the mod needs these, and nobody said yet that they can be downloaded.
#[derive(Debug)]
pub struct Needs(pub Vec<String>);

impl std::fmt::Display for Needs {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", tr!("it also needs {}. `install --get` downloads that too.", "ele também precisa de {}. `install --get` baixa isso também.", self.0.join(", ")))
    }
}

impl std::error::Error for Needs {}

/// What has to be downloaded for these mods to load; with `offer`, also a newer version of the mod itself. Fails
/// when they can't go in this game.
pub fn needs(g: &Game, new: &[Config], offer: bool) -> Result<Vec<String>> {
    let at = dotnet(g).filter(|_| plugins::user_dir(g).is_some()).with_context(|| not_opened(g))?;
    let recs = records::load(g.steam.appid);
    let exe = program(g, new)?;
    let mut out = Vec::new();
    if !recs.mods.iter().any(is_loader) {
        proxy_for(g, &exe)?;
        out.push(NAME.to_string());
    }
    if !has_net(&at, wanted_net(g)) {
        out.push(tr!(".NET {}, from Microsoft (75 MB)", ".NET {}, da Microsoft (75 MB)", wanted_net(g)[0]));
    }
    out.extend(missing(g, &recs, new).0);
    if !out.is_empty() && offer
        && let Some(n) = newer(new)
    {
        let mb = n.asset.size.map(|s| format!(" ({} MB)", s.div_ceil(1_000_000))).unwrap_or_default();
        out.insert(0, tr!("{} {}{mb}, from its GitHub page: this file is {}", "{} {}{mb}, da página dele no GitHub: este arquivo é o {}", new[0].name, n.version, new[0].version));
    }
    Ok(out)
}

/// Mods that `new` needs, directly or not, and aren't there. And where the mods say that each one is.
fn missing(g: &Game, recs: &Records, new: &[Config]) -> (Vec<String>, Vec<(String, From)>) {
    let all: Vec<Config> = recs.mods.iter().flat_map(|r| configs(g, r)).chain(new.iter().cloned()).collect();
    let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
    let mut todo: Vec<&String> = new.iter().flat_map(|c| &c.needs).rev().collect();
    while let Some(n) = todo.pop() {
        if !seen.insert(low(n)) {
            continue;
        }
        match all.iter().find(|c| c.id.eq_ignore_ascii_case(n)) {
            Some(c) => todo.extend(c.needs.iter().rev()),
            None => out.push(n.clone()),
        }
    }
    (out, all.into_iter().flat_map(|c| c.from).collect())
}

/// Installs the loader, .NET and the mods that `new` needs. Returns what couldn't be found.
pub fn get_ready(g: &Game, new: &[Config]) -> Result<Vec<String>> {
    if needs(g, new, false)?.is_empty() {
        return Ok(Vec::new());
    }
    if proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    let exe = program(g, new)?;
    if !records::load(g.steam.appid).mods.iter().any(is_loader) {
        let tmp = TempDir::new()?;
        let (name, files) = loader_files(g, &exe, &tmp.0)?;
        install::install_files(g, NAME, &name, files)?;
    }
    install_net(g)?;
    let (mut failed, mut got): (Vec<(String, String)>, Vec<String>) = Default::default();
    loop {
        let (ids, places) = missing(g, &records::load(g.steam.appid), new);
        let Some(id) = ids.into_iter().find(|i| !failed.iter().any(|(f, _)| f == i)) else { break };
        let mut from: Vec<From> = Vec::new();
        for (_, f) in places.into_iter().filter(|(i, _)| *i == low(&id)) {
            if !from.contains(&f) {
                from.push(f);
            }
        }
        // GitHub's files have a checksum, and no limit of their own.
        from.sort_by_key(|f| matches!(f, From::GameBanana(_)));
        let tmp = TempDir::new()?;
        match fetch_mod(&id, &from, &tmp.0) {
            Ok((archive, at, c)) => {
                let name = c.name.clone();
                got.push(mods::id_of(&install::install_files(g, &name, &archive, files_of(&[(at, c)]))?));
            }
            Err(e) => failed.push((id, format!("{e:#}"))),
        }
    }
    crate::gui::progress(&tr!("Installing…", "Instalando…"));
    // They would fill the list.
    if !got.is_empty() {
        let group = tr!("Needed by other mods", "Necessários para outros mods");
        let is_new = !records::load(g.steam.appid).labels.groups.iter().any(|l| l.name == group);
        crate::labels::set_group(g, &got, Some(&group))?;
        if is_new {
            crate::labels::fold(g, &group)?;
        }
    }
    Ok(failed.into_iter().map(|(id, e)| format!("{id} ({e})")).collect())
}

/// For the end of an install that went well: why the mod still won't load.
pub fn warning(g: &Game, rec: &Record, failed: &[String]) -> Option<String> {
    if !failed.is_empty() {
        return Some(tr!("it won't load without {}", "ele não vai carregar sem {}", failed.join(", ")));
    }
    let recs = records::load(g.steam.appid);
    let off: Vec<String> = recs.mods.iter().filter(|r| r.off.is_some()).map(mods::id_of).collect();
    let around = links(g).into_iter().filter(|(u, n)| *u == mods::id_of(rec) && off.contains(n)).map(|(_, n)| n).collect::<Vec<_>>();
    (!around.is_empty()).then(|| tr!("it won't load while these are off: {}", "ele não vai carregar enquanto estes estiverem desligados: {}", around.join(", ")))
}

// ---- Its settings -------------------------------------------------------------------------------

pub fn applies(g: &Game) -> bool {
    g.loader == Loader::Files && (there(g) || settings(g).is_some_and(|d| d.join(MARK).is_file()))
}

fn settings(g: &Game) -> Option<PathBuf> {
    plugins::user_dir(g).map(|u| u.join(SETTINGS))
}

/// A path of this system as Wine shows it: `Z:` is the root.
fn windows(p: &Path) -> String {
    format!("Z:{}", p.to_string_lossy().replace('/', "\\"))
}

/// The JSON `old` with these values. The rest stays as Reloaded-II, or the user, left it.
fn with(old: &str, new: Value) -> Option<String> {
    let mut v = mods::lenient_json(old).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let before = v.clone();
    if let (Some(v), Value::Object(new)) = (v.as_object_mut(), new) {
        v.extend(new);
    }
    (v != before).then(|| serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// Before "Play": .NET is in the prefix, which the user may have made again.
pub fn before_play(g: &Game) -> Result<()> {
    if there(g) && records::load(g.steam.appid).mods.iter().any(|r| r.off.is_none() && is_loader(r)) {
        install_net(g)?;
    }
    Ok(())
}

/// Writes which mods load, and where they are. The caller holds the game's lock.
pub fn sync(g: &Game) -> Result<()> {
    let recs = records::load(g.steam.appid);
    let Some(loader) = recs.mods.iter().find(|r| r.off.is_none() && is_loader(r)) else { return undo(g) };
    let at = settings(g).with_context(|| not_opened(g))?;
    let closed = || if proton::running(&g.steam) { Err(anyhow!("{}", tr!("close {} first", "feche {} antes", g.steam.name))) } else { Ok(()) };

    let app = loader.files.iter().find(|f| f.ends_with("/AppConfig.json") && is_safe(f)).context("AppConfig.json")?;
    let program = app.rsplit('/').nth(1).unwrap_or_default().to_string();
    let proxy = proxy_of(loader).context("ASI loader")?;
    // The program is beside the DLL.
    let beside = loader.files.iter().find(|f| within(f).is_none() && low(f).ends_with(".dll")).map(|f| g.dir().join(f)).and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let exe = beside.join(crate::deploy::Names::new(&beside).fit(Path::new(&program)));
    let on: Vec<Config> = recs.mods.iter().filter(|r| r.off.is_none()).flat_map(|r| configs(g, r)).collect();
    let (load, left) = order(&on);
    if !left.is_empty() {
        crate::log::line(&format!("{}: without what they need, these don't load: {}", g.steam.name, left.join(", ")));
    }
    let old = fs::read_to_string(g.dir().join(app)).unwrap_or_default();
    let new = json!({"AppId": program, "AppName": g.steam.name, "AppLocation": windows(&exe), "EnabledMods": load, "SortedMods": load});
    if let Some(text) = with(&old, new) {
        closed()?;
        let tmp = TempDir::new()?;
        fs::write(tmp.0.join("app"), text)?;
        let mut tx = Deploy::new(g.dir());
        tx.copy(&tmp.0.join("app"), &g.dir().join(app))?;
        tx.commit();
        mods::remove_empty(&g.dir().join(crate::deploy::KEPT));
    }

    let (file, mark) = (at.join("ReloadedII.json"), at.join(MARK));
    let home = |sub: &str| windows(&g.dir().join(DIR).join(sub));
    let new = json!({
        "LoaderPath32": home("Loader/X86/Reloaded.Mod.Loader.dll"),
        "LoaderPath64": home(LOADER),
        "LauncherPath": home("Reloaded-II.exe"),
        "Bootstrapper32Path": home("Loader/X86/Bootstrapper/Reloaded.Mod.Loader.Bootstrapper.dll"),
        "Bootstrapper64Path": home("Loader/X64/Bootstrapper/Reloaded.Mod.Loader.Bootstrapper.dll"),
        "ApplicationConfigDirectory": home("Apps"),
        "ModConfigDirectory": home("Mods"),
        "ModUserConfigDirectory": home("User/Mods"),
        "MiscConfigDirectory": home("User/Misc"),
        "PluginConfigDirectory": home("Plugins"),
        "FirstLaunch": false,
        "ShowConsole": false,
    });
    let ours = mark.is_file();
    let old = if ours { fs::read_to_string(&file).unwrap_or_default() } else { String::new() };
    if let Some(text) = with(&old, new) {
        closed()?;
        fs::create_dir_all(&at)?;
        // Of a Reloaded-II that the user installed there.
        if !ours && file.is_file() {
            fs::rename(&file, at.join(BACKUP))?;
        }
        fs::write(&mark, json!({"dll": proxy}).to_string())?;
        let tmp = at.join("ReloadedII.json.lin-mods-tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &file)?;
    }
    if !proton::has_override(&g.steam, &proxy) {
        proton::set_dll(&g.steam, &proxy, true)?;
    }
    Ok(())
}

/// The prefix as it was before Reloaded-II, except for .NET.
fn undo(g: &Game) -> Result<()> {
    let Some(at) = settings(g) else { return Ok(()) };
    let Ok(mark) = fs::read_to_string(at.join(MARK)) else { return Ok(()) };
    let dll = mods::lenient_json(&mark).and_then(|v| Some(v["dll"].as_str()?.to_string()));
    if let Some(dll) = dll.filter(|d| proton::has_override(&g.steam, d) && !g.dlls().contains(d)) {
        proton::set_dll(&g.steam, &dll, false)?;
    }
    let file = at.join("ReloadedII.json");
    if file.is_file() {
        fs::remove_file(&file)?;
    }
    if at.join(BACKUP).is_file() {
        fs::rename(at.join(BACKUP), &file)?;
    }
    fs::remove_file(at.join(MARK))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(id: &str, needs: &[&str]) -> Config {
        Config { id: id.into(), name: id.into(), needs: needs.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn mods_load_after_what_they_need() {
        let all = [cfg("femc", &["Essentials", "hooks"]), cfg("essentials", &["Hooks"]), cfg("alone", &["gone"]), cfg("on.alone", &["alone"]), cfg("hooks", &[]), cfg("a", &["b"]), cfg("b", &["a"])];
        let (load, left) = order(&all);
        assert_eq!(load, ["hooks", "essentials", "femc", "b", "a"]);
        assert_eq!(left, ["alone", "on.alone"]);
    }

    #[test]
    fn mends_only_the_version_it_knows() {
        let il = [0x17u8, 0xd3, 0x15, 0xe0, 0x1a, 0x28];
        let x64 = [0xb9u8, 8, 0, 0, 0, 0xba, 1, 0, 0, 0, 0x41, 0xb8, 0xff, 0xff, 0xff, 0xff, 0x41, 0xb9, 4, 0, 0, 0];
        let dll = [&b"MZ"[..], &x64, b"a", &x64, b"b", &il, b"c", &il, b"d"].concat();
        let new = mend_hooks(&dll).unwrap();
        let changed: Vec<(usize, u8)> = dll.iter().zip(&new).enumerate().filter(|(_, (a, b))| a != b).map(|(i, (_, b))| (i, *b)).collect();
        assert_eq!(changed, [(17, 0x7f), (40, 0x7f), (49, 0x15), (50, 0x17), (51, 0x64), (56, 0x15), (57, 0x17), (58, 0x64)]);
        assert!(new.len() == dll.len() && mend_hooks(&new).is_none());
        assert!(mend_hooks(&[&il[..], &x64, &x64].concat()).is_none() && mend_hooks(b"").is_none());
    }

    #[test]
    fn finds_the_file_of_a_mod_in_a_release() {
        let many = ["AFS.Stream.Emulator2.0.3.7z", "FileEmulationFramework.Lib.1.1.2.nupkg", "FileEmulationFramework2.3.0.7z", "Sewer56.Update.ReleaseMetadata.json.br"];
        assert_eq!(pick(&many, "reloaded.universal.fileemulationframework"), Some(many[2]));
        let two = ["UnrealEssentials2.0.3.7z", "UTOC.Stream.Emulator2.0.2_to_2.0.3.7z", "UTOC.Stream.Emulator2.0.3.7z"];
        assert_eq!(pick(&two, "UTOC.Stream.Emulator"), Some(two[2]));
        assert_eq!(pick(&two, "unrealessentials"), Some(two[0]));
        assert_eq!(pick(&two, "another"), None);
        assert_eq!(pick(&["Reloaded.Hooks.ReloadedII1.16.1_to_1.16.3.7z", "Reloaded.Hooks.ReloadedII1.16.3.7z"], "reloaded.sharedlib.hooks"), Some("Reloaded.Hooks.ReloadedII1.16.3.7z"));
    }

    #[test]
    fn reads_what_a_mod_needs_and_where_it_is() {
        let c = config(
            "\u{feff}{\"ModId\": \"p3rpc.femc\", \"ModName\": \"Femc\", \"ModDependencies\": [\"a.b\", \"../x\"], \"SupportedAppId\": [\"P3R.exe\"], \"PluginData\": {
            \"GitHubDependencies\": {\"IdToConfigMap\": {\"A.b\": {\"Config\": {\"UserName\": \"U\", \"RepositoryName\": \"r.x\"}}, \"c\": {\"Config\": {\"UserName\": \"..\", \"RepositoryName\": \"r\"}}}},
            \"GameBananaDependencies\": {\"IdToConfigMap\": {\"d\": {\"Config\": {\"ItemType\": \"Mod\", \"ItemId\": 5}}}}}}",
        )
        .unwrap();
        assert_eq!((c.id.as_str(), c.needs, c.apps), ("p3rpc.femc", vec!["a.b".to_string()], vec!["p3r.exe".to_string()]));
        assert_eq!(c.from, [("a.b".to_string(), From::GitHub("U/r.x".into())), ("d".into(), From::GameBanana(5))]);
        assert!(config(r#"{"ModId": "..", "SupportedAppId": []}"#).is_none() && config(r#"{"ModId": "x"}"#).is_none());
    }

    #[test]
    fn settings_keep_what_is_not_ours() {
        let new = with(r#"{"AppArguments": "-x", "AppId": "old"}"#, json!({"AppId": "p3r.exe"})).unwrap();
        let v: Value = serde_json::from_str(&new).unwrap();
        assert!(v["AppArguments"] == "-x" && v["AppId"] == "p3r.exe");
        assert_eq!(with(&new, json!({"AppId": "p3r.exe"})), None);
        assert_eq!(windows(Path::new("/mnt/a b/P3R.exe")), "Z:\\mnt\\a b\\P3R.exe");
        assert!(version("9.0.23") > version("9.0.8") && version("10.0.0-rc.1") == [10, 0, 0]);
    }
}
