//! "Versions…" of a mod: picks another version from its page or from the files kept.

use super::{AppWindow, PickItem, State, browse_tab, date, download_and_install, install_package, open_download, replace_prompt, set_msg, set_progress};
use crate::games::Game;
use crate::records::NexusSource;
use crate::thunderstore::PackageRef;
use crate::versions::{self, From, Version};
use crate::{collections, downloads, mods, nexus};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// What the list of choices is for.
pub enum Pick {
    Version(u32, Vec<Version>),
    /// The group of these mods.
    Group(Vec<String>),
    /// The profile whose mods come to this one.
    Merge(Vec<String>),
    /// The collection to update or finish.
    Collection(Vec<collections::Link>),
    /// A list of Wabbajack's gallery.
    Gallery(Vec<crate::gallery::Entry>),
    /// A copy of the saves; the first row makes one.
    Saves(Vec<crate::backups::Copy>),
    /// A value for this setting.
    Setting(usize, Vec<String>),
    /// A filter of the search on the Nexus.
    Filter(usize, Vec<String>),
}

pub fn show(ui: &AppWindow, state: &mut State, title: &str, items: Vec<PickItem>, pick: Pick) {
    ui.set_pick_title(title.into());
    ui.set_pick_items(ModelRc::new(VecModel::from(items)));
    state.pick = Some(pick);
    ui.set_pick_open(true);
}

fn row(v: &Version) -> PickItem {
    let mut detail = Vec::new();
    if !v.name.is_empty() {
        detail.push(v.name.clone());
    }
    if v.date > 0 {
        detail.push(date(v.date));
    }
    if matches!(v.from, From::Nexus { whole: false, .. }) {
        detail.push(tr!("extra file", "arquivo extra"));
    }
    if v.kept.is_some() {
        detail.push(tr!("already downloaded", "já baixado"));
    }
    PickItem { title: v.number.clone().into(), detail: detail.join(" · ").into(), current: v.installed }
}

pub fn ask(ui: &AppWindow, state: &State, id: &str) {
    let Some(game) = state.game().cloned() else { return };
    let Some(m) = mods::list(&game).into_iter().find(|m| m.id == id) else { return };
    set_progress(ui, tr!("Looking for versions of {}…", "Procurando versões de {}…", m.name));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = versions::list(&game, &m);
        let (appid, name) = (game.steam.appid as i32, m.name);
        let _ = weak.upgrade_in_event_loop(move |ui| match found {
            Ok(v) => ui.invoke_versions_found(appid, tr!("Versions of {name}", "Versões de {name}").into(), serde_json::to_string(&v).unwrap_or_default().into()),
            Err(e) => set_msg(&ui, format!("{name}: {e:#}"), true),
        });
    });
}

/// "What changed…": the words of the author, and the button to update.
fn ask_news(ui: &AppWindow, state: &State, id: &str) {
    let Some(game) = state.game().cloned() else { return };
    let Some(m) = mods::list(&game).into_iter().find(|m| m.id == id) else { return };
    let new = super::update_key(&m).and_then(|k| state.updates.get(&(game.steam.appid, k))).cloned().unwrap_or_default();
    set_progress(ui, tr!("Reading what changed in {}…", "Lendo o que mudou em {}…", m.name));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let text = match crate::news::since(&m, Some(&new)) {
            Ok(l) if l.is_empty() => Ok(tr!("The author wrote nothing about this version.", "O autor não escreveu nada sobre esta versão.")),
            r => r.map(|l| l.join("\n")),
        };
        let title = format!("{}: {} → {new}", m.name, m.version.as_deref().unwrap_or("?"));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            set_progress(&ui, "");
            match text {
                Ok(t) => ui.invoke_news_found(m.id.into(), title.into(), t.into()),
                Err(e) => set_msg(&ui, format!("{}: {e:#}", m.name), true),
            }
        });
    });
}

/// Installs the version that is installed, to put its files back.
pub fn again(ui: &AppWindow, state: &State, id: &str) {
    let Some(game) = state.game().cloned() else { return };
    let Some(m) = mods::list(&game).into_iter().find(|m| m.id == id) else { return };
    let from = match (&m.ts_key, &m.nexus) {
        (Some((ns, n)), _) => From::Package(PackageRef { namespace: ns.clone(), name: n.clone(), version: m.version.clone() }),
        (_, Some(s)) => From::Nexus { source: s.clone(), whole: false },
        _ => return set_msg(ui, tr!("The app doesn't know where {} came from: install its file again.", "O app não sabe de onde veio {}: instale o arquivo dele de novo.", m.name), true),
    };
    let kept = m.nexus.as_ref().and_then(|s| downloads::kept(&s.domain, s.mod_id).into_iter().find(|k| k.0.file_id == s.file_id)).map(|k| k.1);
    install(ui, state, game.steam.appid, Version { number: String::new(), name: String::new(), date: 0, from, installed: true, kept });
}

fn install(ui: &AppWindow, state: &State, appid: u32, v: Version) {
    let Some(game) = state.games.iter().find(|g| g.steam.appid == appid).cloned() else { return };
    let (source, whole) = match v.from {
        From::Package(p) => {
            set_progress(ui, tr!("Installing {}…", "Instalando {}…", p.versioned()));
            return install_package(ui, p, Some(game), Vec::new(), false);
        }
        From::Nexus { source, whole } => (source, whole),
    };
    if let Some(path) = v.kept {
        let name = mods::list(&game).into_iter().find(|m| m.nexus_key.as_ref().is_some_and(|k| k.1 == source.mod_id && k.0 == source.domain)).map(|m| m.name);
        let job = replace_prompt::Job::Archive { path, name, nexus: Some(source), choices: None, fresh: whole, get: false };
        return replace_prompt::run(ui, state, appid, vec![job], false);
    }
    if whole {
        downloads::want_fresh(&source);
    }
    let weak = ui.as_weak();
    set_progress(ui, tr!("Downloading…", "Baixando…"));
    std::thread::spawn(move || get(weak, game, source));
}

/// Downloads and installs a file, or opens its page on the Nexus when the account isn't Premium.
/// Not for the window's thread.
pub fn get(weak: slint::Weak<AppWindow>, game: Game, source: NexusSource) {
    if super::nexus_get::direct(&source.domain) {
        let link = nexus::NxmLink { domain: source.domain, mod_id: source.mod_id, file_id: source.file_id, key: None, expires: None };
        let id = downloads::add(game.steam.appid, &game.steam.name, link);
        return download_and_install(weak, game, id, false);
    }
    open_download(&collections::page(&collections::Item { domain: source.domain, mod_id: source.mod_id, file_id: source.file_id, name: String::new(), optional: false }));
    let _ = weak.upgrade_in_event_loop(|ui| {
        set_msg(&ui, tr!("Click the download button on the page that opened: this version comes back here and installs.", "Clique no botão de download da página que abriu: esta versão volta para cá e instala."), false);
    });
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_show_versions(move |id| {
        if let Some(ui) = weak.upgrade() {
            ask(&ui, &st.borrow(), &id);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_show_news(move |id| {
        if let Some(ui) = weak.upgrade() {
            ask_news(&ui, &st.borrow(), &id);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_news_found(move |id, title, text| {
        // Another dialog opened meanwhile.
        if let Some(ui) = weak.upgrade().filter(|ui| !ui.get_confirm_open()) {
            browse_tab::confirm(&ui, &mut st.borrow_mut(), &title, &text, &tr!("Update", "Atualizar"), browse_tab::Pending::Update(id.into()));
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_versions_found(move |appid, title, json| {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_progress(Default::default());
        let list: Vec<Version> = serde_json::from_str(&json).unwrap_or_default();
        let items = list.iter().map(row).collect();
        show(&ui, &mut st.borrow_mut(), &title, items, Pick::Version(appid as u32, list));
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_picked(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_pick_open(false);
        let pick = st.borrow_mut().pick.take();
        match pick {
            Some(Pick::Version(appid, mut list)) if (i as usize) < list.len() => install(&ui, &st.borrow(), appid, list.swap_remove(i as usize)),
            Some(Pick::Group(ids)) => super::labels_menu::picked(&ui, &mut st.borrow_mut(), ids, i as usize),
            Some(Pick::Merge(names)) if (i as usize) < names.len() => super::profile_menu::merge(&ui, &st.borrow(), names[i as usize].clone()),
            Some(Pick::Collection(mut all)) if (i as usize) < all.len() => super::import_list::collection(&ui, &mut st.borrow_mut(), all.swap_remove(i as usize)),
            Some(Pick::Gallery(mut all)) if (i as usize) < all.len() => super::import_list::gallery_picked(&ui, &st.borrow(), all.swap_remove(i as usize)),
            Some(Pick::Saves(all)) => super::saves_menu::picked(&ui, &mut st.borrow_mut(), &all, i as usize),
            Some(Pick::Setting(row, all)) if (i as usize) < all.len() => super::settings_tab::picked(&ui, &st.borrow(), row, &all[i as usize]),
            Some(Pick::Filter(which, values)) => super::browse_tab::set_filter(&ui, &mut st.borrow_mut(), which, values, i as usize),
            _ => {}
        }
    });
}
