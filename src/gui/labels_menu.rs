//! Groups and notes in the list of mods.

use super::browse_tab::{self, Pending};
use super::versions_prompt::{self, Pick};
use super::{AppWindow, ModItem, PickItem, State, refresh_mods, set_msg};
use crate::games::Game;
use crate::labels::{self, Labels};
use crate::{mods, records};
use slint::{ComponentHandle, Model};
use std::cell::RefCell;
use std::rc::Rc;

/// Puts the headers of the groups in the list, each with its mods under it. Mods without a
/// group come first. With a search or a filter on, only groups that have something to show.
pub fn arrange(items: Vec<ModItem>, labels: &Labels, filtered: bool) -> Vec<ModItem> {
    let mut groups: Vec<Vec<ModItem>> = vec![Vec::new(); labels.groups.len()];
    let mut out = Vec::new();
    for mut m in items {
        m.note = labels.notes.get(m.id.as_str()).cloned().unwrap_or_default().into();
        match labels.group_of(&m.id) {
            Some(g) => groups[g].push(m),
            None => out.push(m),
        }
    }
    for (g, inside) in labels.groups.iter().zip(groups) {
        if filtered && inside.is_empty() {
            continue;
        }
        let folded = g.folded && !filtered;
        let on = inside.iter().filter(|m| m.enabled).count();
        out.push(ModItem {
            header: true,
            name: g.name.clone().into(),
            version: tr!("{on} of {}", "{on} de {}", inside.len()).into(),
            folded,
            ..Default::default()
        });
        if !folded {
            out.extend(inside);
        }
    }
    out
}

/// The mods a command of the menu is about: the selected ones, when the click was on one of them.
fn targets(state: &State, id: &str) -> Vec<String> {
    if id.is_empty() || state.selection.ids.contains(id) { state.selection.ids.iter().cloned().collect() } else { vec![id.into()] }
}

fn done(ui: &AppWindow, state: &State, r: anyhow::Result<()>) {
    if let Err(e) = r {
        set_msg(ui, format!("{e:#}"), true);
    }
    refresh_mods(ui, state);
}

/// Answer of the list of groups: one of them, a new one, or none.
pub fn picked(ui: &AppWindow, state: &mut State, ids: Vec<String>, i: usize) {
    let Some(g) = state.game().cloned() else { return };
    let groups = records::load(g.steam.appid).labels.groups;
    match groups.get(i) {
        Some(to) => done(ui, state, labels::set_group(&g, &ids, Some(&to.name))),
        None if i == groups.len() => {
            browse_tab::confirm(ui, state, &tr!("New group", "Grupo novo"), "", &tr!("Create", "Criar"), Pending::NewGroup(ids));
            super::profile_menu::ask_name(ui, "");
        }
        None => done(ui, state, labels::set_group(&g, &ids, None)),
    }
}

pub fn create(ui: &AppWindow, state: &State, ids: &[String]) {
    let Some(g) = state.game() else { return };
    done(ui, state, labels::set_group(g, ids, Some(&ui.get_confirm_value())));
}

pub fn rename(ui: &AppWindow, state: &State, name: &str) {
    let Some(g) = state.game() else { return };
    done(ui, state, labels::rename_group(g, name, &ui.get_confirm_value()));
}

pub fn note(ui: &AppWindow, state: &State, id: &str) {
    let Some(g) = state.game() else { return };
    done(ui, state, labels::set_note(g, id, &ui.get_confirm_value()));
}

fn ask_group(ui: &AppWindow, state: &mut State, g: &Game, id: &str) {
    let ids = targets(state, id);
    let groups = records::load(g.steam.appid).labels.groups;
    let line = |title: String, current: bool| PickItem { title: title.into(), current, ..Default::default() };
    let mut items: Vec<PickItem> = groups.iter().map(|x| line(x.name.clone(), ids.iter().all(|i| x.mods.contains(i)))).collect();
    items.push(line(tr!("New group…", "Grupo novo…"), false));
    if ids.iter().any(|i| groups.iter().any(|x| x.mods.contains(i))) {
        items.push(line(tr!("No group", "Sem grupo"), false));
    }
    let title = if ids.len() == 1 { tr!("Group of the mod", "Grupo do mod") } else { tr!("Group of {} mods", "Grupo de {} mods", ids.len()) };
    versions_prompt::show(ui, state, &title, items, Pick::Group(ids));
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let on = |f: fn(&AppWindow, &mut State, &Game, &str)| {
        let (weak, state) = (ui.as_weak(), state.clone());
        move |text: slint::SharedString| {
            let game = state.borrow().game().cloned();
            if let (Some(ui), Some(g)) = (weak.upgrade(), game) {
                f(&ui, &mut state.borrow_mut(), &g, &text);
            }
        }
    };
    ui.on_group_mod(on(ask_group));
    ui.on_note_mod(on(|ui, state, g, id| {
        let name = mods::list(g).into_iter().find(|m| m.id == id).map_or(id.to_string(), |m| m.name);
        let old = records::load(g.steam.appid).labels.notes.remove(id).unwrap_or_default();
        browse_tab::confirm(ui, state, &tr!("Note on {name}", "Nota em {name}"), "", &tr!("Save", "Salvar"), Pending::Note(id.into()));
        super::profile_menu::ask_name(ui, &old);
    }));
    ui.on_pin_mod(on(|ui, state, g, id| {
        let ids = targets(state, id);
        let pinned = records::load(g.steam.appid).labels.pinned.contains(id);
        done(ui, state, labels::pin(g, &ids, !pinned));
    }));
    ui.on_fold_group(on(|ui, state, g, name| done(ui, state, labels::fold(g, name))));
    ui.on_group_up(on(|ui, state, g, name| done(ui, state, labels::move_group(g, name, -1))));
    ui.on_group_down(on(|ui, state, g, name| done(ui, state, labels::move_group(g, name, 1))));
    ui.on_delete_group(on(|ui, state, g, name| done(ui, state, labels::delete_group(g, name))));
    ui.on_rename_group(on(|ui, state, _, name| {
        browse_tab::confirm(ui, state, &tr!("Rename the group", "Renomear o grupo"), "", &tr!("Rename", "Renomear"), Pending::RenameGroup(name.into()));
        super::profile_menu::ask_name(ui, name);
    }));
}

/// Ids of the mods on the screen, without the headers.
pub fn shown(ui: &AppWindow) -> Vec<String> {
    ui.get_mods().iter().filter(|m| !m.header).map(|m| m.id.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labels::Group;

    #[test]
    fn groups_keep_their_mods_under_the_header() {
        let item = |id: &str, enabled| ModItem { id: id.into(), name: id.into(), enabled, ..Default::default() };
        let group = |name: &str, folded, mods: &[&str]| Group { name: name.into(), folded, mods: mods.iter().map(|m| m.to_string()).collect() };
        let labels = Labels { groups: vec![group("Looks", false, &["b", "d"]), group("Fixes", true, &["a"]), group("Later", false, &[])], notes: [("b".into(), "4K".into())].into(), ..Default::default() };
        let all = || ["a", "b", "c", "d"].iter().map(|i| item(i, *i != "d")).collect::<Vec<_>>();
        let names = |v: &[ModItem]| v.iter().map(|m| m.name.to_string()).collect::<Vec<_>>().join(" ");
        let out = arrange(all(), &labels, false);
        assert_eq!(names(&out), "c Looks b d Fixes Later");
        assert_eq!((out[1].version.as_str(), out[2].note.as_str()), ("1 of 2", "4K"));
        assert_eq!(names(&arrange(all()[..1].to_vec(), &labels, true)), "Fixes a", "a search opens the groups");
    }
}
