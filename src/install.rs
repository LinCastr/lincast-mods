//! Installs a mod from an archive (.zip natively; .7z/.rar through 7z or bsdtar).

use crate::deploy::{DISABLED, Deploy, Names, USER, exists};
use crate::defs::GameDef;
use crate::fomod::{self, Choices};
use crate::games::{Game, Loader};
use crate::records::{self, NexusSource, Record, TsSource};
use anyhow::{Context, Result, bail};
use std::fs;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Temporary folder removed when it goes out of scope.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Result<Self> {
        Self::within(&std::env::temp_dir())
    }

    /// In a folder of a real disk, for what may not fit in /tmp.
    pub fn within(base: &Path) -> Result<Self> {
        let pid = std::process::id();
        for n in 0..1000u32 {
            let p = base.join(format!("lin-mods-{pid}-{n}"));
            if fs::create_dir(&p).is_ok() {
                return Ok(TempDir(p));
            }
        }
        bail!("{}", tr!("couldn't create a temporary folder in {}", "não consegui criar pasta temporária em {}", base.display()))
    }

    /// For what comes out of an archive. /tmp is in memory on most systems, and a big mod doesn't fit there.
    fn for_archive(archive: &Path, inside: Option<&[Entry]>) -> Result<Self> {
        // Without a list, a guess: mods rarely shrink more than this.
        let need = inside.map_or_else(|| archive.metadata().map_or(0, |m| m.len() * 5), |l| l.iter().map(|e| e.size).sum());
        let tmp = std::env::temp_dir();
        let disks = [crate::downloads::dir(), records::data_dir()];
        disks.iter().for_each(|d| sweep(d));
        let free = |p: &Path| free_space(p).unwrap_or(u64::MAX);
        if let Some(at) = roomy(need, (&tmp, free(&tmp)), &disks.each_ref().map(|d| (d.as_path(), free(d)))) {
            fs::create_dir_all(at)?;
            return Self::within(at);
        }
        if inside.is_none() {
            return Self::within(&tmp);
        }
        let gb = |n: u64| format!("{:.1} GB", n as f64 / 1e9);
        bail!("{}", tr!("it takes {} once extracted, and {} has {} free", "ele ocupa {} depois de extraído, e {} tem {} livres", gb(need), disks[0].display(), gb(free(&disks[0]))))
    }
}

/// Where that many bytes fit: in /tmp only if half of it stays free, since games use that memory too.
fn roomy<'a>(need: u64, tmp: (&'a Path, u64), disks: &[(&'a Path, u64)]) -> Option<&'a Path> {
    if need <= tmp.1 / 2 {
        return Some(tmp.0);
    }
    // The mod is copied to the game afterwards, often on the same disk.
    disks.iter().find(|(_, free)| need.saturating_add(need / 10) <= *free).map(|(p, _)| *p)
}

/// Free bytes on the disk of a path that may not exist yet.
fn free_space(p: &Path) -> Option<u64> {
    let there = p.ancestors().find(|a| a.exists())?;
    let c = std::ffi::CString::new(there.as_os_str().as_encoded_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a valid C string, and a buffer that is only read when the call filled it in.
    let s = unsafe { (libc::statvfs(c.as_ptr(), s.as_mut_ptr()) == 0).then(|| s.assume_init())? };
    Some(s.f_bavail as u64 * s.f_frsize as u64)
}

/// Deletes the temporary folders that a crash left on a disk: /tmp empties itself, the others don't.
fn sweep(base: &Path) {
    for e in fs::read_dir(base).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let pid = name.strip_prefix("lin-mods-").and_then(|r| r.split_once('-')).filter(|(_, n)| n.parse::<u32>().is_ok()).and_then(|(p, _)| p.parse::<u32>().ok());
        if e.file_type().is_ok_and(|t| t.is_dir()) && pid.is_some_and(|p| !Path::new(&format!("/proc/{p}")).exists()) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// A file of an archive that wasn't extracted yet.
struct Entry {
    path: String,
    size: u64,
}

/// What is in an archive, when something here can tell.
fn listing(archive: &Path) -> Option<Vec<Entry>> {
    if archive.is_dir() {
        let mut files = Vec::new();
        walk(archive, &mut files);
        return Some(files.iter().map(|f| Entry { path: text(f.strip_prefix(archive).unwrap_or(f)), size: f.metadata().map_or(0, |m| m.len()) }).collect());
    }
    if is_zip(archive) {
        let mut zip = zip::ZipArchive::new(fs::File::open(archive).ok()?).ok()?;
        return (0..zip.len()).map(|i| zip.by_index_raw(i).ok().map(|e| Entry { path: e.name().into(), size: e.size() })).collect();
    }
    let run = |cmd: &str, args: &[&str]| Command::new(cmd).args(args).arg(archive).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    if have("7z") {
        return Some(seven_zip_list(&run("7z", &["l", "-slt"])?));
    }
    // Like `ls -l`: rights, links, owner, group, size, three words of date, name.
    let out = run("bsdtar", &["-tvf"])?;
    let line = |l: &str| Some(Entry { size: l.split_whitespace().nth(4)?.parse().ok()?, path: l.split_whitespace().skip(8).collect::<Vec<_>>().join(" ") });
    Some(out.lines().filter_map(line).collect())
}

/// `7z l -slt`: after a line of dashes, a block of "Key = value" for each file.
fn seven_zip_list(out: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for l in out.lines().skip_while(|l| !l.starts_with("----------")) {
        match l.split_once(" = ") {
            Some(("Path", p)) => all.push(Entry { path: p.replace('\\', "/"), size: 0 }),
            Some(("Size", n)) => all.iter_mut().last().into_iter().for_each(|e| e.size = n.trim().parse().unwrap_or(0)),
            _ => {}
        }
    }
    all
}

/// The text of one file of an archive, without extracting the others.
fn read_one(archive: &Path, path: &str) -> Option<String> {
    let bytes = if archive.is_dir() {
        fs::read(archive.join(path)).ok()?
    } else if is_zip(archive) {
        let mut zip = zip::ZipArchive::new(fs::File::open(archive).ok()?).ok()?;
        let mut out = Vec::new();
        zip.by_name(path).ok()?.read_to_end(&mut out).ok()?;
        out
    } else if have("7z") {
        Command::new("7z").args(["e", "-so"]).arg(archive).arg(path).output().ok()?.stdout
    } else {
        Command::new("bsdtar").arg("-xOf").arg(archive).arg(path).output().ok()?.stdout
    };
    Some(String::from_utf8_lossy(&bytes).to_string())
}

/// The mods for Reloaded-II in an archive.
fn for_reloaded(archive: &Path, inside: &[Entry]) -> Vec<crate::reloaded::Config> {
    let configs = inside.iter().filter(|e| e.path.matches('/').count() <= 2 && e.path.rsplit('/').next() == Some("ModConfig.json"));
    configs.take(20).filter_map(|e| crate::reloaded::config(&read_one(archive, &e.path)?)).collect()
}

fn is_zip(archive: &Path) -> bool {
    archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("dazip"))
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn extract_zip(archive: &Path, dest: &Path) -> Result<()> {
    let file = fs::File::open(archive).with_context(|| tr!("opening {}", "abrindo {}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(file).context(tr!("the file is not a valid .zip", "o arquivo não é um .zip válido"))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        // enclosed_name rejects paths that leave the folder (../, absolute).
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut f = fs::File::create(&out)?;
        std::io::copy(&mut entry, &mut f)?;
    }
    Ok(())
}

pub fn have(cmd: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {cmd} >/dev/null 2>&1")])
        .status()
        .is_ok_and(|s| s.success())
}

fn extract_external(archive: &Path, dest: &Path) -> Result<()> {
    let out = if have("7z") {
        Command::new("7z").arg("x").arg("-y").arg(format!("-o{}", dest.display())).arg(archive).output()?
    } else if have("bsdtar") {
        Command::new("bsdtar").arg("-xf").arg(archive).arg("-C").arg(dest).output()?
    } else {
        bail!("{}", tr!("to open .7z/.rar files, install the 7zip (or libarchive) package", "para abrir .7z/.rar instale o pacote 7zip (ou libarchive)"));
    };
    if !out.status.success() {
        let said = format!("{}\n{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
        crate::log::line(&format!("extracting {}, {}: {}", archive.display(), out.status, said.trim()));
        bail!("{}", tr!("couldn't extract it: {}", "falha ao extrair: {}", why_not(&said)));
    }
    Ok(())
}

/// The reason an extractor gave, from everything it printed.
fn why_not(said: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|w| said.to_lowercase().contains(w));
    if has(&["no space left", "not enough space", "disk full"]) {
        return tr!("the disk is full", "o disco está cheio");
    }
    if has(&["wrong password", "encrypted", "passphrase"]) {
        return tr!("it has a password", "ele tem senha");
    }
    if has(&["data error", "crc failed", "unexpected end", "headers error", "can not open the file as", "cannot open the file as", "truncated"]) {
        return tr!("the file is damaged or incomplete: download it again", "o arquivo está danificado ou incompleto: baixe de novo");
    }
    let line = said.lines().map(str::trim).find(|l| l.to_lowercase().contains("error") && l.len() > 8);
    line.or(said.lines().map(str::trim).find(|l| !l.is_empty())).unwrap_or("?").to_string()
}

pub fn extract(archive: &Path, dest: &Path) -> Result<()> {
    let ext = archive
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if archive.is_dir() {
        let mut files = Vec::new();
        walk(archive, &mut files);
        for f in files {
            let to = dest.join(f.strip_prefix(archive)?);
            fs::create_dir_all(to.parent().unwrap_or(dest))?;
            fs::copy(&f, &to)?;
        }
        Ok(())
    } else if ext == "zip" || ext == "dazip" {
        extract_zip(archive, dest)
    } else {
        extract_external(archive, dest)
    }
}

/// Something in an archive that is only to read or to look at. What a mod shows with pictures
/// (menus, icons) is never loose at its top.
fn is_leaflet(p: &Path) -> bool {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    is_doc(&name_of(p)) || matches!(ext.as_str(), "html" | "htm" | "rtf" | "doc" | "docx" | "pdf" | "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp")
}

/// An archive whose only content is another one (old .fomod files, or a mod zipped twice): the
/// inner one, extracted.
fn unwrap(dir: TempDir) -> Result<TempDir> {
    let mut files = Vec::new();
    walk(&dir.0, &mut files);
    files.retain(|f| !is_leaflet(f));
    let [inner] = files.as_slice() else { return Ok(dir) };
    if !inner.extension().is_some_and(|e| ["zip", "7z", "rar", "fomod"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
        return Ok(dir);
    }
    let out = TempDir::for_archive(inner, listing(inner).as_deref())?;
    extract(inner, &out.0)?;
    Ok(out)
}

/// Dragon Age: Origins' add-ins, which are archives, extracted where they are.
fn open_dazips(dir: &Path) -> Result<()> {
    let mut files = Vec::new();
    walk(dir, &mut files);
    for f in files.iter().filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("dazip"))) {
        extract(f, &f.with_extension(""))?;
        fs::remove_file(f)?;
    }
    Ok(())
}

/// Regular files under `dir`. Symlinks and special files are skipped: bsdtar extracts
/// them from .rar/.7z, and following one would copy files from outside the archive
/// (a link to ~/.ssh) or block forever (a FIFO).
pub fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(t) = e.file_type() else { continue };
        // What macOS and Windows leave in the archives made there.
        if ["__MACOSX", ".DS_Store", "Thumbs.db", "desktop.ini"].iter().any(|n| e.file_name().eq_ignore_ascii_case(n)) {
            continue;
        }
        if t.is_dir() {
            walk(&e.path(), out);
        } else if t.is_file() {
            out.push(e.path());
        }
    }
}

/// The user's answers for an install that can stop to ask.
#[derive(Debug, Clone, Default)]
pub struct How {
    /// Go ahead when it replaces files of other mods.
    pub replace: bool,
    /// Options of the mod's installer (FOMOD).
    pub choices: Option<Choices>,
    /// Another version of the same mod: what only the installed one has goes away.
    pub fresh: bool,
    /// Download what the mod needs to load (Reloaded-II).
    pub get: bool,
}

/// Is this file (relative to the mods folder) in the game? For the conditions of installers.
pub fn has_file(game: &Game, rel: &str) -> bool {
    let dir = game.mods_dir();
    exists(&dir.join(Names::new(&dir).fit(Path::new(rel))))
}

/// The install would replace files that belong to other mods. Nothing was written.
#[derive(Debug)]
pub struct Conflict {
    /// (file in the game folder, name of the mod that owns it)
    pub files: Vec<(String, String)>,
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let list: Vec<String> = self.files.iter().map(|(file, owner)| format!("{file} ({owner})")).collect();
        write!(f, "{}", tr!("it would replace files of other mods: {}", "ele substituiria arquivos de outros mods: {}", list.join(", ")))
    }
}

impl std::error::Error for Conflict {}

/// What an archive puts in the game folder. Paths are relative to it, always at the
/// "enabled" location.
#[derive(Default)]
struct Plan {
    /// Whole folders: the new version replaces the old one.
    units: Vec<(PathBuf, PathBuf)>,
    files: Vec<(PathBuf, PathBuf)>,
    /// Settings: copied only when missing.
    configs: Vec<(PathBuf, PathBuf)>,
    /// Folder that holds loose files and is recorded instead of them.
    group: Option<PathBuf>,
    /// Files that the app couldn't tell where to put.
    left: Vec<PathBuf>,
    /// Are the configs part of the mod (removed with it)?
    own_configs: bool,
}

fn text(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

pub fn same_content(a: &Path, b: &Path) -> bool {
    let len = |p| fs::metadata(p).map(|m| m.len()).ok();
    len(a) == len(b) && fs::read(a).ok() == fs::read(b).ok()
}

/// Writes the plan to the game folder and records it. On any error the folder goes back to
/// how it was. Without `replace`, stops with a `Conflict` before writing over another mod.
fn place(game: &Game, mut plan: Plan, mut rec: Record, replace: bool, fresh: bool) -> Result<Record> {
    let appid = game.steam.appid;
    let _lock = records::lock(appid)?;
    let mut recs = records::load(appid);
    let dir = game.dir().to_path_buf();
    let off = dir.join(DISABLED);
    let mut tx = Deploy::new(&dir);
    let to_user = |d: &GameDef| d.user.is_some() && plan.files.iter().any(|(_, to)| to.starts_with(USER));
    if game.def.is_some_and(to_user) && game.loader == Loader::Files {
        // The game reads its settings from there even when it hasn't written any yet.
        if game.def.is_some_and(|d| d.configs.is_some())
            && let (Some(windows), Some(to)) = (crate::plugins::user_dir(game).filter(|d| d.is_dir()), game.user_dir())
            && to.starts_with(&windows)
        {
            tx.mkdirs(&to)?;
        }
        let to = game.user_dir().filter(|d| d.is_dir());
        let to = to.with_context(|| tr!("open {} once so it creates its folder, then try again", "abra {} uma vez para ele criar a pasta dele e tente de novo", game.steam.name))?;
        let at = dir.join(USER);
        if fs::read_link(&at).ok().as_ref() != Some(&to) {
            tx.link(&to, &at)?;
        }
    }

    // Spell every path like the folder does, enabled or disabled.
    let (mut names, mut off_names) = (Names::new(&dir), Names::new(&off));
    let mut fit = |p: &mut PathBuf| {
        *p = names.fit(p);
        if !exists(&dir.join(&*p)) {
            let o = off_names.fit(p);
            if exists(&off.join(&o)) {
                *p = o;
            }
        }
    };
    plan.group.iter_mut().for_each(&mut fit);
    plan.units.iter_mut().chain(&mut plan.files).chain(&mut plan.configs).for_each(|(_, rel)| fit(rel));

    let grouped = |rel: &Path| plan.group.as_ref().is_some_and(|g| rel.starts_with(g));
    let mut files: Vec<String> = plan.group.iter().map(|g| text(g)).collect();
    files.extend(plan.units.iter().map(|(_, rel)| text(rel)));
    files.extend(plan.files.iter().filter(|(_, rel)| !grouped(rel)).map(|(_, rel)| text(rel)));
    let configs: Vec<String> = plan.configs.iter().filter(|_| plan.own_configs).map(|(_, rel)| text(rel)).collect();
    rec.files = files.iter().chain(&configs).cloned().collect();
    let me = recs.same_mod(&rec);
    let is_files = game.loader == Loader::Files;
    if is_files {
        // The name identifies the mod in the list.
        let taken = |n: &str| recs.mods.iter().enumerate().any(|(i, r)| Some(i) != me && r.name == n);
        if taken(&rec.name) {
            let n = (2..).find(|n| !taken(&format!("{} ({n})", rec.name))).unwrap_or(2);
            rec.name = format!("{} ({n})", rec.name);
        }
    }
    // Where a path is now: with its mod's folder in `.lin-mods-disabled` when that is disabled.
    let at = |root: &Path, rel: &Path| if !exists(&dir.join(root)) && exists(&off.join(root)) { off.join(rel) } else { dir.join(rel) };
    let root_of = |recs: &records::Records, rel: &Path| match (&plan.group, recs.owner(&text(rel))) {
        (Some(g), _) if rel.starts_with(g) => g.clone(),
        (_, Some(i)) => recs.mods[i].files.iter().find(|f| records::is_inside(&text(rel), f)).map(PathBuf::from).unwrap_or_else(|| rel.to_path_buf()),
        _ => rel.to_path_buf(),
    };

    if !replace {
        let taken: Vec<(String, String)> = plan
            .files
            .iter()
            .filter(|(src, rel)| !records::is_shared_dir(&text(rel)) && !crate::me3::is_joined(game, &text(rel)) && !same_content(src, &at(&root_of(&recs, rel), rel)))
            // Already covered by another mod: only our kept copy is updated.
            .filter(|(_, rel)| !me.is_some_and(|i| recs.mods[i].replaced.contains_key(&text(rel)) || recs.mods[i].hidden.contains_key(&text(rel))))
            .filter_map(|(_, rel)| {
                let i = recs.owner(&text(rel)).filter(|i| Some(*i) != me)?;
                exists(&at(&root_of(&recs, rel), rel)).then(|| (text(rel), recs.mods[i].name.clone()))
            })
            .collect();
        if !taken.is_empty() {
            return Err(Conflict { files: taken }.into());
        }
    }

    let mut gone: Vec<PathBuf> = Vec::new();
    if let Some(i) = me.filter(|i| recs.mods[*i].off.is_some()) {
        crate::mods::switch(&dir, &mut recs, &mut tx, i, true)?;
    }
    for (src, rel) in &plan.units {
        let dst = at(rel, rel);
        let old = if exists(&dst) { Some(tx.set_aside(&dst)?) } else { None };
        tx.copy_tree(src, &dst)?;
        // Files that the user turned off stay off.
        let unit = text(rel);
        let hidden = me.map(|i| recs.mods[i].hidden.clone()).unwrap_or_default();
        for (f, kept) in hidden.iter().filter(|(f, k)| records::is_inside(f, &unit) && records::is_safe(f) && records::is_safe(k)) {
            let new = dst.join(&f[unit.len() + 1..]);
            if exists(&new) {
                tx.move_to(&new, &dir.join(kept))?;
            }
        }
        let Some(old) = old else { continue };
        // The user's settings stay.
        let mut files = Vec::new();
        walk(&old, &mut files);
        for f in files.iter().filter(|f| f.file_name().is_some_and(|n| n == "config.json")) {
            tx.copy(f, &dst.join(f.strip_prefix(&old)?))?;
        }
        // So do files that another mod replaced in here: the new version of those is kept.
        let covered = me.map(|i| recs.mods[i].replaced.clone()).unwrap_or_default();
        for (f, kept) in covered.iter().filter(|(f, k)| records::is_inside(f, &unit) && records::is_safe(f) && records::is_safe(k)) {
            let inner = &f[unit.len() + 1..];
            if exists(&dst.join(inner)) {
                tx.move_to(&dst.join(inner), &dir.join(kept))?;
            }
            if exists(&old.join(inner)) {
                tx.copy(&old.join(inner), &dst.join(inner))?;
            }
        }
    }
    for (src, rel) in &plan.files {
        let name = text(rel);
        // Another mod replaced this file of ours: ours is updated where it is kept.
        // So is one that the user turned off.
        if let Some(kept) = me.and_then(|i| recs.mods[i].replaced.get(&name).or(recs.mods[i].hidden.get(&name))).filter(|k| records::is_safe(k)) {
            tx.copy(src, &dir.join(kept))?;
            continue;
        }
        let dst = at(&root_of(&recs, rel), rel);
        if exists(&dst) {
            if let Some(i) = recs.owner(&name).filter(|i| Some(*i) != me) {
                let kept = recs.keep_path(&name);
                tx.move_to(&dst, &dir.join(&kept))?;
                recs.mods[i].replaced.insert(name, kept);
            } else if is_files && recs.owner(&name).is_none() {
                // The game's own file, or one put there by hand.
                let kept = recs.keep_path(&name);
                tx.move_to(&dst, &dir.join(&kept))?;
                recs.originals.insert(name, kept);
            } else if !is_files && rel.file_name().is_some_and(|n| n == "config.json") {
                continue;
            }
        }
        tx.copy(src, &dst)?;
    }
    rec.files = files;
    for (src, rel) in &plan.configs {
        let name = text(rel);
        let missing = !exists(&dir.join(rel)) && !exists(&off.join(rel));
        if missing {
            tx.copy(src, &dir.join(rel))?;
        }
        // A config that was already there is recorded only if it came with this mod before.
        if plan.own_configs && (missing || me.is_some_and(|i| recs.mods[i].files.contains(&name))) {
            rec.files.push(name);
        }
    }
    if let Some(i) = me.filter(|_| fresh) {
        // Settings the mod wrote stay.
        let stale = |f: &str| !is_config(Path::new(f)) && !Path::new(f).extension().is_some_and(is_setting);
        for f in recs.mods[i].files.clone() {
            let shared = records::is_shared_dir(&f) || recs.mods.iter().enumerate().any(|(j, r)| j != i && r.files.iter().any(|x| *x == f && !r.replaced.contains_key(x) || records::is_inside(x, &f)));
            if rec.files.contains(&f) || !records::is_safe(&f) || shared && !recs.mods[i].replaced.contains_key(&f) && !recs.mods[i].hidden.contains_key(&f) || !stale(&f) {
                continue;
            }
            recs.mods[i].files.retain(|x| *x != f);
            if let Some(kept) = recs.mods[i].replaced.remove(&f).or(recs.mods[i].hidden.remove(&f)) {
                if records::is_safe(&kept) && exists(&dir.join(&kept)) {
                    tx.set_aside(&dir.join(kept))?;
                }
                continue;
            }
            let now = at(Path::new(&f), Path::new(&f));
            if exists(&now) {
                tx.set_aside(&now)?;
            }
            if now.starts_with(&off) {
                continue;
            }
            if let Some(kept) = recs.take_kept(&f).filter(|k| exists(&dir.join(k))) {
                tx.move_to(&dir.join(kept), &dir.join(&f))?;
            }
            gone.push(dir.join(f));
        }
        if let Some(g) = &plan.group {
            let mut old = Vec::new();
            let root = at(g, g);
            walk(&root, &mut old);
            for p in old {
                let rel = g.join(p.strip_prefix(&root)?);
                let name = text(&rel);
                let other = recs.owner(&name).is_some_and(|j| j != i);
                if !other && stale(&name) && !plan.files.iter().any(|(_, r)| *r == rel) {
                    tx.set_aside(&p)?;
                    gone.push(p);
                }
            }
        }
    }
    recs.put(rec.clone());
    records::save(appid, &recs)?;
    tx.commit();
    if fresh {
        gone.iter().for_each(|p| crate::mods::prune(&dir, p));
        crate::mods::remove_empty(&dir.join(crate::deploy::KEPT));
    }
    Ok(rec)
}

fn is_doc(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".md") || n.ends_with(".txt") || n.ends_with(".url") || n == "license" || n == "readme"
}

/// SMAPI: each folder with a manifest.json is a mod. If several mods share a parent
/// folder (e.g. "Ridgeside Village/[CP] ..., [CC] ..."), installs the whole parent.
fn plan_smapi(game: &Game, root: &Path, stem: &str) -> Result<Plan> {
    let mut files = Vec::new();
    walk(root, &mut files);
    let mut mdirs: Vec<PathBuf> = files
        .iter()
        .filter(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case("manifest.json")))
        .filter_map(|f| f.parent().map(Path::to_path_buf))
        .collect();
    if mdirs.is_empty() {
        bail!("{}", tr!("no manifest.json found: this doesn't look like a SMAPI mod", "não achei manifest.json: isto não parece um mod do SMAPI"));
    }
    // Only the top folders (a mod inside a mod is part of the outer one).
    mdirs.sort();
    let mut tops: Vec<PathBuf> = Vec::new();
    for d in mdirs {
        if !tops.iter().any(|t| d.starts_with(t)) {
            tops.push(d);
        }
    }
    // Common ancestor.
    let mut common = tops[0].clone();
    for t in &tops[1..] {
        while !t.starts_with(&common) {
            common.pop();
        }
    }
    let units: Vec<(PathBuf, String)> = if common == root {
        if tops.len() == 1 {
            // manifest.json at the archive root: the folder takes the archive's name.
            vec![(root.to_path_buf(), stem.to_string())]
        } else {
            tops.iter().map(|t| (t.clone(), name_of(t))).collect()
        }
    } else if tops.len() == 1 || name_of(&common).eq_ignore_ascii_case("Mods") {
        tops.iter().map(|t| (t.clone(), name_of(t))).collect()
    } else {
        vec![(common.clone(), name_of(&common))]
    };

    let mut plan = Plan::default();
    for (src, name) in units {
        if !is_plain_name(&name) {
            bail!("{}", tr!("invalid mod folder name: {name}", "nome de pasta de mod inválido: {name}"));
        }
        plan.units.push((src, Path::new(game.mods_rel()).join(name)));
    }
    Ok(plan)
}

/// A single path component that stays inside its parent: not empty, ".", ".." or
/// anything with a slash.
pub fn is_plain_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && n != "." && n != ".." && !n.contains('/') && n == name
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Settings the user may have edited: everything in BepInEx/config, and the setting files
/// (not images or other assets) in MelonLoader's UserData.
fn is_config(rel: &Path) -> bool {
    rel.starts_with("BepInEx/config") || (rel.starts_with("UserData") && rel.extension().is_some_and(is_setting))
}

pub fn is_setting(ext: &std::ffi::OsStr) -> bool {
    ["cfg", "ini", "json", "toml", "txt", "xml", "yaml", "yml"].contains(&ext.to_string_lossy().to_lowercase().as_str())
}

/// MelonLoader/BepInEx: folders with a known name go to their place; a loose DLL goes
/// to the mods folder.
fn plan_unity(game: &Game, root: &Path, stem: &str) -> Result<Plan> {
    let mut files = Vec::new();
    walk(root, &mut files);
    const IN_BEPINEX: &[&str] = &["plugins", "patchers", "config", "core", "monomod"];
    let known: &[&str] = match game.loader {
        Loader::MelonLoader => &["Mods", "Plugins", "UserLibs", "UserData", "MelonLoader"],
        _ => &["BepInEx", "plugins", "patchers", "config", "core"],
    };
    // The loader's own spelling, whatever the archive's.
    let spelled = |names: &[&'static str], c: &str| names.iter().find(|k| k.eq_ignore_ascii_case(c)).copied();
    let mods_dir = Path::new(game.mods_rel());
    let mut plan = Plan { own_configs: true, ..Plan::default() };
    let mut loose: Vec<PathBuf> = Vec::new();
    for f in &files {
        let rel = f.strip_prefix(root).unwrap();
        let comps: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
        let hit = comps[..comps.len() - 1].iter().enumerate().find_map(|(i, c)| spelled(known, c).map(|k| (i, k)));
        let Some((i, name)) = hit else {
            loose.push(f.clone());
            continue;
        };
        let mut dst = PathBuf::new();
        let mut rest = &comps[i + 1..];
        if game.loader == Loader::BepInEx {
            dst.push("BepInEx");
        }
        if name != "BepInEx" {
            dst.push(name);
        } else if rest.len() > 1
            && let Some(sub) = spelled(IN_BEPINEX, &rest[0])
        {
            dst.push(sub);
            rest = &rest[1..];
        }
        dst.extend(rest);
        if is_config(&dst) { &mut plan.configs } else { &mut plan.files }.push((f.clone(), dst));
    }
    let is_dll = |f: &Path| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"));
    if game.loader == Loader::MelonLoader {
        for f in loose.iter().filter(|f| is_dll(f)) {
            plan.files.push((f.clone(), mods_dir.join(f.file_name().unwrap())));
        }
    } else if loose.iter().any(|f| is_dll(f)) {
        // Loose BepInEx mod: everything in its own folder under plugins/, a single unit in
        // the record.
        let unit = mods_dir.join(stem);
        for f in loose.iter().filter(|f| !f.file_name().is_some_and(|n| is_doc(&n.to_string_lossy()))) {
            plan.files.push((f.clone(), unit.join(f.strip_prefix(root).unwrap())));
        }
        plan.group = Some(unit);
    }
    if plan.files.is_empty() && plan.configs.is_empty() {
        bail!("{}", tr!("nothing to install found (no DLL or {} folder)", "não achei nada para instalar (nenhuma DLL nem pasta do {})", game.loader.label()));
    }
    Ok(plan)
}

/// The folders of the archive that are mods, by the `marker` and the `markers` of the game, and where each goes. One
/// inside another is part of it.
fn marked(def: &GameDef, files: &[PathBuf], stem: &str) -> Vec<(PathBuf, PathBuf)> {
    let mut found: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut add = |has: &str, versions: bool, to: &dyn Fn(&Path) -> PathBuf| {
        for f in files {
            let at = match has.strip_prefix("*.") {
                Some(ext) => f.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)).then(|| f.components().count() - 1),
                None => f.components().position(|c| c.as_os_str().eq_ignore_ascii_case(has)),
            };
            let Some(mut d) = at.map(|i| f.components().take(i).collect::<PathBuf>()) else { continue };
            if versions && is_version(&name_of(&d)) {
                d.pop();
            }
            if !found.iter().any(|(x, _)| *x == d) {
                let to = to(&d);
                found.push((d, to));
            }
        }
    };
    if let Some(m) = &def.marker {
        add(m, false, &|d| {
            let name = if d.as_os_str().is_empty() { format!("{}{}", def.prefix, stem.replace(' ', "")) } else { name_of(d) };
            let to = def.folders.iter().find(|(p, _)| name.to_lowercase().starts_with(&p.to_lowercase())).map_or(&def.mods, |(_, dir)| dir);
            Path::new(to).join(name)
        });
    }
    for m in &def.markers {
        add(&m.has, m.versions, &|d| Path::new(&m.to).join(if d.as_os_str().is_empty() { stem.to_string() } else { name_of(d) }));
    }
    let all: Vec<(PathBuf, PathBuf)> = found.clone();
    found.retain(|(d, _)| !all.iter().any(|(a, _)| a != d && d.starts_with(a)));
    for (d, to) in &mut found {
        let both = def.markers.iter().any(|m| m.all && to.parent() == Some(Path::new(&m.to)));
        if both && all.iter().any(|(a, t)| a != d && t == to) {
            to.set_file_name(d.iter().map(|c| c.to_string_lossy()).collect::<Vec<_>>().join(" - "));
        }
    }
    found
}

/// "42", "42.13" and "common": what a mod of Project Zomboid has for each version of the game.
fn is_version(name: &str) -> bool {
    name.eq_ignore_ascii_case("common") || name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Folders that are a mod whole, whatever they have inside. A mod folder of The Witcher 3 may
/// also have what it changes in the game's.
fn whole_mods(def: &GameDef, files: &[PathBuf]) -> Vec<PathBuf> {
    if def.prefix.is_empty() { marked(def, files, "").into_iter().map(|(d, _)| d).collect() } else { Vec::new() }
}

/// Settings that an Unreal game reads from the user's folder.
const UNREAL_CONFIGS: &[&str] = &["engine.ini", "game.ini", "gameusersettings.ini", "input.ini", "scalability.ini", "hardware.ini", "deviceprofiles.ini"];

/// Where a file goes by its extension alone.
fn loose(def: &GameDef, file: &Path, stem: &str) -> Option<PathBuf> {
    let name = name_of(file).to_lowercase();
    if let Some(dir) = def.configs.as_ref().filter(|_| UNREAL_CONFIGS.contains(&name.as_str())) {
        return Some(Path::new(dir).join(name_of(file)));
    }
    if def.patches && name.ends_with(".pak") {
        return Some(Path::new(crate::patches::PAKS).join(stem).join(name_of(file)));
    }
    // "partsbnd.dcx" says more than "dcx".
    let hit = def.loose.iter().filter(|(ext, _)| name.ends_with(&format!(".{}", ext.to_lowercase())));
    hit.max_by_key(|(ext, _)| ext.len()).map(|(_, dir)| Path::new(dir).join(name_of(file)))
}

/// Is this one of the things a mod has directly in the folder of mods?
fn is_inside(def: &GameDef, name: &str, deep: bool) -> bool {
    let name = name.to_lowercase();
    def.inside.iter().any(|i| match i.strip_prefix("*.") {
        Some(ext) => !deep && name.ends_with(&format!(".{}", ext.to_lowercase())),
        None => deep && name.eq_ignore_ascii_case(i),
    })
}

/// An archive with several folders that each fit over the game folder: the user has to choose.
fn variants(def: &GameDef, root: &Path, stem: &str) -> Option<fomod::Module> {
    let mut files = Vec::new();
    walk(root, &mut files);
    // Laid over the game folder or, in the games whose mods share a folder, over that one.
    let rels: Vec<PathBuf> = files.iter().filter_map(|f| Some(f.strip_prefix(root).ok()?.to_path_buf())).collect();
    let find = |hit: &dyn Fn(&str, bool) -> bool, to: &str| {
        let mut found: BTreeMap<PathBuf, BTreeMap<String, String>> = BTreeMap::new();
        for r in &rels {
            let comps: Vec<_> = r.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
            if let Some(i) = (0..comps.len()).find(|i| hit(&comps[*i], i + 1 < comps.len())) {
                let place = if to.is_empty() { comps[i].clone() } else { format!("{to}/{}", comps[i]) };
                found.entry(comps[..i].iter().collect()).or_default().insert(comps[i].clone(), place);
            }
        }
        // What is inside one of them belongs to it.
        let all: Vec<PathBuf> = found.keys().cloned().collect();
        found.retain(|d, _| !all.iter().any(|a| a != d && d.starts_with(a)));
        found
    };
    let mut found = find(&|name, deep| deep && def.roots.iter().any(|x| x.eq_ignore_ascii_case(name)), "");
    let whole = whole_mods(def, &rels);
    let marks = marked(def, &rels, stem);
    found.retain(|d, _| !whole.iter().any(|w| d.starts_with(w)));
    let mods = Path::new(&def.mods);
    if found.is_empty() && def.wrap {
        found = find(&|name, deep| is_inside(def, name, deep), "");
        for (dir, tops) in found.iter_mut().filter(|(d, _)| !d.as_os_str().is_empty()) {
            *tops = BTreeMap::from([(String::new(), text(&mods.join(name_of(dir))))]);
        }
    } else if found.is_empty() && marks.is_empty() && def.marker.is_none() {
        found = find(&|name, deep| is_inside(def, name, deep), &def.mods);
        // The rest of each folder goes along with what was recognised.
        for r in &rels {
            if let Some((dir, tops)) = found.iter_mut().find(|(d, _)| r.starts_with(d))
                && let Some(top) = r.strip_prefix(dir).ok().and_then(|r| r.components().next()).map(|c| c.as_os_str().to_string_lossy().to_string())
                && (r.strip_prefix(dir).is_ok_and(|r| r.components().count() > 1) || !is_leaflet(r))
            {
                tops.insert(top.clone(), text(&mods.join(&top)));
            }
        }
    } else if found.is_empty() {
        // The same mod folder more than once: versions of it.
        let places: Vec<String> = marks.iter().map(|(_, to)| text(to).to_lowercase()).collect();
        if (1..places.len()).any(|i| places[..i].contains(&places[i])) {
            found = marks.iter().map(|(d, to)| (d.clone(), BTreeMap::from([(String::new(), text(to))]))).collect();
        }
    }
    // Loose files in several folders: versions, or parts the player may not want.
    let has_place = |c: std::path::Component| {
        let c = c.as_os_str();
        let mut keys = def.beside.keys().map(|k| k.trim_end_matches('/')).chain(def.roots.iter().map(String::as_str)).chain(def.marker.as_deref());
        keys.any(|k: &str| c.eq_ignore_ascii_case(k)) || Path::new(c).extension().is_some_and(|e| e == "uplugin")
    };
    if found.is_empty() && marks.is_empty() && !rels.iter().any(|r| r.components().any(has_place)) {
        for r in &rels {
            if let Some(to) = loose(def, r, stem) {
                found.entry(r.parent().unwrap_or(Path::new("")).to_path_buf()).or_default().insert(name_of(r), text(&to));
            }
        }
        // What lies outside the folders goes with none of them.
        found.retain(|d, _| !d.as_os_str().is_empty());
    }
    if found.len() < 2 || found.contains_key(Path::new("")) {
        return None;
    }
    let folder = |(dir, tops): (PathBuf, BTreeMap<String, String>)| {
        // What Fluffy Mod Manager shows about each one.
        let ini = String::from_utf8_lossy(&fs::read(root.join(&dir).join("modinfo.ini")).unwrap_or_default()).to_string();
        let get = |key: &str| ini.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty());
        fomod::Folder {
            name: get("name").unwrap_or_else(|| text(&dir)),
            description: get("description").unwrap_or_default().replace("\\n", "\n"),
            image: get("screenshot").map(|s| text(&dir.join(s))).filter(|s| records::is_safe(s)),
            items: tops.into_iter().map(|(t, to)| (text(&dir.join(&t)), to)).collect(),
        }
    };
    Some(fomod::folders(stem, found.into_iter().map(folder).collect()))
}

/// Where the files of an archive go in Red Dead Redemption 2.
fn rdr2_layout(game: &Game, root: &Path, stem: &str) -> crate::rdr2::Layout {
    let mut files = Vec::new();
    walk(root, &mut files);
    files.sort();
    let files: Vec<PathBuf> = files.iter().filter_map(|f| Some(f.strip_prefix(root).ok()?.to_path_buf())).collect();
    if game.def.is_some_and(|d| d.addins.is_some()) {
        return crate::dragonage::layout(root, &files);
    }
    let there: Vec<String> = records::load(game.steam.appid).mods.into_iter().flat_map(|r| r.files).collect();
    crate::rdr2::layout(&files, stem, &there)
}

/// The question for an archive that has the same file of Red Dead Redemption 2 in versions.
fn rdr2_versions(game: &Game, root: &Path, stem: &str) -> Option<Result<fomod::Module>> {
    let Some(v) = crate::rdr2::versions(&rdr2_layout(game, root, stem).files) else {
        return Some(Err(anyhow::anyhow!("{}", tr!("this archive has too many versions of the same files: extract it and install the ones you want", "este arquivo tem versões demais dos mesmos arquivos: extraia e instale as que você quiser"))));
    };
    let items = |f: crate::rdr2::Files| f.into_iter().map(|(s, to)| (text(&s), text(&to))).collect::<Vec<_>>();
    let groups = v.groups.into_iter().map(|(top, o)| (text(&top), o.into_iter().map(|(n, f)| (n, items(f))).collect())).collect::<Vec<_>>();
    (!groups.is_empty()).then(|| Ok(fomod::versions(stem, items(v.always), groups)))
}

/// Saved games by extension: Elden Ring, Skyrim and Fallout 4, the older Fallouts and Oblivion.
const SAVES: &[&str] = &["sl2", "ess", "fos"];

/// Nothing in the archive could be placed: says why, when it is something known.
fn nothing_here(def: &GameDef, files: &[PathBuf]) -> anyhow::Error {
    let ext = |f: &Path| f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if files.iter().any(|f| name_of(f).eq_ignore_ascii_case("modimporter.exe")) {
        return anyhow::anyhow!("{}", tr!("Mod Importer isn't needed: the app does what it does", "o Mod Importer não é necessário: o app já faz o que ele faz"));
    }
    if let Some(tool) = files.iter().find_map(|f| crate::tools::known(&f.file_name()?.to_string_lossy())) {
        return anyhow::anyhow!("{}", tr!("{tool} is a program, not a mod: extract it to a folder of yours and add it in the Tools tab", "{tool} é um programa, não um mod: extraia numa pasta sua e adicione na aba Ferramentas"));
    }
    if files.iter().any(|f| SAVES.contains(&ext(f).as_str())) {
        return anyhow::anyhow!("{}", tr!("this is a saved game, not a mod: copy it to the game's folder of saves", "isto é um jogo salvo, não um mod: copie para a pasta de saves do jogo"));
    }
    if files.iter().any(|f| ext(f) == "omod") {
        return anyhow::anyhow!("{}", tr!("this is an .omod, which only Oblivion Mod Manager opens: look for another version on the mod's page", "isto é um .omod, que só o Oblivion Mod Manager abre: procure outra versão na página do mod"));
    }
    if let Some(exe) = files.iter().find(|f| ext(f) == "exe" && !name_of(f).to_lowercase().starts_with("unins")) {
        return anyhow::anyhow!("{}", tr!("{} is a program, not a mod: extract it to a folder of yours and add it in the Tools tab", "{} é um programa, não um mod: extraia numa pasta sua e adicione na aba Ferramentas", name_of(exe)));
    }
    if files.iter().any(|f| ["zip", "7z", "rar"].contains(&ext(f).as_str())) {
        return anyhow::anyhow!("{}", tr!("this archive only has other archives inside: extract it and install the ones you want", "este arquivo só tem outros arquivos compactados dentro: extraia e instale os que você quiser"));
    }
    anyhow::anyhow!("{}", tr!("nothing in this archive looks like a mod for {}", "nada neste arquivo parece um mod para {}", def.name))
}

/// Games without a loader: finds what the archive has that the game knows (see docs/games.md)
/// and lays it over the game folder. Every file is recorded.
fn plan_files(def: &GameDef, root: &Path, stem: &str) -> Result<Plan> {
    let mut files = Vec::new();
    walk(root, &mut files);
    let rel = |f: &Path| f.strip_prefix(root).unwrap_or(f).to_path_buf();
    files.retain(|f| !rel(f).components().any(|c| c.as_os_str().eq_ignore_ascii_case("fomod")));
    files.sort();
    let mods = Path::new(&def.mods);
    let mut plan = Plan::default();
    // "modinfo.ini" is for Fluffy Mod Manager, and every mod for the RE Engine has one.
    let top_doc = |r: &Path| r.components().count() == 1 && (is_leaflet(r) || r.as_os_str().eq_ignore_ascii_case("modinfo.ini"));
    // The folder closest to the top for which `hit` accepts a file's path inside it.
    let base = |hit: &dyn Fn(&Path) -> bool| {
        files
            .iter()
            .flat_map(|f| {
                let r = rel(f);
                r.ancestors().skip(1).filter(|a| hit(r.strip_prefix(a).unwrap_or(&r))).map(Path::to_path_buf).collect::<Vec<_>>()
            })
            .min_by_key(|a| a.components().count())
    };
    let rels: Vec<PathBuf> = files.iter().map(|f| rel(f)).collect();
    if crate::hades::is_for_hell2modding(def.nexus.as_deref(), &rels) {
        bail!("{}", tr!("this mod is for Hell2Modding, another mod loader, which the app doesn't install", "este mod é para o Hell2Modding, outro carregador de mods, que o app não instala"));
    }
    let whole = whole_mods(def, &rels);
    let first = |r: &Path| r.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default();
    // A script extender may come without a Data folder: its loader goes beside the game.
    let is_loader = |r: &Path| def.plugins.is_some_and(|k| r.as_os_str().eq_ignore_ascii_case(crate::bethesda::extender(k).loader));
    let is_root = |r: &Path| is_loader(r) || r.components().count() > 1 && def.roots.iter().any(|x| x.eq_ignore_ascii_case(&first(r)));
    let is_inside = |r: &Path| is_inside(def, &first(r), r.components().count() > 1);
    // Script Merger and the like come with folders of the game inside.
    let tool = files.iter().filter(|f| rel(f).components().count() <= 2).find_map(|f| crate::tools::known(&f.file_name()?.to_string_lossy()));
    if let Some(b) = base(&is_root).filter(|b| tool.is_none() && !whole.iter().any(|w| b.starts_with(w))) {
        // Extenders and their plugins bring their source code along.
        let has_source = def.plugins.is_some();
        // The Witcher 3: a folder with the mod and what it changes in the game's.
        let whole = def.marker.as_ref().filter(|_| !def.prefix.is_empty() && name_of(&b).to_lowercase().starts_with(&def.prefix.to_lowercase()));
        for f in &files {
            if let Ok(r) = rel(f).strip_prefix(&b)
                && !top_doc(r)
                && !(has_source && first(r).eq_ignore_ascii_case("src"))
            {
                let own = whole.is_some_and(|m| m.eq_ignore_ascii_case(&first(r)));
                let pak = loose(def, r, stem).filter(|to| def.patches && r.components().count() == 1 || to.starts_with(USER) && def.configs.is_some());
                plan.files.push((f.clone(), if own { mods.join(name_of(&b)).join(r) } else { pak.unwrap_or_else(|| r.to_path_buf()) }));
            }
        }
        return Ok(plan);
    }
    if let Some(to) = &def.uplugins {
        for p in rels.iter().filter(|r| r.extension().is_some_and(|e| e.eq_ignore_ascii_case("uplugin"))) {
            let d = p.parent().unwrap_or(Path::new(""));
            let name = if d.as_os_str().is_empty() { p.file_stem().unwrap_or_default().to_string_lossy().to_string() } else { name_of(d) };
            plan.files.extend(files.iter().filter_map(|f| Some((f.clone(), Path::new(to).join(&name).join(rel(f).strip_prefix(d).ok()?)))));
        }
        if !plan.files.is_empty() {
            return Ok(plan);
        }
    }
    // A program that brings what it changes in the game, some folders below.
    let of_a_program = |b: &Path| rels.iter().any(|r| r.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && r.parent().is_some_and(|d| d != b && b.starts_with(d)));
    // By name first: a loader comes with .dlls like the ones of its mods.
    let is_beside = |k: &str, r: &Path| {
        let (name, deep) = (first(r).to_lowercase(), r.components().count() > 1);
        match (k.strip_prefix("*."), k.strip_suffix('/')) {
            (Some(ext), _) => !deep && name.ends_with(&format!(".{}", ext.to_lowercase())),
            (_, Some(dir)) => deep && name.eq_ignore_ascii_case(dir),
            _ => !deep && name.eq_ignore_ascii_case(k),
        }
    };
    let beside = |exact: bool| {
        let keys = def.beside.iter().filter(move |(k, _)| k.starts_with("*.") != exact);
        keys.filter_map(|(k, to)| Some((base(&|r| is_beside(k, r))?, to))).filter(|(b, _)| !of_a_program(b) && !whole.iter().any(|w| b.starts_with(w))).min_by_key(|(b, _)| b.components().count())
    };
    if let Some((b, to)) = beside(true).or_else(|| beside(false)) {
        for f in &files {
            if let Ok(r) = rel(f).strip_prefix(&b)
                && !top_doc(r)
            {
                // Packages for me3 are folders in mods/, which has .dll mods here: "mods/Name/parts/a.dcx".
                let packed = def.me3.is_some().then(|| r.ancestors().skip(1).filter_map(|d| r.strip_prefix(d).ok().filter(|_| d.starts_with("mods"))));
                let packed = packed.and_then(|mut all| all.find(|r| def.beside.iter().any(|(k, to)| *to == def.mods && is_beside(k, r))));
                plan.files.push((f.clone(), packed.map_or_else(|| Path::new(to).join(r), |r| mods.join(r))));
            }
        }
        return Ok(plan);
    }
    let marks = marked(def, &rels, stem);
    for (d, to) in &marks {
        plan.files.extend(files.iter().filter_map(|f| Some((f.clone(), to.join(rel(f).strip_prefix(d).ok()?)))));
    }
    if !marks.is_empty() {
        return Ok(plan);
    }
    if let Some(b) = base(&is_inside) {
        let own = if b.as_os_str().is_empty() { stem.to_string() } else { name_of(&b) };
        let mods = if def.wrap { mods.join(own) } else { mods.to_path_buf() };
        for f in &files {
            if let Ok(r) = rel(f).strip_prefix(&b)
                && !top_doc(r)
            {
                plan.files.push((f.clone(), mods.join(r)));
            }
        }
        return Ok(plan);
    }
    for f in &files {
        if let Some(to) = loose(def, f, stem) {
            plan.files.push((f.clone(), to));
        }
    }
    if plan.files.is_empty() {
        return Err(nothing_here(def, &files));
    }
    Ok(plan)
}

fn plan_rdr2(game: &Game, root: &Path, stem: &str) -> Result<Plan> {
    let l = rdr2_layout(game, root, stem);
    if l.files.is_empty() {
        let mut all = Vec::new();
        walk(root, &mut all);
        if crate::rdr2::is_save(&all) {
            bail!("{}", tr!("this is a saved game, not a mod: copy it to the game's folder of saves", "isto é um jogo salvo, não um mod: copie para a pasta de saves do jogo"));
        }
        let known = |f: &&PathBuf| !f.extension().is_some_and(|e| ["exe", "zip", "7z", "rar"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        if let Some(f) = l.left.first().filter(|_| l.left.iter().all(|f| known(&f))) {
            bail!("{}", tr!("this looks like a change to another mod, and nothing says where it goes ({}): the mod's page should", "isto parece uma alteração para outro mod, e nada diz onde vai ({}): a página do mod deve explicar", text(f)));
        }
        return Err(nothing_here(game.def.context("game definition")?, &all));
    }
    Ok(Plan { files: l.files.into_iter().map(|(f, to)| (root.join(f), to)).collect(), left: l.left, ..Default::default() })
}

/// What to say about the files that stayed out: the folders they are in, or their names.
fn left_out(left: &[PathBuf]) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    for f in left {
        let n = text(f.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(f));
        if !names.contains(&n) {
            names.push(n);
        }
    }
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    let list = names.join(", ") + &if more > 0 { format!(" (+{more})") } else { String::new() };
    (!left.is_empty()).then(|| tr!("part of the archive was not installed, as it is optional or doesn't say where it goes: {list}", "parte do arquivo não foi instalada, por ser opcional ou não dizer onde vai: {list}"))
}

/// What an installer (FOMOD) laid out is already where the game wants it: relative to the mods
/// folder, or to the game folder when it names one of its folders.
fn plan_staged(def: &GameDef, root: &Path) -> Result<Plan> {
    let mut files = Vec::new();
    walk(root, &mut files);
    let own = |r: &Path| r.to_string_lossy().starts_with(".lin-mods-");
    let from_root = files.iter().filter_map(|f| f.strip_prefix(root).ok()).any(|r| {
        let first = r.components().next().map(|c| c.as_os_str().to_os_string()).unwrap_or_default();
        own(r) || r.components().count() > 1 && def.roots.iter().any(|x| first.eq_ignore_ascii_case(x))
    });
    let base = if from_root { Path::new("") } else { Path::new(&def.mods) };
    let mut plan = Plan::default();
    for f in &files {
        plan.files.push((f.clone(), base.join(f.strip_prefix(root)?)));
    }
    if plan.files.is_empty() {
        bail!("{}", tr!("with these options there is nothing to install", "com estas opções não há nada para instalar"));
    }
    Ok(plan)
}

/// Which loader the archive's DLLs were built for. A .NET DLL keeps the names of the
/// assemblies it uses in plain text, so searching for the names is enough: a
/// MelonLoader mod mentions "MelonLoader", a BepInEx one "BepInEx". Ambiguous = None.
fn dll_loader(root: &Path) -> Option<Loader> {
    let mut files = Vec::new();
    walk(root, &mut files);
    let has = |data: &[u8], needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    let (mut melon, mut bepinex, mut smapi) = (0, 0, 0);
    for f in files.iter().filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))) {
        let Ok(data) = fs::read(f) else { continue };
        let (m, b, s) = (has(&data, b"MelonLoader"), has(&data, b"BepInEx"), has(&data, b"StardewModdingAPI"));
        melon += (m && !b) as u32;
        bepinex += (b && !m) as u32;
        smapi += s as u32;
    }
    match (melon > 0, bepinex > 0, smapi > 0) {
        (true, false, false) => Some(Loader::MelonLoader),
        (false, true, false) => Some(Loader::BepInEx),
        (false, false, true) => Some(Loader::Smapi),
        _ => None,
    }
}

/// "Clean" archive name: drops the extension and the Nexus ID suffix
/// ("Cool Mod-123-1-0-1700000000" → "Cool Mod").
pub fn clean_stem(archive: &Path) -> String {
    let stem = archive.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let parts: Vec<&str> = stem.split('-').collect();
    let mut keep = parts.len();
    while keep > 1 && parts[keep - 1].chars().all(|c| c.is_ascii_digit()) {
        keep -= 1;
    }
    let s = parts[..keep].join("-").trim().to_string();
    if s.is_empty() { stem } else { s }
}

/// Installs and records. `name` and `nexus` come from a Nexus download; for a local
/// archive the name comes from the file itself. Without `replace`, an install that would
/// write over another mod's files stops with a `Conflict`; an installer whose options nobody
/// chose stops with a `fomod::Choose`.
pub fn install_archive(
    game: &Game,
    archive: &Path,
    name: Option<String>,
    nexus: Option<NexusSource>,
    how: &How,
) -> Result<Record> {
    install_from(game, archive, name, nexus, None, how)
}

/// Installs files that are ready, each with its place in the game folder.
pub fn install_files(game: &Game, name: &str, from: &str, mut files: Vec<(PathBuf, PathBuf)>) -> Result<Record> {
    crate::bethesda::add_launcher(game, &mut files);
    let rec = Record { name: name.into(), archive: from.into(), installed_at: records::now(), ..Default::default() };
    place(game, Plan { files, ..Default::default() }, rec, true, false)
}

fn install_from(
    game: &Game,
    archive: &Path,
    name: Option<String>,
    nexus: Option<NexusSource>,
    thunderstore: Option<TsSource>,
    how: &How,
) -> Result<Record> {
    let inside = listing(archive);
    let reloaded = inside.as_ref().filter(|_| game.loader == Loader::Files).map(|l| for_reloaded(archive, l)).unwrap_or_default();
    if !reloaded.is_empty() {
        let needs = crate::reloaded::needs(game, &reloaded, !how.get)?;
        if !how.get && !needs.is_empty() {
            return Err(crate::reloaded::Needs(needs).into());
        }
        if !needs.is_empty()
            && !archive.starts_with(crate::reloaded::newer_dir())
            && let Some(n) = crate::reloaded::newer(&reloaded)
        {
            let file = crate::reloaded::get_newer(&n)?;
            let nexus = nexus.map(|s| NexusSource { version: Some(n.version.clone()), ..s });
            let rec = install_from(game, &file, Some(name.unwrap_or_else(|| clean_stem(archive))), nexus, None, how)?;
            let _ = fs::remove_file(file);
            return Ok(rec);
        }
    }
    let tmp = TempDir::for_archive(archive, inside.as_deref())?;
    extract(archive, &tmp.0)?;
    let tmp = unwrap(tmp)?;
    if game.def.is_some_and(|d| d.addins.is_some()) {
        open_dazips(&tmp.0)?;
    }
    let stem = clean_stem(archive);
    // The stem becomes a folder name under Mods/: "..zip" would make it "." or "..",
    // and replacing that folder deletes the mods folder or the whole game.
    if !is_plain_name(&stem) {
        bail!("{}", tr!("invalid archive name: {}", "nome de arquivo inválido: {}", archive.display()));
    }
    if game.loader == Loader::Smapi && crate::loaders::is_smapi(&tmp.0) {
        let archive = archive.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        crate::loaders::install_smapi(&game.steam, &tmp.0, &archive)?;
        // It isn't in the list of mods, but in the record of the loader.
        return Ok(Record { name: "SMAPI".into(), archive, nexus, installed_at: records::now(), ..Default::default() });
    }
    // A Thunderstore package downloaded by hand ("Owner-Name-1.0.0.zip", manifest.json with
    // version_number at the root) goes in r2modman's layout, like `ts install`.
    let ts_manifest = fs::read_to_string(tmp.0.join("manifest.json"))
        .ok()
        .and_then(|s| crate::mods::lenient_json(&s))
        .filter(|m| m.get("version_number").is_some() && m.get("dependencies").is_some());
    if game.loader == Loader::BepInEx
        && nexus.is_none()
        && let Some(m) = ts_manifest
    {
        let file_stem = archive.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let pkg_name = crate::mods::json_field(&m, "name").unwrap_or_else(|| stem.clone());
        let version = crate::mods::json_field(&m, "version_number").unwrap_or_default();
        let (folder, source) = match crate::thunderstore::PackageRef::parse(&file_stem) {
            Ok(r) if r.name.eq_ignore_ascii_case(&pkg_name) => {
                let source = TsSource { namespace: r.namespace.clone(), name: r.name.clone(), version };
                (r.full_name(), Some(source))
            }
            _ => (pkg_name.clone(), None),
        };
        drop(tmp);
        return install_thunderstore(game, archive, &folder, &name.unwrap_or_else(|| pkg_name.replace('_', " ")), source, how.replace);
    }
    if !reloaded.is_empty() {
        return install_reloaded(game, archive, &tmp.0, name.unwrap_or(stem), nexus, how);
    }
    let mut tmp = tmp;
    let mut staged = false;
    if game.loader != Loader::Smapi
        && let Some((base, module)) = fomod::find(&tmp.0).or_else(|| {
            let def = game.def.filter(|_| game.loader == Loader::Files)?;
            let m = if def.lml || def.addins.is_some() { rdr2_versions(game, &tmp.0, &stem) } else { variants(def, &tmp.0, &stem).map(Ok) };
            Some((tmp.0.clone(), m?))
        })
    {
        let module = module?;
        let has = |f: &str| has_file(game, f);
        let choices = match &how.choices {
            Some(c) => c.clone(),
            None if module.steps.is_empty() => Choices::new(),
            None => return Err(fomod::Choose { module, _files: tmp, base }.into()),
        };
        let stage = TempDir::within(tmp.0.parent().unwrap_or(&std::env::temp_dir()))?;
        module.stage(&choices, &base, &stage.0, &has)?;
        tmp = stage;
        staged = true;
    }
    let warning = dll_loader(&tmp.0).filter(|l| *l != game.loader && game.loader != Loader::Files).map(|l| {
        tr!(
            "this mod was made for {}, but the game uses {}: it won't load. Look for the {} version on the mod page.",
            "este mod foi feito para {}, mas o jogo usa {}: ele não vai carregar. Procure a versão para {} na página do mod.",
            l.label(),
            game.loader.label(),
            game.loader.label()
        )
    });
    let mut plan = match game.loader {
        Loader::Smapi => plan_smapi(game, &tmp.0, &stem),
        Loader::MelonLoader | Loader::BepInEx => plan_unity(game, &tmp.0, &stem),
        Loader::Files if staged => plan_staged(game.def.context("game definition")?, &tmp.0),
        Loader::Files if game.def.is_some_and(|d| d.lml || d.addins.is_some()) => plan_rdr2(game, &tmp.0, &stem),
        Loader::Files => plan_files(game.def.context("game definition")?, &tmp.0, &stem),
    }?;
    let warning = warning.or(crate::bethesda::add_launcher(game, &mut plan.files)).or_else(|| left_out(&plan.left));
    let rec = Record {
        name: name.unwrap_or(stem),
        files: Vec::new(),
        archive: archive.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        nexus,
        thunderstore,
        installed_at: records::now(),
        replaced: Default::default(),
        hidden: Default::default(),
        off: None,
        uid: 0,
        warning,
    };
    let before = crate::plugins::present(game);
    let mut rec = place(game, plan, rec, how.replace, how.fresh)?;
    if let Err(e) = crate::plugins::turn_on_new(game, &before) {
        rec.warning = Some(tr!("its plugins are off: {e:#}", "os plugins dele estão desligados: {e:#}"));
    }
    crate::folders::turn_on(game, &rec.files);
    if let Err(e) = crate::bethesda::prepare(game) {
        crate::log::line(&format!("settings of {}: {e:#}", game.steam.name));
    }
    rec.warning = rec.warning.or_else(|| crate::witcher::warning(game, &rec.name)).or_else(|| crate::hades::warning(game, &rec.name));
    Ok(rec)
}

/// A mod for Reloaded-II, after what it needs.
fn install_reloaded(game: &Game, archive: &Path, root: &Path, name: String, nexus: Option<NexusSource>, how: &How) -> Result<Record> {
    let found = crate::reloaded::inside(root);
    let failed = crate::reloaded::get_ready(game, &found.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>())?;
    let archive = archive.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let rec = Record { name, archive, nexus, installed_at: records::now(), ..Default::default() };
    let mut rec = place(game, Plan { files: crate::reloaded::files_of(&found), ..Default::default() }, rec, how.replace, how.fresh)?;
    let ready = crate::bethesda::prepare(game).err().map(|e| tr!("Reloaded-II isn't ready: {e:#}", "o Reloaded-II não está pronto: {e:#}"));
    rec.warning = ready.or_else(|| crate::reloaded::warning(game, &rec, &failed));
    Ok(rec)
}

/// Thunderstore package into a BepInEx game, in r2modman's layout: the package goes to
/// `BepInEx/plugins/<folder>/` (with its manifest.json and icon.png, which the mod list
/// reads); `patchers/`, `core/` and `monomod/` go to `BepInEx/<that>/<folder>/` (r2modman's
/// install rules), and `config/` files are copied only when missing (the user's settings).
pub fn install_thunderstore(game: &Game, archive: &Path, folder: &str, name: &str, source: Option<TsSource>, replace: bool) -> Result<Record> {
    if game.loader != Loader::BepInEx {
        // MelonLoader packages use the game's own folders (Mods/, UserLibs/): the
        // normal install already places them.
        return install_from(game, archive, Some(name.to_string()), None, source, &How { replace, fresh: true, ..Default::default() });
    }
    if !is_plain_name(folder) {
        bail!("{}", tr!("invalid package name: {folder}", "nome de pacote inválido: {folder}"));
    }
    let tmp = TempDir::new()?;
    const SUBDIRS: [&str; 4] = ["plugins", "patchers", "core", "monomod"];
    let (src, stage) = (tmp.0.join("src"), tmp.0.join("stage"));
    extract(archive, &src)?;
    let warning = dll_loader(&src).filter(|l| *l != game.loader).map(|l| {
        tr!(
            "this mod was made for {}, but the game uses {}: it won't load.",
            "este mod foi feito para {}, mas o jogo usa {}: ele não vai carregar.",
            l.label(),
            game.loader.label()
        )
    });
    let mut files = Vec::new();
    walk(&src, &mut files);
    // The package's config files are the user's from then on: not in the record.
    let mut plan = Plan::default();
    let mut names = Names::new(&stage);
    for f in &files {
        let rel = f.strip_prefix(&src).unwrap_or(f);
        let mut comps: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
        if comps.len() > 1 && comps[0].eq_ignore_ascii_case("BepInEx") {
            comps.remove(0);
        }
        let first = comps[0].to_lowercase();
        let rest = |n: usize| comps[n..].iter().collect::<PathBuf>();
        let dst = match first.as_str() {
            _ if comps.len() == 1 && is_doc(&comps[0]) => continue,
            "config" if comps.len() > 1 => {
                plan.configs.push((f.clone(), PathBuf::from("BepInEx/config").join(rest(1))));
                continue;
            }
            sub if comps.len() > 1 && SUBDIRS.contains(&sub) => Path::new(sub).join(rest(1)),
            _ => Path::new("plugins").join(rest(0)),
        };
        let dst = stage.join(names.fit(&dst));
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(f, &dst)?;
    }
    for sub in SUBDIRS {
        let staged = stage.join(sub);
        if staged.is_dir() {
            plan.units.push((staged, Path::new("BepInEx").join(sub).join(folder)));
        }
    }
    if plan.units.is_empty() {
        bail!("{}", tr!("the package has nothing to install", "o pacote não tem nada para instalar"));
    }
    let rec = Record {
        name: name.to_string(),
        files: Vec::new(),
        archive: archive.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        nexus: None,
        thunderstore: source,
        installed_at: records::now(),
        replaced: Default::default(),
        hidden: Default::default(),
        off: None,
        uid: 0,
        warning,
    };
    place(game, plan, rec, replace, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_archives_go_to_a_disk() {
        const GB: u64 = 1_000_000_000;
        let (tmp, a, b) = (Path::new("/tmp"), Path::new("/a"), Path::new("/b"));
        assert_eq!(roomy(GB, (tmp, 3 * GB), &[(a, 90 * GB)]), Some(tmp));
        // It would fit, and leave the memory full.
        assert_eq!(roomy(2 * GB, (tmp, 3 * GB), &[(a, 90 * GB)]), Some(a));
        assert_eq!(roomy(5 * GB, (tmp, 3 * GB), &[(a, 5 * GB), (b, 6 * GB)]), Some(b));
        assert_eq!(roomy(5 * GB, (tmp, 3 * GB), &[(a, GB)]), None);
        assert!(free_space(Path::new("/nowhere/at/all")).is_some_and(|n| n > 0));
    }

    #[test]
    fn sizes_and_reasons_of_7z() {
        let l = seven_zip_list("Path = /x/a.7z\nPhysical Size = 9\n\n----------\nPath = d\nSize = 0\n\nPath = d/ModConfig.json\nSize = 12\nPacked Size = 5\n\nPath = b\nSize = 30\n");
        assert_eq!(l.iter().map(|e| (e.path.as_str(), e.size)).collect::<Vec<_>>(), [("d", 0), ("d/ModConfig.json", 12), ("b", 30)]);
        assert_eq!(why_not("ERROR: E_FAIL\nerrno=28 : No space left on device"), "the disk is full");
        assert!(why_not("ERROR: CRC Failed : a.pak").contains("damaged"));
        assert_eq!(why_not("7-Zip 26\n\nERROR: something else"), "ERROR: something else");
    }

    #[test]
    fn leftovers_of_a_crash_are_swept() {
        let base = TempDir::new().unwrap();
        let mine = format!("lin-mods-{}-0", std::process::id());
        // No process has this number: Linux stops at 4194304.
        for d in ["lin-mods-4999999-0", mine.as_str(), "150", "lin-mods-notes"] {
            fs::create_dir(base.0.join(d)).unwrap();
        }
        sweep(&base.0);
        assert!(!base.0.join("lin-mods-4999999-0").exists());
        assert!([mine.as_str(), "150", "lin-mods-notes"].iter().all(|d| base.0.join(d).exists()));
    }

    #[test]
    fn symlinks_and_fifos_are_not_followed() {
        let base = std::env::temp_dir().join(format!("lin-mods-links-{}", std::process::id()));
        let (src, outside, dst) = (base.join("src"), base.join("outside"), base.join("dst"));
        fs::create_dir_all(src.join("Mod")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret"), "x").unwrap();
        fs::write(src.join("Mod/manifest.json"), "{}").unwrap();
        std::os::unix::fs::symlink(&outside, src.join("Mod/dir-link")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret"), src.join("Mod/file-link")).unwrap();
        assert!(Command::new("mkfifo").arg(src.join("Mod/pipe")).status().is_ok_and(|s| s.success()));

        let mut files = Vec::new();
        walk(&src, &mut files);
        assert_eq!(files, [src.join("Mod/manifest.json")]);
        let mut tx = Deploy::new(&base);
        tx.copy_tree(&src, &dst).unwrap();
        tx.commit();
        let mut copied: Vec<_> = fs::read_dir(dst.join("Mod")).unwrap().flatten().map(|e| e.file_name()).collect();
        copied.sort();
        assert_eq!(copied, ["manifest.json"]);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn cleans_nexus_name() {
        assert_eq!(clean_stem(Path::new("Continuous Sprint-7-1-0-1665850896.zip")), "Continuous Sprint");
        assert_eq!(clean_stem(Path::new("Rancher's Titles Version 1.0.0-155-1-0-0-1778287552.zip")), "Rancher's Titles Version 1.0.0");
        assert_eq!(clean_stem(Path::new("SimpleMod.zip")), "SimpleMod");
    }
}
