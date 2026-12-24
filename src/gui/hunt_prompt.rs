//! "Find a broken mod": the dialog that asks whether the problem is still there.

use super::{AppWindow, State, refresh_mods, set_msg};
use crate::games::Game;
use crate::hunt::{self, Step};
use crate::mods;
use anyhow::Result;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

/// What the dialog shows (`hunt-stage`).
const INTRO: i32 = 0;
const ASKING: i32 = 1;
const FOUND: i32 = 2;
const OVER: i32 = 3;

fn show(ui: &AppWindow, stage: i32, title: String, text: String) {
    ui.set_hunt_stage(stage);
    ui.set_hunt_title(title.into());
    ui.set_hunt_text(text.into());
    ui.set_hunt_names(Default::default());
    ui.set_hunt_open(true);
}

fn show_step(ui: &AppWindow, step: Step) {
    match step {
        Step::Try { off, left } => {
            let n = hunt::tries(left);
            let more = if n == 1 { tr!("This may be the last try.", "Esta pode ser a última tentativa.") } else { tr!("Up to {n} more tries.", "No máximo mais {n} tentativas.") };
            let text = tr!("Open the game, look, and close it. Is the problem still there?", "Abra o jogo, confira e feche. O problema continua?");
            show(ui, ASKING, tr!("{} mods are off now", "{} mods estão desligados agora", off.len()), format!("{text} {more}"));
            ui.set_hunt_names(off.join(", ").into());
        }
        Step::Found(id, name) => {
            ui.set_hunt_found(id.into());
            show(ui, FOUND, tr!("The problem goes away without {name}", "O problema some sem {name}"), tr!("Every mod is back as it was, this one too. If other mods need it, the cause may be one of them.", "Todos os mods voltaram a como estavam, este também. Se outros mods precisam dele, a causa pode ser um deles."));
        }
        Step::NotOne => show(ui, OVER, tr!("No mod alone causes it", "Nenhum mod sozinho causa isso"), tr!("It may be two mods together, or the game itself. Every mod is back as it was.", "Podem ser dois mods juntos, ou o próprio jogo. Todos os mods voltaram a como estavam.")),
    }
}

/// Moving the files can take a while: off the UI thread.
fn run(ui: &AppWindow, state: &State, what: impl FnOnce(&Game) -> Result<Option<Step>> + Send + 'static) {
    let Some(g) = state.game().cloned() else { return };
    ui.set_hunt_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let r = what(&g).map_err(|e| format!("{e:#}"));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_hunt_busy(false);
            match r {
                Ok(Some(step)) => show_step(&ui, step),
                Ok(None) => {
                    ui.set_hunt_open(false);
                    set_msg(&ui, tr!("The mods are as they were.", "Os mods estão como antes."), false);
                }
                Err(e) => set_msg(&ui, e, true),
            }
            ui.invoke_filter_changed(ui.get_filter());
        });
    });
}

/// The game's page says when there is a search halfway.
pub fn refresh(ui: &AppWindow, g: &Game) {
    ui.set_hunting(hunt::status(g).is_some());
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_find_broken(move || {
        let (Some(ui), st) = (weak.upgrade(), st.borrow()) else { return };
        let Some(g) = st.game() else { return };
        if let Some(step) = hunt::status(g) {
            return show_step(&ui, step);
        }
        let n = mods::list(g).iter().filter(|m| m.enabled).count();
        let text = tr!(
            "The app turns off half of the mods, you open the game and say whether the problem is still there. With {n} mods it takes up to {} tries. At the end every mod goes back as it was.",
            "O app desliga metade dos mods, você abre o jogo e diz se o problema continua. Com {n} mods são no máximo {} tentativas. No fim, todos os mods voltam a como estavam.",
            hunt::tries(n) + 1
        );
        show(&ui, INTRO, tr!("Find the mod behind a problem", "Achar o mod que causa um problema"), text);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_hunt_start(move || {
        if let Some(ui) = weak.upgrade() {
            run(&ui, &st.borrow(), |g| hunt::start(g).map(Some));
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_hunt_answer(move |still| {
        if let Some(ui) = weak.upgrade() {
            run(&ui, &st.borrow(), move |g| hunt::answer(g, still).map(Some));
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_hunt_stop(move || {
        if let Some(ui) = weak.upgrade() {
            run(&ui, &st.borrow(), |g| hunt::stop(g).map(|()| None));
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_hunt_off(move || {
        let (Some(ui), st) = (weak.upgrade(), st.borrow()) else { return };
        let Some(g) = st.game() else { return };
        ui.set_hunt_open(false);
        let id = ui.get_hunt_found();
        match mods::set_enabled(g, &id, false) {
            Ok(None) => {}
            Ok(Some(w)) => set_msg(&ui, format!("{id}: {w}"), true),
            Err(e) => set_msg(&ui, tr!("Couldn't disable {id}: {e:#}", "Não deu para desligar {id}: {e:#}"), true),
        }
        refresh_mods(&ui, &st);
    });
}
