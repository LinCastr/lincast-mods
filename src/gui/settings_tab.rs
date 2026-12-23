//! The "Mod settings" tab: the settings files of the mods, one value per line.

use super::versions_prompt::{self, Pick};
use super::{AppWindow, PickItem, SettingFile, SettingItem, State, open, set_msg};
use crate::games::Game;
use crate::mod_settings::{self as settings, Entry, Kind};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// The tab is only there for games that have something to show in it.
pub fn refresh(ui: &AppWindow, g: &Game) {
    ui.set_has_mod_settings(settings::any(g));
    if ui.get_game_tab() == 4 {
        if ui.get_has_mod_settings() { fill_files(ui, g) } else { ui.set_game_tab(0) }
    }
}

fn fill_files(ui: &AppWindow, g: &Game) {
    let files = settings::files(g);
    let now = ui.get_setting_file().to_string();
    if !files.iter().any(|f| f.path == now) {
        ui.set_setting_file(files.first().map(|f| f.path.clone()).unwrap_or_default().into());
    }
    let q = ui.get_setting_query().to_lowercase();
    let shown = files.into_iter().filter(|f| q.is_empty() || f.name.to_lowercase().contains(&q) || f.path.to_lowercase().contains(&q));
    let items: Vec<SettingFile> = shown.map(|f| SettingFile { path: f.path.into(), name: f.name.into() }).collect();
    ui.set_setting_files(ModelRc::new(VecModel::from(items)));
    if ui.get_setting_file() != now.as_str() || ui.get_settings().row_count() == 0 {
        fill(ui, g);
    }
}

fn item(i: usize, e: &Entry, first: bool) -> SettingItem {
    let hint = match &e.kind {
        Kind::Number(_, Some((a, b))) => tr!("from {a} to {b}", "de {a} a {b}"),
        _ => String::new(),
    };
    SettingItem {
        index: i as i32,
        section: if first { e.section.clone() } else { String::new() }.into(),
        key: e.key.clone().into(),
        help: e.help.clone().into(),
        kind: match e.kind {
            Kind::Bool => 0,
            Kind::Choice(_) => 2,
            _ => 1,
        },
        on: e.value.eq_ignore_ascii_case("true"),
        changed: e.default.as_ref().is_some_and(|d| *d != e.value),
        default: e.default.clone().unwrap_or_default().into(),
        hint: hint.into(),
        value: e.value.clone().into(),
    }
}

fn fill(ui: &AppWindow, g: &Game) {
    let path = ui.get_setting_file().to_string();
    let entries = if path.is_empty() { Ok(Vec::new()) } else { settings::read(g, &path) };
    let (all, note) = match entries {
        Ok(a) if a.is_empty() => (a, tr!("The app found nothing it can change in this file.", "O app não achou nada que possa mudar neste arquivo.")),
        Ok(a) => (a, String::new()),
        Err(e) => (Vec::new(), format!("{e:#}")),
    };
    let mut section = None;
    let items: Vec<SettingItem> = all
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let first = section.replace(&e.section) != Some(&e.section);
            item(i, e, first)
        })
        .collect();
    ui.set_setting_note(note.into());
    ui.set_settings(ModelRc::new(VecModel::from(items)));
}

/// Writes a value and reads the file again; only its line changes on the screen, so the list
/// stays where it was.
fn put(ui: &AppWindow, g: &Game, i: usize, value: &str) {
    let path = ui.get_setting_file().to_string();
    let result = settings::read(g, &path).and_then(|all| {
        let e = all.get(i).ok_or_else(|| anyhow::anyhow!(tr!("the file changed; open it again", "o arquivo mudou; abra de novo")))?;
        settings::set(g, &path, i, &e.section, &e.key, value)
    });
    if let Err(e) = result {
        set_msg(ui, format!("{e:#}"), true);
    }
    let rows = ui.get_settings();
    match (settings::read(g, &path), rows.row_data(i)) {
        (Ok(all), Some(old)) if all.len() == rows.row_count() => {
            rows.set_row_data(i, item(i, &all[i], !old.section.is_empty()));
        }
        _ => fill(ui, g),
    }
}

/// Answer of the list of accepted values.
pub fn picked(ui: &AppWindow, state: &State, i: usize, value: &str) {
    if let Some(g) = state.game() {
        put(ui, g, i, value);
    }
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let on = |f: fn(&AppWindow, &Game)| {
        let (weak, st) = (ui.as_weak(), state.clone());
        move || {
            if let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game()) {
                f(&ui, g);
            }
        }
    };
    ui.on_open_mod_settings(on(|ui, g| {
        ui.set_settings(ModelRc::default());
        fill_files(ui, g);
    }));
    ui.on_setting_search(on(fill_files));
    ui.on_show_setting_file(on(fill));
    ui.on_open_setting_file(on(|ui, g| open(&g.dir().join(ui.get_setting_file().as_str()).to_string_lossy())));
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_change_setting(move |i, value| {
        if let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game()) {
            put(&ui, g, i as usize, &value);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_pick_setting(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        let path = ui.get_setting_file().to_string();
        let Some(e) = st.game().and_then(|g| settings::read(g, &path).ok()).and_then(|a| a.into_iter().nth(i as usize)) else { return };
        let Kind::Choice(all) = e.kind else { return };
        let items = all.iter().map(|v| PickItem { title: v.into(), current: *v == e.value, ..Default::default() }).collect();
        versions_prompt::show(&ui, &mut st, &e.key, items, Pick::Setting(i as usize, all));
    });
}
