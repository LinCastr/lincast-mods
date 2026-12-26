//! The app was called linex-mods before its first release, then lincastr-mods, lincast-mods (until 0.2.2) and lin-mods. Moves
//! what those names left behind: settings, records, caches, the menu entry and the folders
//! inside the games.

use anyhow::{Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

const NEW: &str = "linmods";
/// Old names, and what the hidden folders in the games started with.
const OLD: [(&str, &str); 4] = [("lin-mods", ".lin-mods"), ("lincast-mods", ".lincast"), ("lincastr-mods", ".lincastr"), ("linex-mods", ".linex")];
const FOLDERS: [&str; 5] = ["disabled", "replaced", "user", "profiles", "paks"];

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::steam::home().join(fallback))
}

/// Renames only when the new name is free: nothing is ever overwritten.
fn rename(from: &Path, to: &Path) -> bool {
    fs::symlink_metadata(from).is_ok() && fs::symlink_metadata(to).is_err() && fs::rename(from, to).is_ok()
}

/// `true` when there is nothing left at `from`. With both folders there, moves what doesn't collide.
fn merge(from: &Path, to: &Path) -> bool {
    if fs::symlink_metadata(from).is_err() || rename(from, to) {
        return true;
    }
    if from.is_symlink() || to.is_symlink() || !from.is_dir() || !to.is_dir() {
        return false;
    }
    let mut all = true;
    for e in fs::read_dir(from).into_iter().flatten().flatten() {
        all &= merge(&e.path(), &to.join(e.file_name()));
    }
    all && fs::remove_dir(from).is_ok()
}

/// Runs before anything reads a setting or a record. An error means that the window of the old
/// version is open: it goes on writing where it always did.
pub fn run() -> Result<()> {
    let dirs = [
        xdg("XDG_CONFIG_HOME", ".config"),
        xdg("XDG_DATA_HOME", ".local/share"),
        xdg("XDG_CACHE_HOME", ".cache"),
        xdg("XDG_STATE_HOME", ".local/state"),
    ];
    let mut old = None;
    for (name, _) in OLD {
        if !dirs.iter().any(|d| d.join(name).is_dir()) {
            continue;
        }
        if crate::ipc::is_open(name) {
            bail!("{}", tr!("{name} is now {NEW}. Close its window and open the app again.", "O {name} agora é {NEW}. Feche a janela dele e abra o app de novo."));
        }
        for d in &dirs {
            merge(&d.join(name), &d.join(NEW));
        }
        for end in ["log", "log.1"] {
            rename(&dirs[3].join(format!("{NEW}/{name}.{end}")), &dirs[3].join(format!("{NEW}/{NEW}.{end}")));
        }
        old = old.or(Some(name));
    }
    // A game on a disk that wasn't mounted keeps the old folders until it shows up.
    let data = dirs[1].join(NEW);
    if old.is_some() || records(&data).any(|(_, text)| outdated(&text)) {
        games(&data);
        paths(&data, &dirs[1]);
    }
    if let Some(name) = old {
        crate::desktop::replace_old_entry(name);
        crate::nexus::adopt_old_key(name);
        crate::log::line(&format!("moved the data of {name} to {NEW}"));
    }
    Ok(())
}

fn outdated(text: &str) -> bool {
    OLD.iter().any(|(_, dot)| FOLDERS.iter().any(|f| text.contains(&format!("{dot}-{f}"))))
}

/// The files in the data folder that are the record of a game.
fn records(data: &Path) -> impl Iterator<Item = (PathBuf, String)> {
    let files = fs::read_dir(data).into_iter().flatten().flatten().map(|e| e.path());
    files.filter(|p| p.extension().is_some_and(|x| x == "json") && appid(p).is_some()).filter_map(|p| fs::read_to_string(&p).ok().map(|t| (p, t)))
}

fn appid(record: &Path) -> Option<u32> {
    record.file_stem()?.to_str()?.parse().ok()
}

/// The hidden folders of every game, and then the records that name them.
fn games(data: &Path) {
    let mut done = std::collections::HashSet::new();
    for g in crate::steam::installed_games().into_iter().chain(crate::launchers::installed_games()) {
        if folders(&g.dir, 0) && links(&g.dir) {
            done.insert(g.appid);
        }
    }
    for (p, mut text) in records(data).filter(|(p, t)| outdated(t) && appid(p).is_some_and(|a| done.contains(&a))) {
        for (_, dot) in OLD {
            for f in FOLDERS {
                text = text.replace(&format!("{dot}-{f}"), &format!(".{NEW}-{f}"));
            }
        }
        write(&p, &text);
    }
}

/// The patch links of RE Engine games point inside the folder that was just renamed.
fn links(dir: &Path) -> bool {
    let mut all = true;
    for link in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        let Ok(to) = fs::read_link(&link) else { continue };
        for (_, dot) in OLD {
            if let Ok(rest) = to.strip_prefix(format!("{dot}-paks")) {
                let new = Path::new(&format!(".{NEW}-paks")).join(rest);
                all &= fs::remove_file(&link).and_then(|_| std::os::unix::fs::symlink(new, &link)).is_ok();
            }
        }
    }
    all
}

/// `false` if something had to stay with the old name. A mod that is off keeps the path it has in
/// the game, so there may be a folder of ours inside a folder of ours.
fn folders(dir: &Path, depth: usize) -> bool {
    let mut all = true;
    for f in FOLDERS {
        let new = dir.join(format!(".{NEW}-{f}"));
        for (_, dot) in OLD {
            all &= merge(&dir.join(format!("{dot}-{f}")), &new);
        }
        if depth == 0 && f != "user" {
            all &= folders(&new, 1);
            for e in fs::read_dir(&new).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
                all &= folders(&e.path(), 1);
            }
        }
    }
    all
}

/// The list of downloads has whole paths, and the folder they are in has a new name.
fn paths(data: &Path, base: &Path) {
    let list = data.join("downloads.json");
    let Ok(text) = fs::read_to_string(&list) else { return };
    let new = OLD.iter().fold(text.clone(), |t, (name, _)| t.replace(&format!("\"{}/", base.join(name).display()), &format!("\"{}/", data.display())));
    if new != text {
        write(&list, &new);
    }
}

fn write(p: &Path, text: &str) {
    let tmp = p.with_extension("json.tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(tmp, p);
    }
}
