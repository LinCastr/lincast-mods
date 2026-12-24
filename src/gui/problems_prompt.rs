//! "Problems": what the mod loader wrote about the last run, on the game's page.

use super::{AppWindow, ProblemItem, State, ago, open, refresh_mods, set_msg};
use crate::games::Game;
use crate::{mods, problems};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::SystemTime;

fn items(g: &Game, found: &[problems::Problem]) -> Vec<ProblemItem> {
    let mods = mods::list(g);
    found
        .iter()
        .map(|p| {
            let of = problems::of_mod(p, &mods).filter(|m| m.enabled);
            ProblemItem { name: p.name.clone().into(), text: p.text().into(), page: p.page().unwrap_or_default().into(), id: of.map(|m| m.id.clone()).unwrap_or_default().into(), off: false }
        })
        .collect()
}

/// Reads the log off the UI thread and shows what it has on the game's page. `since`: when
/// the game was started from here, for a notice about mods that didn't load.
pub fn check(weak: &slint::Weak<AppWindow>, g: Game, since: Option<SystemTime>) {
    let weak = weak.clone();
    std::thread::spawn(move || {
        let run = problems::last_run(&g).filter(|(when, _)| since.is_none_or(|s| *when >= s));
        if run.is_none() && since.is_some() {
            return;
        }
        let (when, found) = run.unwrap_or((SystemTime::UNIX_EPOCH, Vec::new()));
        let failed = found.iter().filter(|p| !p.loaded()).count();
        let items = items(&g, &found);
        let link = match (failed, found.len()) {
            (_, 0) => String::new(),
            (0, 1) => tr!("1 mod had errors", "1 mod teve erros"),
            (0, n) => tr!("{n} mods had errors", "{n} mods tiveram erros"),
            (1, _) => tr!("1 mod didn't load", "1 mod não carregou"),
            (n, _) => tr!("{n} mods didn't load", "{n} mods não carregaram"),
        };
        let secs = when.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if since.is_some() && failed > 0 {
                set_msg(&ui, format!("{}: {link}.", g.steam.name), true);
            }
            if ui.get_games().row_data(ui.get_current() as usize).is_none_or(|i| i.appid != g.steam.appid as i32) {
                return;
            }
            ui.set_problems_note(tr!("Last run: {}. What you change now shows here after the game runs again.", "Última vez que o jogo abriu: {}. O que você mudar agora aparece aqui depois que o jogo abrir de novo.", ago(secs)).into());
            ui.set_problems_link(link.into());
            ui.set_problems(ModelRc::new(VecModel::from(items)));
        });
    });
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let st = state.clone();
    ui.on_open_log(move || {
        if let Some(f) = st.borrow().game().and_then(problems::log_file) {
            open(&f.to_string_lossy());
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_problem_off(move |id| {
        let (Some(ui), st) = (weak.upgrade(), st.borrow()) else { return };
        let Some(g) = st.game() else { return };
        match mods::set_enabled(g, &id, false) {
            Ok(None) => {}
            Ok(Some(w)) => set_msg(&ui, format!("{id}: {w}"), true),
            Err(e) => set_msg(&ui, tr!("Couldn't disable {id}: {e:#}", "Não deu para desligar {id}: {e:#}"), true),
        }
        refresh_mods(&ui, &st);
        let list: Vec<ProblemItem> = ui.get_problems().iter().map(|mut p| {
            if p.id == id {
                p.id = Default::default();
                p.off = true;
            }
            p
        }).collect();
        ui.set_problems(ModelRc::new(VecModel::from(list)));
    });
}
