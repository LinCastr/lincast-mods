//! The app was called linex-mods before its first release. Moves what that name left behind:
//! settings, records, caches, the menu entry and the folders inside the games.

use std::fs;
use std::path::{Path, PathBuf};

const OLD: &str = "linex-mods";
const NEW: &str = "lincast-mods";

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::steam::home().join(fallback))
}

/// Renames only when the new name is free: nothing is ever merged or overwritten.
fn rename(from: &Path, to: &Path) -> bool {
    from.exists() && !to.exists() && fs::rename(from, to).is_ok()
}

/// Runs before anything reads a setting or a record.
pub fn run() {
    let dirs = [
        xdg("XDG_CONFIG_HOME", ".config"),
        xdg("XDG_DATA_HOME", ".local/share"),
        xdg("XDG_CACHE_HOME", ".cache"),
        xdg("XDG_STATE_HOME", ".local/state"),
    ];
    let mut moved = false;
    for d in &dirs {
        moved |= rename(&d.join(OLD), &d.join(NEW));
    }
    if !moved {
        return;
    }
    // Only someone who used the old name gets here, once.
    for g in crate::steam::installed_games() {
        rename(&g.dir.join(".linex-disabled"), &g.dir.join(crate::deploy::DISABLED));
        rename(&g.dir.join(".linex-replaced"), &g.dir.join(crate::deploy::KEPT));
    }
    records(&dirs[1].join(NEW));
    crate::desktop::replace_old_entry(OLD);
    crate::nexus::adopt_old_key(OLD);
    crate::log::line("moved the data of linex-mods to lincast-mods");
}

/// Records name the folder that keeps replaced files.
fn records(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "json")
            && let Ok(text) = fs::read_to_string(&p)
        {
            let new = text.replace("\".linex-replaced/", &format!("\"{}/", crate::deploy::KEPT));
            if new != text {
                let _ = fs::write(&p, new);
            }
        }
    }
}
