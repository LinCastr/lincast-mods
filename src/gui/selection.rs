//! Several mods of the list at once: what is selected, and turning them on, off or removing them.

use super::browse_tab::{self, Pending};
use super::{AppWindow, INSTALL_LOCK, State, log, refresh_mods, set_msg, set_progress};
use crate::games::Game;
use crate::{deps, mods, profiles};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Default)]
pub struct Selection {
    pub ids: HashSet<String>,
    /// Where a Shift+click starts from.
    anchor: Option<String>,
}

impl Selection {
    /// A click on a mod. `shown`: the list as it is on the screen. A click without Ctrl or Shift
    /// only matters when something is selected already.
    fn click(&mut self, shown: &[String], id: &str, range: bool) {
        let at = |x: &str| shown.iter().position(|s| s == x);
        if range
            && let Some((a, b)) = self.anchor.as_deref().and_then(at).zip(at(id))
        {
            self.ids.extend(shown[a.min(b)..=a.max(b)].iter().cloned());
            return;
        }
        if !self.ids.remove(id) {
            self.ids.insert(id.into());
        }
        self.anchor = Some(id.into());
    }
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_mod_clicked(move |id, ctrl, shift| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        if !ctrl && !shift && st.selection.ids.is_empty() {
            return;
        }
        let shown = super::labels_menu::shown(&ui);
        st.selection.click(&shown, &id, shift);
        refresh_mods(&ui, &st);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_select_all(move |all| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        st.selection = Selection::default();
        if all {
            st.selection.ids = super::labels_menu::shown(&ui).into_iter().collect();
        }
        refresh_mods(&ui, &st);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_toggle_selected(move |on| {
        let Some(ui) = weak.upgrade() else { return };
        let ids: Vec<String> = st.borrow().selection.ids.iter().cloned().collect();
        ask_switch(&ui, &mut st.borrow_mut(), ids, on);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_toggle_mod(move |id, on| {
        if let Some(ui) = weak.upgrade() {
            ask_switch(&ui, &mut st.borrow_mut(), vec![id.into()], on);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_remove_selected(move || {
        let Some(ui) = weak.upgrade() else { return };
        let ids = st.borrow().selection.ids.iter().cloned().collect();
        ask_remove(&ui, &mut st.borrow_mut(), ids);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_remove_mod(move |id| {
        if let Some(ui) = weak.upgrade() {
            ask_remove(&ui, &mut st.borrow_mut(), vec![id.into()]);
        }
    });
}

/// The names of these mods, one per line.
fn names(list: &[mods::Mod], ids: &[String]) -> String {
    let mut names: Vec<&str> = list.iter().filter(|m| ids.contains(&m.id)).map(|m| m.name.as_str()).collect();
    let more = tr!("and {} more", "e mais {}", names.len().saturating_sub(8));
    if names.len() > 8 {
        names.truncate(8);
        names.push(&more);
    }
    names.join("\n")
}

fn choose(ui: &AppWindow, options: [String; 2]) {
    ui.set_confirm_options(ModelRc::new(VecModel::from(options.map(SharedString::from).to_vec())));
}

/// Turns mods on or off, asking first about the ones that would stop working.
fn ask_switch(ui: &AppWindow, state: &mut State, ids: Vec<String>, on: bool) {
    let Some(g) = state.game().cloned() else { return };
    if on {
        return switch(ui, state, &ids, true);
    }
    let list = mods::list(&g);
    let too = deps::around(&ids, &deps::links(&g), |id| list.iter().any(|m| m.id == id && m.enabled)).need_them;
    if too.is_empty() {
        return switch(ui, state, &ids, false);
    }
    // The switch that was clicked goes back until there is an answer.
    refresh_mods(ui, state);
    let title = match list.iter().find(|m| ids == [m.id.clone()]) {
        Some(m) => tr!("Turn off {}?", "Desligar {}?", m.name),
        None => tr!("Turn off {} mods?", "Desligar {} mods?", ids.len()),
    };
    let text = tr!("Other mods need it, and stop working:\n{}", "Outros mods precisam disso, e param de funcionar:\n{}", names(&list, &too));
    browse_tab::confirm(ui, state, &title, &text, &tr!("Turn off", "Desligar"), Pending::TurnOff(ids, too));
    choose(ui, [tr!("Turn them off too", "Desligar eles também"), tr!("Leave them on", "Deixar ligados")]);
}

pub fn switch(ui: &AppWindow, state: &mut State, ids: &[String], on: bool) {
    let Some(g) = state.game().cloned() else { return };
    let list: Vec<_> = mods::list(&g).into_iter().filter(|m| m.enabled != on && ids.contains(&m.id)).collect();
    if let [m] = list.as_slice() {
        match mods::set_enabled(&g, &m.id, on) {
            Ok(None) => {}
            Ok(Some(w)) => set_msg(ui, format!("{}: {w}", m.name), true),
            Err(e) => set_msg(ui, if on { tr!("Couldn't enable {}: {e:#}", "Não deu para ligar {}: {e:#}", m.name) } else { tr!("Couldn't disable {}: {e:#}", "Não deu para desligar {}: {e:#}", m.name) }, true),
        }
        return refresh_mods(ui, state);
    }
    let done = move |n: usize| if on { tr!("{n} mods enabled.", "{n} mods ligados.") } else { tr!("{n} mods disabled.", "{n} mods desligados.") };
    run(ui, g, list.into_iter().map(|m| (m.id, m.name)).collect(), done, move |g, id| mods::set_enabled(g, id, on));
}

/// Removes mods. One that nothing else depends on goes right away: its button asked already.
fn ask_remove(ui: &AppWindow, state: &mut State, ids: Vec<String>) {
    let Some(g) = state.game().cloned() else { return };
    let list = mods::list(&g);
    let around = deps::around(&ids, &deps::links(&g), |id| list.iter().any(|m| m.id == id && m.enabled));
    let one = if let [id] = ids.as_slice() { list.iter().find(|m| m.id == *id) } else { None };
    let mut parts = Vec::new();
    match one {
        Some(m) => {
            let others = profiles::with_mod(&g, &m.id);
            if !others.is_empty() {
                parts.push(tr!("It is also on in: {}. To keep it there, turn it off here instead.", "Ele também está ligado em: {}. Para manter lá, só desligue ele aqui.", others.join(", ")));
            }
        }
        None => {
            parts.push(names(&list, &ids));
            let elsewhere = ids.iter().filter(|id| !profiles::with_mod(&g, id).is_empty()).count();
            if elsewhere > 0 {
                parts.push(tr!("{elsewhere} of them are also on in other profiles, and leave those too.", "{elsewhere} deles também estão ligados em outros perfis, e saem deles também."));
            }
        }
    }
    if !around.need_them.is_empty() {
        parts.push(tr!("Other mods need it, and stop working:\n{}", "Outros mods precisam disso, e param de funcionar:\n{}", names(&list, &around.need_them)));
    }
    if !around.left_over.is_empty() {
        parts.push(tr!("No other mod needs these:\n{}", "Nenhum outro mod precisa destes:\n{}", names(&list, &around.left_over)));
    }
    if one.is_some() && parts.is_empty() {
        return remove_now(ui, state, ids);
    }
    let title = one.map_or_else(|| tr!("Remove {} mods?", "Remover {} mods?", ids.len()), |m| tr!("Remove {}?", "Remover {}?", m.name));
    let left = !around.left_over.is_empty();
    browse_tab::confirm(ui, state, &title, &parts.join("\n\n"), &tr!("Move to trash", "Mover para a Lixeira"), Pending::Remove(ids, around.left_over));
    if left {
        choose(ui, [tr!("Remove them too", "Remover eles também"), tr!("Keep them", "Manter")]);
        // Some may be there for another reason.
        ui.set_confirm_choice(1);
    }
}

pub fn remove_now(ui: &AppWindow, state: &mut State, ids: Vec<String>) {
    let Some(g) = state.game().cloned() else { return };
    let list: Vec<_> = mods::list(&g).into_iter().filter(|m| ids.contains(&m.id)).collect();
    state.selection = Selection::default();
    if let [m] = list.as_slice() {
        match mods::uninstall(&g, &m.id) {
            Ok(name) => set_msg(ui, tr!("{name} was moved to the trash.", "{name} foi para a Lixeira."), false),
            Err(e) => set_msg(ui, tr!("Couldn't remove {}: {e:#}", "Não deu para remover {}: {e:#}", m.name), true),
        }
        return refresh_mods(ui, state);
    }
    run(ui, g, list.into_iter().map(|m| (m.id, m.name)).collect(), |n| tr!("{n} mods were moved to the trash.", "{n} mods foram para a Lixeira."), |g, id| mods::uninstall(g, id).map(|_| None));
}

/// One mod after the other in a thread, and one notice at the end.
fn run(
    ui: &AppWindow,
    g: Game,
    mods: Vec<(String, String)>,
    done: impl Fn(usize) -> String + Send + 'static,
    each: impl Fn(&Game, &str) -> anyhow::Result<Option<String>> + Send + 'static,
) {
    if mods.is_empty() {
        return;
    }
    set_progress(ui, tr!("Changing {} mods…", "Mudando {} mods…", mods.len()));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let (mut ok, mut bad) = (0, Vec::new());
        for (id, name) in &mods {
            match each(&g, id) {
                Ok(None) => ok += 1,
                Ok(Some(w)) => bad.push(format!("{name}: {w}")),
                Err(e) => bad.push(format!("{name}: {e:#}")),
            }
        }
        let mut msg = done(ok);
        for b in &bad {
            msg += &format!("\n{b}");
        }
        log::line(&msg);
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_nxm_finished(g.steam.appid as i32, msg.into(), !bad.is_empty()));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_select_one_or_a_range() {
        let shown: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let mut s = Selection::default();
        let mut got = |id: &str, range| {
            s.click(&shown, id, range);
            let mut v: Vec<String> = s.ids.iter().cloned().collect();
            v.sort();
            v.concat()
        };
        assert_eq!(got("d", false), "d");
        assert_eq!(got("b", true), "bcd");
        assert_eq!(got("c", false), "bd");
        assert_eq!(got("a", true), "abcd", "from the last one clicked");
    }
}
