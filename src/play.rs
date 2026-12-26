//! Starting a game: what "Play" does, in the window, in the command line and in the entries
//! of the applications menu.

use crate::games::Game;
use crate::{backups, bethesda, generated, log, profiles, proton};
use anyhow::{Context, Result, bail};
use std::process::Command;

/// Starts the game and waits until it closes.
pub fn run(g: &Game) -> Result<()> {
    if let Err(e) = crate::reloaded::before_play(g).and_then(|()| bethesda::prepare(g)) {
        log::line(&format!("settings of {}: {e:#}", g.steam.name));
    }
    copy_saves(g);
    let watch = generated::Watch::new(g);
    let mut child = match crate::me3::start(g)? {
        Some(c) => c,
        None => {
            let cmd = g.steam.run_command();
            Command::new(&cmd[0]).args(&cmd[1..]).spawn().with_context(|| cmd.join(" "))?
        }
    };
    // me3 stays until the game closes.
    if crate::me3::starts(g) && child.try_wait()?.is_some() {
        return Ok(());
    }
    std::thread::spawn(move || child.wait());
    if let Err(e) = watch.record() {
        log::line(&format!("files created in {}: {e:#}", g.steam.name));
    }
    Ok(())
}

/// Copies the saves when the mods changed since the last copy. It can take a while.
pub fn copy_saves(g: &Game) {
    match backups::after_change(g) {
        Ok(true) => log::line(&format!("{}: the mods changed, so the saves were copied", g.steam.name)),
        Ok(false) => {}
        Err(e) => log::line(&format!("{}: the saves were not copied: {e:#}", g.steam.name)),
    }
}

/// The same with this profile, going to it first.
pub fn with_profile(g: &Game, name: &str) -> Result<()> {
    if proton::running(&g.steam) {
        bail!("{}", tr!("{} is already open", "{} já está aberto", g.steam.name));
    }
    if let Some(w) = profiles::switch_to(g, name)? {
        eprintln!("{w}");
        log::line(&w);
    }
    run(g)
}
