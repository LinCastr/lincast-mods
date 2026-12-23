//! Several mods of the list at once: what is selected, and turning them on, off or removing them.

use super::browse_tab::{self, Pending};
use super::{AppWindow, INSTALL_LOCK, State, log, refresh_mods, set_progress};
use crate::games::Game;
use crate::{mods, profiles};
use slint::{ComponentHandle, Model};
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
        let shown: Vec<String> = ui.get_mods().iter().map(|m| m.id.to_string()).collect();
        st.selection.click(&shown, &id, shift);
        refresh_mods(&ui, &st);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_select_all(move |all| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        st.selection = Selection::default();
        if all {
            st.selection.ids = ui.get_mods().iter().map(|m| m.id.to_string()).collect();
        }
        refresh_mods(&ui, &st);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_toggle_selected(move |on| {
        let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game().cloned()) else { return };
        let ids = chosen(&g, &st.borrow());
        let ids = ids.into_iter().filter(|m| m.enabled != on).map(|m| (m.id, m.name)).collect();
        let done = move |n: usize| if on { tr!("{n} mods enabled.", "{n} mods ligados.") } else { tr!("{n} mods disabled.", "{n} mods desligados.") };
        run(&ui, g, ids, done, move |g, id| mods::set_enabled(g, id, on));
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_remove_selected(move || {
        let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game().cloned()) else { return };
        let mods = chosen(&g, &st.borrow());
        let mut names: Vec<&str> = mods.iter().take(8).map(|m| m.name.as_str()).collect();
        let more = tr!("and {} more", "e mais {}", mods.len().saturating_sub(8));
        if mods.len() > 8 {
            names.push(&more);
        }
        let mut text = names.join("\n");
        let elsewhere = mods.iter().filter(|m| !profiles::with_mod(&g, &m.id).is_empty()).count();
        if elsewhere > 0 {
            text += &tr!("\n\n{elsewhere} of them are also on in other profiles, and leave those too.", "\n\n{elsewhere} deles também estão ligados em outros perfis, e saem deles também.");
        }
        let title = tr!("Remove {} mods?", "Remover {} mods?", mods.len());
        browse_tab::confirm(&ui, &mut st.borrow_mut(), &title, &text, &tr!("Move to trash", "Mover para a Lixeira"), Pending::RemoveSelected);
    });
}

fn chosen(g: &Game, state: &State) -> Vec<mods::Mod> {
    mods::list(g).into_iter().filter(|m| state.selection.ids.contains(&m.id)).collect()
}

pub fn remove_now(ui: &AppWindow, state: &mut State) {
    let Some(g) = state.game().cloned() else { return };
    let ids = chosen(&g, state).into_iter().map(|m| (m.id, m.name)).collect();
    state.selection = Selection::default();
    run(ui, g, ids, |n| tr!("{n} mods were moved to the trash.", "{n} mods foram para a Lixeira."), |g, id| mods::uninstall(g, id).map(|_| None));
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
