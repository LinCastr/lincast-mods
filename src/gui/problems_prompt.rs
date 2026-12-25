//! "Problems": what the mod loader wrote about the last run, on the game's page.

use super::{AppWindow, ProblemItem, State, ago, open, refresh_mods, set_msg};
use crate::games::Game;
use crate::{mods, nexus, problems, witcher};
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
            // A newer version, when there is one, is on its page.
            let newer = of.filter(|_| matches!(p.why, problems::Why::Scripts(_))).and_then(|m| m.nexus_key.as_ref()).map(|(d, id)| nexus::mod_page(d, *id));
            ProblemItem { name: p.name.clone().into(), text: p.text().into(), page: p.page().map(String::from).or(newer).unwrap_or_default().into(), id: of.map(|m| m.id.clone()).unwrap_or_default().into(), off: false }
        })
        .collect()
}

/// Reads the log off the UI thread and shows what it has on the game's page. `since`: when
/// the game was started from here, for a notice about mods that didn't load.
pub fn check(weak: &slint::Weak<AppWindow>, g: Game, since: Option<SystemTime>) {
    let weak = weak.clone();
    if witcher::applies(&g) {
        // Nothing to read after a run: this compares files, and the game's page has it already.
        if since.is_none() {
            std::thread::spawn(move || scripts(&weak, &g));
        }
        return;
    }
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
            ui.set_problems_log(true);
            ui.set_problems_note(tr!("Last run: {}. What you change now shows here after the game runs again.", "Última vez que o jogo abriu: {}. O que você mudar agora aparece aqui depois que o jogo abrir de novo.", ago(secs)).into());
            ui.set_problems_link(link.into());
            ui.set_problems(ModelRc::new(VecModel::from(items)));
        });
    });
}

/// The Witcher 3: the mods with scripts that the installed game won't take.
fn scripts(weak: &slint::Weak<AppWindow>, g: &Game) {
    let found = witcher::check(g);
    let (items, appid) = (items(g, &found), g.steam.appid as i32);
    let link = match found.len() {
        0 => String::new(),
        1 => tr!("1 mod has a problem", "1 mod tem problema"),
        n => tr!("{n} mods have problems", "{n} mods têm problemas"),
    };
    let _ = weak.upgrade_in_event_loop(move |ui| {
        if ui.get_games().row_data(ui.get_current() as usize).is_none_or(|i| i.appid != appid) {
            return;
        }
        ui.set_problems_log(false);
        ui.set_problems_note(tr!("The game compiles the scripts of the mods when it opens. These don't fit the version that is installed, or each other.", "O jogo compila os scripts dos mods quando abre. Estes não combinam com a versão instalada, ou entre si.").into());
        ui.set_problems_link(link.into());
        // The open dialog keeps what was turned off in it.
        if !ui.get_problems_open() || ui.get_problems().row_count() == 0 {
            ui.set_problems(ModelRc::new(VecModel::from(items)));
        }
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
