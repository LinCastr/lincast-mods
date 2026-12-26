//! Warhammer 40,000: Darktide only loads its mod loader when its list of bundles names the bundle of the loader.
//! The loader comes with the program that changes the list (dtkit-patch), and every update of the game undoes it.
//! This runs that program on a copy of the list, and puts the result in the game.

use crate::deploy::Deploy;
use crate::games::{Game, Loader};
use crate::records;
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// The bundle of the loader.
pub const LOADER: &str = "bundle/9ba626afa44a3aa3.patch_999";
const TOOL: &str = "tools/dtkit-patch.exe";
const LIST: &str = "bundle/bundle_database.data";
/// Where the program keeps the list of before; the app does the same, so its own "unpatch" works too.
const BEFORE: &str = "bundle/bundle_database.data.bak";

pub fn applies(g: &Game) -> bool {
    g.loader == Loader::Files && g.def.is_some_and(|d| d.nexus.as_deref() == Some("warhammer40kdarktide"))
}

fn is_patched(list: &[u8]) -> bool {
    list.windows(9).any(|w| w == b"patch_999")
}

/// The loader is there and the game wouldn't load it.
pub fn missing(g: &Game) -> bool {
    applies(g) && g.dir().join(LOADER).is_file() && fs::read(g.dir().join(LIST)).is_ok_and(|l| !is_patched(&l))
}

/// Makes the game load the mods. It starts Proton, so it takes a while. The caller holds the game's lock.
pub fn patch(g: &Game) -> Result<()> {
    // Without the prefix the game was never opened: it is done when "Play" is pressed again.
    if !missing(g) || !g.dir().join(TOOL).is_file() || crate::proton::prefix(&g.steam).is_none() {
        return Ok(());
    }
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    let work = records::data_dir().join(format!("{}.patch", g.steam.appid));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let made = run(g, &work).and_then(|new| {
        let mut tx = Deploy::new(g.dir());
        tx.copy(&g.dir().join(LIST), &g.dir().join(BEFORE))?;
        tx.copy(&new, &g.dir().join(LIST))?;
        tx.commit();
        Ok(())
    });
    let _ = fs::remove_dir_all(&work);
    made
}

/// The changed list, in the folder `work`.
fn run(g: &Game, work: &Path) -> Result<PathBuf> {
    let copy = work.join("bundle_database.data");
    fs::copy(g.dir().join(LIST), &copy)?;
    let mut c = crate::tools::windows(g, &g.dir().join(TOOL))?;
    c.arg("--patch").arg(crate::tools::windows_path(work).trim_end_matches('\\'));
    let mut child = c.current_dir(g.dir()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let asked = Instant::now();
    while child.try_wait()?.is_none() {
        if asked.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if !fs::read(&copy).is_ok_and(|l| is_patched(&l)) {
        bail!("{}", tr!("Darktide Mod Loader couldn't change the game's list of bundles: it may need an update", "o Darktide Mod Loader não conseguiu mudar a lista de pacotes do jogo: ele pode precisar de uma atualização"));
    }
    Ok(copy)
}

/// Without the loader, the game doesn't open with the changed list. The caller holds the game's lock.
pub fn undo(g: &Game) -> Result<()> {
    let at = |p: &str| g.dir().join(p);
    if at(LOADER).exists() || !at(BEFORE).is_file() {
        return Ok(());
    }
    if !is_patched(&fs::read(at(LIST)).with_context(|| at(LIST).display().to_string())?) {
        return Ok(());
    }
    let mut tx = Deploy::new(g.dir());
    tx.move_to(&at(BEFORE), &at(LIST))?;
    tx.commit();
    Ok(())
}
