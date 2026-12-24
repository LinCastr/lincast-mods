//! RE Engine games read a .pak only as the next "patch" of their own: re_chunk_000.pak.patch_NNN.pak,
//! with no number missing. The .pak files of mods wait in a folder of the app, and links with the
//! right names point at them. Every change of the mods makes the links again.

use crate::games::Game;
use crate::records::{self, is_safe};
use anyhow::{Context, Result, bail};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

pub const PAKS: &str = ".lin-mods-paks";

pub fn applies(g: &Game) -> bool {
    g.def.is_some_and(|d| d.patches) && g.loader == crate::games::Loader::Files
}

fn number(name: &str) -> Option<u32> {
    name.to_lowercase().strip_prefix("re_chunk_000.pak.patch_")?.strip_suffix(".pak")?.parse().ok()
}

/// The links there are, by name, and the last patch that is the game's.
fn now(dir: &Path) -> (Vec<(String, PathBuf)>, u32) {
    let (mut links, mut last) = (Vec::new(), 0);
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(n) = number(&name) else { continue };
        match fs::read_link(e.path()) {
            Ok(to) if to.starts_with(PAKS) => links.push((name, to)),
            _ => last = last.max(n),
        }
    }
    links.sort();
    (links, last)
}

/// Links the .pak files of the mods that are on, the last of the app's list last: it wins. The
/// caller holds the game's lock.
pub fn sync(g: &Game) -> Result<()> {
    let recs = records::load(g.steam.appid);
    let on = recs.mods.iter().filter(|r| r.off.is_none());
    let files = on.flat_map(|r| r.files.iter().filter(|f| !r.replaced.contains_key(*f) && !r.hidden.contains_key(*f)));
    let paks = files.filter(|f| is_safe(f) && Path::new(f).starts_with(PAKS) && f.to_lowercase().ends_with(".pak") && g.dir().join(f).is_file());
    let (old, last) = now(g.dir());
    let new: Vec<(String, PathBuf)> = paks.enumerate().map(|(i, f)| (format!("re_chunk_000.pak.patch_{:03}.pak", last as usize + 1 + i), PathBuf::from(f))).collect();
    if old == new {
        return Ok(());
    }
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    for (name, _) in old {
        fs::remove_file(g.dir().join(name))?;
    }
    for (name, to) in new {
        symlink(to, g.dir().join(&name)).with_context(|| name)?;
    }
    Ok(())
}
