//! "Copies of the saves…", in the profile menu.

use super::browse_tab::{self, Pending};
use super::versions_prompt::{self, Pick};
use super::{AppWindow, PickItem, State, ago, log, set_msg, set_progress};
use crate::backups::{self, Copy, Why};
use crate::games::Game;
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

thread_local! {
    static SEEN: Cell<u64> = const { Cell::new(0) };
}

/// After the list of mods is read: a copy, when it changed. Copying is not for the window's thread.
pub fn watch(g: &Game, all: &[crate::mods::Mod]) {
    let mut h = DefaultHasher::new();
    g.steam.appid.hash(&mut h);
    all.iter().filter(|m| m.enabled).for_each(|m| (&m.id, &m.version).hash(&mut h));
    if SEEN.replace(h.finish()) == h.finish() {
        return;
    }
    let g = g.clone();
    std::thread::spawn(move || copy(&g));
}

/// Not for the window's thread.
pub fn copy(g: &Game) {
    match backups::after_change(g) {
        Ok(true) => log::line(&format!("{}: the mods changed, so the saves were copied", g.steam.name)),
        Ok(false) => {}
        Err(e) => log::line(&format!("{}: the saves were not copied: {e:#}", g.steam.name)),
    }
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_show_save_copies(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        let Some(all) = st.game().map(backups::list) else { return };
        let first = PickItem {
            title: tr!("Copy them now", "Copiar agora").into(),
            detail: tr!("The app copies them by itself when the mods change, and keeps the last 5.", "O app copia sozinho quando os mods mudam, e guarda as 5 últimas.").into(),
            current: false,
        };
        let rows = all.iter().map(|c| PickItem { title: ago(c.at).into(), detail: c.text().into(), current: false });
        let items = std::iter::once(first).chain(rows).collect();
        versions_prompt::show(&ui, &mut st, &tr!("Copies of the saves", "Cópias dos saves"), items, Pick::Saves(all));
    });
}

pub fn picked(ui: &AppWindow, state: &mut State, all: &[Copy], i: usize) {
    let Some(c) = i.checked_sub(1).and_then(|i| all.get(i)) else {
        return run(ui, state, |g| {
            Ok(match backups::now(g, Why::Asked)? {
                Some(_) => tr!("Saves copied.", "Saves copiados."),
                None => tr!("The saves are the same as in the last copy.", "Os saves são os mesmos da última cópia."),
            })
        });
    };
    let text = tr!(
        "{}. The saves of now are copied first, and then go away. If this game uses the Steam Cloud, Steam may ask which ones to keep: choose the ones on this computer.",
        "{}. Os saves de agora são copiados antes, e depois saem. Se este jogo usa a Steam Cloud, a Steam pode perguntar quais manter: escolha os deste computador.",
        c.text()
    );
    browse_tab::confirm(ui, state, &tr!("Go back to the saves of {}?", "Voltar aos saves de {}?", ago(c.at)), &text, &tr!("Go back", "Voltar"), Pending::Saves(c.n));
}

pub fn restore(ui: &AppWindow, state: &State, n: u64) {
    run(ui, state, move |g| {
        backups::restore(g, n)?;
        Ok(tr!("The saves of that copy are in use.", "Os saves daquela cópia estão em uso."))
    });
}

fn run(ui: &AppWindow, state: &State, what: impl FnOnce(&Game) -> anyhow::Result<String> + Send + 'static) {
    let Some(g) = state.game().cloned() else { return };
    set_progress(ui, tr!("Copying the saves…", "Copiando os saves…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let (msg, err) = what(&g).map_or_else(|e| (format!("{e:#}"), true), |m| (m, false));
        let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, err));
    });
}
