//! "Import a list": a profile code from r2modman or the Thunderstore app.

use super::browse_tab::{self, Pending};
use super::{AppWindow, INSTALL_LOCK, State, set_msg, set_progress};
use crate::games::Game;
use crate::{log, profile_code};
use slint::ComponentHandle;

pub fn ask(ui: &AppWindow, state: &mut State) {
    let Some(g) = state.game() else { return };
    let title = tr!("Import a list of mods into {}", "Importar uma lista de mods para o {}", g.steam.name);
    let text = tr!("Paste a profile code, from r2modman or the Thunderstore app.", "Cole um código de perfil, do r2modman ou do app da Thunderstore.");
    browse_tab::confirm(ui, state, &title, &text, &tr!("Import", "Importar"), Pending::Import);
    ui.set_confirm_value(Default::default());
    ui.set_confirm_input(true);
}

/// The dialog was accepted.
pub fn run(ui: &AppWindow, state: &State, value: &str) {
    let Some(game) = state.game().cloned() else { return };
    let value = value.trim().to_string();
    if profile_code::is_code(&value) {
        return profile(ui, game, value);
    }
    set_msg(ui, tr!("This is not a profile code.", "Isto não é um código de perfil."), true);
}

fn profile(ui: &AppWindow, game: Game, code: String) {
    set_progress(ui, tr!("Reading the profile…", "Lendo o perfil…"));
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let result = profile_code::fetch(&code).and_then(|p| {
            let r = profile_code::install(&game, &p, |step| {
                let txt = tr!("Installing {step}…", "Instalando {step}…");
                let _ = weak.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            })?;
            Ok((profile_code::report_text(&p, &r), !r.failed.is_empty()))
        });
        let (msg, err) = result.unwrap_or_else(|e| (tr!("Import failed: {e:#}", "A importação falhou: {e:#}"), true));
        log::line(&msg);
        let appid = game.steam.appid as i32;
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            ui.invoke_nxm_finished(appid, msg.into(), err);
        });
    });
}
