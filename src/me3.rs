//! ELDEN RING and Nightreign through me3 (https://github.com/garyttierney/me3, MIT or Apache-2.0), which starts the
//! game in Proton with the files and the .dll mods of a profile. The app downloads it, writes the profile from what is
//! in the game's `mod` and `mods` folders, and joins the regulation.bin of ELDEN RING's mods (see `regulation`).
//! Nothing here goes to the game's folder. Experimental: it was written without a copy of the game to try it on.

use crate::games::Game;
use crate::regulation::{self, Regulation};
use crate::{fetch, records, steam};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const NAME: &str = "me3";
const REPO: &str = "garyttierney/me3";
/// The other loaders: with them the user's own setup stays as it is.
const ENGINE: &str = "Game/modengine2_launcher.exe";
const DLL_LOADER: &str = "Game/dinput8.dll";
const REGULATION: &str = "Game/regulation.bin";
const TABLES: &str = "Game/mod/regulation.bin";
/// Seamless Co-op, of each game.
const SEAMLESS: [&str; 2] = ["Game/SeamlessCoop/ersc.dll", "Game/SeamlessCoop/nrsc.dll"];

fn dir() -> PathBuf {
    records::data_dir().join("me3")
}

fn program() -> PathBuf {
    dir().join("program")
}

fn own(g: &Game) -> PathBuf {
    dir().join(g.steam.appid.to_string())
}

fn profile(g: &Game) -> PathBuf {
    own(g).join("lin-mods.me3")
}

fn joined(g: &Game) -> PathBuf {
    own(g).join("joined")
}

pub fn is_there() -> bool {
    program().join("bin/me3").is_file()
}

/// What me3 calls the game. It finds games through Steam.
fn id(g: &Game) -> Option<&'static str> {
    g.def.filter(|_| g.steam.other.is_none())?.me3.as_deref()
}

fn at(g: &Game, rel: &str) -> PathBuf {
    g.dir().join(crate::deploy::Names::new(g.dir()).fit(Path::new(rel)))
}

fn has_files(d: &Path) -> bool {
    fs::read_dir(d).into_iter().flatten().flatten().any(|e| if e.path().is_dir() { has_files(&e.path()) } else { true })
}

/// What me3 has to load.
#[derive(Debug, Default)]
struct Wanted {
    files: bool,
    dlls: Vec<PathBuf>,
}

fn wanted(g: &Game) -> Option<Wanted> {
    id(g).filter(|_| !at(g, ENGINE).is_file())?;
    let files = has_files(&at(g, "Game/mod"));
    let mut dlls: Vec<PathBuf> = Vec::new();
    // Elden Mod Loader loads them by itself.
    if !at(g, DLL_LOADER).is_file() {
        let there = fs::read_dir(at(g, "Game/mods")).into_iter().flatten().flatten().map(|e| e.path());
        dlls.extend(there.filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))));
        dlls.sort();
    }
    // Alone, Seamless Co-op has its own way to start the game.
    if !files && dlls.is_empty() {
        return None;
    }
    dlls.extend(SEAMLESS.iter().map(|s| at(g, s)).filter(|p| p.is_file()));
    Some(Wanted { files, dlls })
}

/// Is it a game that me3 can load?
pub fn is_for(g: &Game) -> bool {
    id(g).is_some()
}

/// Do the mods that are on need me3?
pub fn applies(g: &Game) -> bool {
    wanted(g).is_some()
}

/// The mods need it, and it isn't here yet.
pub fn missing(g: &Game) -> bool {
    !is_there() && applies(g)
}

/// Does "Play" start the game with it?
pub fn starts(g: &Game) -> bool {
    is_there() && applies(g)
}

/// Downloads the newest version. Returns its number.
pub fn install(mut progress: impl FnMut(u64, u64)) -> Result<String> {
    let asset = crate::loaders::github_asset(REPO, None, |n| n == "me3-linux-amd64.tar.gz")?;
    let version = asset.url.split("/download/").nth(1).and_then(|r| r.split('/').next()).unwrap_or("?").to_string();
    let work = dir().join("new");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let done = (|| {
        let archive = work.join(&asset.name);
        let want = fetch::Expected { size: asset.size, sha256: asset.sha256, ..Default::default() };
        fetch::file(&asset.url, &archive, &want, &|| true, &mut progress).with_context(|| tr!("couldn't download {}", "falha ao baixar {}", asset.name))?;
        let out = work.join("program");
        fs::create_dir_all(&out)?;
        let run = Command::new("tar").arg("-xzf").arg(&archive).arg("--no-same-owner").arg("-C").arg(&out).output()?;
        if !run.status.success() || !out.join("bin/me3").is_file() || !out.join("bin/win64/me3-launcher.exe").is_file() {
            bail!("{}", tr!("couldn't extract it: {}", "falha ao extrair: {}", String::from_utf8_lossy(&run.stderr).trim()));
        }
        fs::write(out.join("version"), &version)?;
        if crate::deploy::exists(&program()) {
            fs::rename(program(), work.join("old"))?;
        }
        fs::rename(&out, program())?;
        Ok(())
    })();
    let _ = fs::remove_dir_all(&work);
    done.map(|()| version)
}

/// Brings it up to date, when it is here: an update of the game often needs a new me3.
pub fn update() -> Result<()> {
    if !is_there() {
        return Ok(());
    }
    let now = fs::read_to_string(program().join("version")).unwrap_or_default();
    let asset = crate::loaders::github_asset(REPO, None, |n| n == "me3-linux-amd64.tar.gz")?;
    if now.is_empty() || !asset.url.contains(&format!("/{now}/")) {
        let v = install(|_, _| {})?;
        crate::log::line(&format!("me3 updated to {v}"));
    }
    Ok(())
}

/// Writes the profile that is on now. The caller holds the game's lock.
pub fn sync(g: &Game) -> Result<()> {
    let (Some(id), Some(w)) = (id(g), wanted(g).filter(|_| is_there())) else {
        if own(g).is_dir() {
            fs::remove_dir_all(own(g))?;
        }
        return Ok(());
    };
    fs::create_dir_all(own(g))?;
    let tables = joins(g) && join(g)?;
    let text = profile_text(g, id, &w, tables);
    if fs::read_to_string(profile(g)).ok().as_deref() != Some(&text) {
        fs::write(profile(g), text)?;
    }
    Ok(())
}

fn profile_text(g: &Game, id: &str, w: &Wanted, tables: bool) -> String {
    let path = |p: &Path| toml::Value::String(p.to_string_lossy().into()).to_string();
    let mut t = String::from("# Written by lin-mods, again at each change of the mods.\nprofileVersion = \"v1\"\n");
    // Seamless Co-op has saves of its own. For the others, me3 makes this one from the save of the game without mods.
    if !w.dlls.iter().any(|d| SEAMLESS.iter().any(|s| d.file_name() == Path::new(s).file_name())) {
        t += "savefile = \"lin-mods.sl2\"\n";
    }
    t += &format!("\n[[supports]]\ngame = \"{id}\"\n");
    for d in &w.dlls {
        t += &format!("\n[[natives]]\npath = {}\n", path(d));
    }
    if w.files {
        t += &format!("\n[[packages]]\nid = \"mods\"\npath = {}\n", path(&at(g, "Game/mod")));
    }
    // The last one wins.
    if tables {
        t += &format!("\n[[packages]]\nid = \"joined\"\npath = {}\nload_after = [{{ id = \"mods\", optional = false }}]\n", path(&joined(g)));
    }
    t
}

/// What came out of joining the tables, kept to not do it again.
#[derive(Default, Serialize, Deserialize)]
struct Joined {
    /// The app, its language (of the problems) and the files that it was made from.
    from: Vec<String>,
    /// There is a joined file.
    made: bool,
    /// The mods in it, the one that wins first.
    mods: Vec<String>,
    /// Name of the mod, and what is wrong.
    problems: Vec<(String, String)>,
}

fn state(g: &Game) -> Joined {
    fs::read_to_string(own(g).join("joined.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Joins the regulation.bin of the mods that are on. Is there a joined one to use?
fn join(g: &Game) -> Result<bool> {
    // The one that wins first.
    let recs = records::load(g.steam.appid);
    let mods: Vec<(String, PathBuf)> = recs.mods.iter().rev().filter(|r| r.off.is_none() && !recs.apart).filter_map(|r| {
        let f = r.files.iter().find(|f| f.eq_ignore_ascii_case(TABLES) && !r.hidden.contains_key(*f))?;
        Some((r.name.clone(), g.dir().join(r.replaced.get(f).unwrap_or(f))))
    }).collect();
    let made = joined(g).join("regulation.bin");
    let mut from = vec![format!("{} {}", env!("CARGO_PKG_VERSION"), crate::i18n::index())];
    if !mods.is_empty() {
        from.push(fetch::sha256(&at(g, REGULATION)).unwrap_or_default());
        for (name, p) in &mods {
            from.push(format!("{name} {}", fetch::sha256(p)?));
        }
    }
    let before = state(g);
    if before.from == from && before.made == made.is_file() {
        return Ok(before.made);
    }
    let mut now = Joined { from, ..Default::default() };
    match join_files(g, &mods, &mut now) {
        Ok(Some(bytes)) => {
            fs::create_dir_all(joined(g))?;
            let new = joined(g).join("new");
            fs::write(&new, bytes)?;
            fs::rename(&new, &made)?;
            now.made = true;
        }
        Ok(None) => {}
        Err(e) => {
            let why = tr!("its tables (regulation.bin) weren't joined with the ones of the others: {e:#}", "as tabelas dele (regulation.bin) não foram juntadas com as dos outros: {e:#}");
            now.problems = mods.iter().map(|(n, _)| (n.clone(), why.clone())).collect();
        }
    }
    if !now.made && joined(g).is_dir() {
        fs::remove_dir_all(joined(g))?;
    }
    fs::write(own(g).join("joined.json"), serde_json::to_string(&now)?)?;
    Ok(now.made)
}

fn join_files(g: &Game, mods: &[(String, PathBuf)], state: &mut Joined) -> Result<Option<Vec<u8>>> {
    if mods.is_empty() {
        return Ok(None);
    }
    let base = fs::read(at(g, REGULATION)).map_err(anyhow::Error::from).and_then(|b| Regulation::read(&b));
    let base = base.with_context(|| tr!("the game's own regulation.bin can't be read", "não dá para ler o regulation.bin do próprio jogo"))?;
    let (mut names, mut good, mut old) = (Vec::new(), Vec::new(), Vec::new());
    for (name, p) in mods {
        match fs::read(p).map_err(anyhow::Error::from).and_then(|b| Regulation::read(&b)) {
            Ok(r) if r.version == base.version => {
                names.push(name.clone());
                good.push(r);
            }
            Ok(r) => old.push((name, tr!("they are for version {} of the game, and yours is {}", "elas são da versão {} do jogo, e a sua é a {}", regulation::version_text(r.version), regulation::version_text(base.version)))),
            Err(e) => old.push((name, format!("{e:#}"))),
        }
    }
    let alone = good.is_empty();
    state.problems.extend(old.iter().map(|(n, why)| {
        let text = if alone {
            tr!("its tables (regulation.bin) may not work: {why}. Look for a newer version of the mod", "as tabelas dele (regulation.bin) podem não funcionar: {why}. Procure uma versão mais nova do mod")
        } else {
            tr!("its tables (regulation.bin) stay out: {why}. Look for a newer version of the mod", "as tabelas dele (regulation.bin) ficam de fora: {why}. Procure uma versão mais nova do mod")
        };
        (n.to_string(), text)
    }));
    // One file, or files that can't be joined: the game gets the one that wins, as it is.
    if mods.len() < 2 || alone {
        return Ok(None);
    }
    let m = regulation::merge(&base, &good)?;
    for (i, table, why) in &m.out {
        state.problems.push((names[*i].clone(), tr!("its table {table} stays out: {why}", "a tabela {table} dele fica de fora: {why}")));
    }
    let mut pairs: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    for c in &m.clashes {
        let place = match (c.row, c.field.as_str()) {
            (None, _) => c.table.clone(),
            (Some(r), "") => format!("{} {r}", c.table),
            (Some(r), f) => format!("{} {r} {f}", c.table),
        };
        pairs.entry((c.loses, c.wins)).or_default().push(place);
    }
    for ((loses, wins), places) in pairs {
        const SHOWN: usize = 3;
        let some = places[..places.len().min(SHOWN)].join(", ");
        let more = if places.len() > SHOWN { tr!(" and {} more", " e mais {}", places.len() - SHOWN) } else { String::new() };
        let winner = &names[wins];
        state.problems.push((names[loses].clone(), tr!("{winner} changes the same values and wins, for being higher in the order: {some}{more}", "{winner} muda os mesmos valores e ganha, por estar mais acima na ordem: {some}{more}")));
    }
    state.mods = names;
    Ok(Some(m.bytes))
}

/// Can the app join the tables of its mods?
pub fn joins(g: &Game) -> bool {
    id(g) == Some("eldenring") && starts(g)
}

/// Is this file joined with the ones of other mods, so that replacing it isn't a question?
pub fn is_joined(g: &Game, rel: &str) -> bool {
    rel.eq_ignore_ascii_case(TABLES) && id(g) == Some("eldenring") && !at(g, ENGINE).is_file() && !records::load(g.steam.appid).apart
}

/// The mods whose tables are joined, the one that wins first.
pub fn list(g: &Game) -> Vec<String> {
    if starts(g) { state(g).mods } else { Vec::new() }
}

/// What the user should know about the tables of the mods: name of the mod, and what is wrong.
pub fn problems(g: &Game) -> Vec<(String, String)> {
    if starts(g) { state(g).problems } else { Vec::new() }
}

/// The Steam that has the game, and the library where it is.
fn steam_of(g: &Game) -> Result<(PathBuf, PathBuf)> {
    let library = g.dir().ancestors().nth(3).context("not in a Steam library")?.to_path_buf();
    let same = |a: &Path| fs::canonicalize(a).ok() == fs::canonicalize(&library).ok();
    let has = |root: &PathBuf| {
        let text = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        let v = crate::vdf::parse(&text);
        same(root) || v.get("libraryfolders").is_some_and(|l| l.entries().iter().any(|(_, l)| l.str("path").is_some_and(|p| same(Path::new(p)))))
    };
    Ok((steam::steam_roots().into_iter().find(has).context("not in a Steam library")?, library))
}

/// me3 takes the first Windows folder of the game that it finds in the libraries. One that was left behind when the
/// game was moved to another disk has other saves.
fn check_prefix(g: &Game, library: &Path) -> Result<()> {
    let rel = format!("steamapps/compatdata/{}", g.steam.appid);
    let first = steam::libraries().into_iter().map(|l| l.join(&rel)).find(|p| p.is_dir());
    if let Some(p) = first.filter(|p| fs::canonicalize(p).ok() != fs::canonicalize(library.join(&rel)).ok()) {
        bail!("{}", tr!("me3 would open the game with an old Windows folder, left in {}: move it to another place", "o me3 abriria o jogo com uma pasta antiga do Windows, que ficou em {}: mova ela para outro lugar", p.display()));
    }
    Ok(())
}

fn steam_is_open() -> bool {
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "steam"))
}

/// Starts the game with the mods. `None`: they don't need me3, or it isn't here.
pub fn start(g: &Game) -> Result<Option<Child>> {
    let Some(id) = id(g).filter(|_| starts(g)) else { return Ok(None) };
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("{} is already open", "{} já está aberto", g.steam.name));
    }
    if !steam_is_open() {
        bail!("{}", tr!("open Steam first: me3 starts the game, which needs Steam open", "abra a Steam antes: quem inicia o jogo é o me3, e o jogo precisa da Steam aberta"));
    }
    let (root, library) = steam_of(g)?;
    check_prefix(g, &library)?;
    let said = own(g).join("last-run.txt");
    let mut c = Command::new(program().join("bin/me3"));
    c.args(["--crash-reporting", "false", "--windows-binaries-dir"]).arg(program().join("bin/win64"));
    c.arg("--steam-dir").arg(root).args(["launch", "--game", id, "--profile"]).arg(profile(g));
    c.current_dir(own(g)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(fs::File::create(&said)?);
    let mut child = c.spawn().context(NAME)?;
    // What it can't do it says at once.
    let asked = Instant::now();
    while asked.elapsed() < Duration::from_secs(4) && !crate::proton::running(&g.steam) {
        if let Some(s) = child.try_wait()? {
            if s.success() {
                break;
            }
            let said = fs::read_to_string(&said).unwrap_or_default();
            crate::log::line(&format!("me3, {s}: {said}"));
            bail!("{}", tr!("me3 couldn't start the game: {}", "o me3 não conseguiu iniciar o jogo: {}", reason(&said)));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(Some(child))
}

/// The error in what me3 printed, without the colors and the title of the terminal.
fn reason(said: &str) -> String {
    let mut text = String::new();
    let mut rest = said;
    while let Some((before, after)) = rest.split_once('\u{1b}') {
        text += before;
        let title = after.starts_with(']');
        rest = after.find(|c: char| if title { c == '\u{7}' } else { c.is_ascii_alphabetic() }).map_or("", |i| &after[i + 1..]);
    }
    text += rest;
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty()).rev();
    let error = lines.clone().find(|l| l.starts_with("ERROR")).or(lines.next()).unwrap_or("?");
    error.split_once("error=").map_or(error, |(_, e)| e).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_reason_in_what_it_prints() {
        let said = "\u{1b}[32m INFO\u{1b}[0m \u{1b}[1mlaunch\u{1b}[0m resolved game\n\u{1b}[31mERROR\u{1b}[0m \u{1b}[1mlaunch\u{1b}[0m: \u{1b}[3merror\u{1b}[0m\u{1b}[2m=\u{1b}[0mFailed parsing VDF file.\n\u{1b}]0;me3 - lin-mods\u{7}";
        assert_eq!(reason(said), "Failed parsing VDF file.");
        assert_eq!(reason("only this\n"), "only this");
        assert_eq!(reason(""), "?");
    }
}
