//! The profile menu of the game page: which list of mods is in use, and changing it.

use super::browse_tab::{self, Pending};
use super::versions_prompt::{self, Pick};
use super::{AppWindow, INSTALL_LOCK, PickItem, State, copy_text, log, refresh_mods, set_msg, set_progress};
use crate::games::Game;
use crate::sets::{self, What};
use crate::{profile_code, profiles, records};
use anyhow::Result;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

pub fn refresh(ui: &AppWindow, g: &Game) {
    let own = records::load(g.steam.appid).own;
    let state = |w| if !sets::known(g, w) { -1 } else { (own.of(w) != 0) as i32 };
    ui.set_own_settings(state(What::Settings));
    ui.set_own_saves(state(What::Saves));
    ui.set_profile_in_menu(profiles::in_menu(g));
    let mut names = profiles::names(g);
    ui.set_profile(names[0].clone().into());
    ui.set_has_collections(!crate::records::load(g.steam.appid).collections.is_empty());
    names.sort_by_key(|n| n.to_lowercase());
    ui.set_profile_names(ModelRc::new(VecModel::from(names.into_iter().map(SharedString::from).collect::<Vec<_>>())));
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_pick_profile(move |name| {
        if let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game().cloned())
            && name != ui.get_profile()
        {
            change(&ui, g, move |g| profiles::switch_to(g, &name));
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_new_profile(move || {
        let Some(ui) = weak.upgrade() else { return };
        let text = tr!("The mods stay installed once; each profile keeps which ones are on. Their settings and your saves are the same in all of them, until you give a profile its own in this menu.", "Os mods ficam instalados uma vez só; cada perfil guarda quais estão ligados. As configurações deles e os seus saves são os mesmos em todos, até você dar ao perfil os dele neste menu.");
        browse_tab::confirm(&ui, &mut st.borrow_mut(), &tr!("New profile", "Perfil novo"), &text, &tr!("Create", "Criar"), Pending::NewProfile);
        ask_name(&ui, "");
        let options = [tr!("With the mods that are on", "Com os mods ligados agora"), tr!("Empty", "Vazio")];
        ui.set_confirm_options(ModelRc::new(VecModel::from(options.map(SharedString::from).to_vec())));
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_share_profile(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        let Some(code) = st.game().map(by_code) else { return };
        let mut text = tr!("The list of the mods that are on, for another person to import.", "A lista dos mods ligados, para outra pessoa importar.");
        if code {
            text += &tr!(" A code is kept by Thunderstore, and works in r2modman too; whoever has it can see the settings that go along.", " O código fica guardado na Thunderstore e também funciona no r2modman; quem tiver ele consegue ver as configurações que vão junto.");
        }
        browse_tab::confirm(&ui, &mut st, &tr!("Share the profile {}", "Compartilhar o perfil {}", ui.get_profile()), &text, &if code { tr!("Share", "Compartilhar") } else { tr!("Save to a file", "Salvar em arquivo") }, Pending::Share);
        if code {
            let options = [tr!("Code", "Código"), tr!("Code without settings", "Código sem configurações"), tr!("File", "Arquivo")];
            ui.set_confirm_options(ModelRc::new(VecModel::from(options.map(SharedString::from).to_vec())));
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_merge_profile(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        let Some(mut names) = st.game().map(profiles::names) else { return };
        let title = tr!("Turn on in {} the mods of…", "Ligar em {} os mods de…", names.remove(0));
        let items = names.iter().map(|n| PickItem { title: n.into(), ..Default::default() }).collect();
        versions_prompt::show(&ui, &mut st, &title, items, Pick::Merge(names));
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_toggle_menu_entry(move || {
        let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game().cloned()) else { return };
        let on = !profiles::in_menu(&g);
        match profiles::set_in_menu(&g, on) {
            Ok(()) if on => set_msg(&ui, tr!("{} ({}) is in the applications menu. It opens the game with this profile.", "{} ({}) está no menu de aplicativos. Ele abre o jogo com este perfil.", g.steam.name, ui.get_profile()), false),
            Ok(()) => set_msg(&ui, tr!("Taken off the applications menu.", "Tirado do menu de aplicativos."), false),
            Err(e) => set_msg(&ui, format!("{e:#}"), true),
        }
        refresh(&ui, &g);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_copy_mod_list(move || {
        let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game().cloned()) else { return };
        let weak = ui.as_weak();
        // The name of the game on Thunderstore may have to be asked.
        std::thread::spawn(move || {
            let copied = copy_text(&crate::mods::as_text(&g));
            let _ = weak.upgrade_in_event_loop(move |ui| {
                set_msg(&ui, if copied { tr!("List of mods copied.", "Lista de mods copiada.") } else { tr!("Couldn't copy: install wl-clipboard or xclip.", "Não deu para copiar: instale o wl-clipboard ou o xclip.") }, !copied);
            });
        });
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_show_collections(move || {
        if let Some(ui) = weak.upgrade() {
            super::import_list::list(&ui, &mut st.borrow_mut());
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_own_set(move |what, on| {
        if let Some(ui) = weak.upgrade() {
            ask_own(&ui, &mut st.borrow_mut(), if what == "saves" { What::Saves } else { What::Settings }, on);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_rename_profile(move || {
        let Some(ui) = weak.upgrade() else { return };
        let name = ui.get_profile();
        browse_tab::confirm(&ui, &mut st.borrow_mut(), &tr!("Rename the profile", "Renomear o perfil"), "", &tr!("Rename", "Renomear"), Pending::RenameProfile(name.to_string()));
        ask_name(&ui, &name);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_delete_profile(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        let Some(names) = st.game().map(profiles::names).filter(|n| n.len() > 1) else { return };
        let text = tr!("Its mods stay installed. The game goes to the profile {}.", "Os mods dele continuam instalados. O jogo passa para o perfil {}.", names[1]);
        browse_tab::confirm(&ui, &mut st, &tr!("Delete the profile {}?", "Apagar o perfil {}?", names[0]), &text, &tr!("Delete", "Apagar"), Pending::DeleteProfile(names[0].clone()));
    });
}

/// Asks before a profile gets or loses its own settings or saves.
fn ask_own(ui: &AppWindow, state: &mut State, what: What, on: bool) {
    let name = ui.get_profile();
    let (title, text, button) = match (what, on) {
        (What::Settings, true) => (
            tr!("Settings only for {name}?", "Configurações só para {name}?"),
            tr!("They start as a copy of the ones in use. Changes made in this profile stay in it.", "Elas começam como uma cópia das que estão em uso. O que mudar neste perfil fica só nele."),
            tr!("Use its own", "Usar próprias"),
        ),
        (What::Saves, true) => (
            tr!("Saves only for {name}?", "Saves só para {name}?"),
            tr!("They start as a copy of the ones in use. Turn off the Steam Cloud for this game first (Properties › General in Steam), or it will mix the saves of the profiles.", "Eles começam como uma cópia dos que estão em uso. Antes, desligue a Steam Cloud deste jogo (Propriedades › Geral na Steam), senão ela mistura os saves dos perfis."),
            tr!("Use its own", "Usar próprios"),
        ),
        (What::Settings, false) => (
            tr!("Go back to the shared settings?", "Voltar às configurações compartilhadas?"),
            tr!("The settings that only {name} has go to the trash.", "As configurações que só {name} tem vão para a Lixeira."),
            tr!("Go back", "Voltar"),
        ),
        (What::Saves, false) => (
            tr!("Go back to the shared saves?", "Voltar aos saves compartilhados?"),
            tr!("The saves that only {name} has go to the trash.", "Os saves que só {name} tem vão para a Lixeira."),
            tr!("Go back", "Voltar"),
        ),
    };
    browse_tab::confirm(ui, state, &title, &text, &button, Pending::Own(what, on));
}

pub fn own(ui: &AppWindow, state: &State, what: What, on: bool) {
    let Some(g) = state.game() else { return };
    if let Err(e) = sets::set_own(g, what, on) {
        set_msg(ui, format!("{e:#}"), true);
    }
    refresh_mods(ui, state);
}

/// "Share…": a code or a file with the mods that are on.
pub fn share(ui: &AppWindow, state: &State) {
    let Some(g) = state.game().cloned() else { return };
    // Without a Thunderstore community there is only the file.
    let choice = if by_code(&g) { ui.get_confirm_choice() } else { 2 };
    ui.set_busy(true);
    set_progress(ui, tr!("Preparing the profile…", "Preparando o perfil…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let run = || -> Result<String> {
            let (list, data) = profile_code::export(&g, choice != 1)?;
            let mut msg = if choice == 2 {
                let name: String = list.name.chars().map(|c| if c == '/' { '-' } else { c }).collect();
                let Some(at) = rfd::FileDialog::new().set_title(tr!("Save the profile", "Salvar o perfil")).set_file_name(format!("{name}.r2z")).save_file() else { return Ok(String::new()) };
                std::fs::write(&at, data)?;
                tr!("Saved: {}", "Salvo: {}", at.display())
            } else {
                let code = profile_code::upload(&data)?;
                if copy_text(&code) { tr!("Code copied: {code}", "Código copiado: {code}") } else { tr!("Code: {code}", "Código: {code}") }
            };
            if !list.others.is_empty() {
                msg += &tr!(". Left out, the app doesn't know where they came from: {}", ". Ficaram de fora, o app não sabe de onde vieram: {}", list.others.join(", "));
            }
            Ok(msg)
        };
        let (msg, err) = run().map_or_else(|e| (tr!("Not shared: {e:#}", "Não compartilhado: {e:#}"), true), |m| (m, false));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            set_progress(&ui, "");
            if !msg.is_empty() {
                set_msg(&ui, msg, err);
            }
        });
    });
}

pub fn merge(ui: &AppWindow, state: &State, name: String) {
    if let Some(g) = state.game().cloned() {
        change(ui, g, move |g| profiles::merge(g, &name));
    }
}

fn by_code(g: &Game) -> bool {
    crate::thunderstore::community_cached(&g.steam).is_some() && g.loader != crate::games::Loader::Files
}

pub fn ask_name(ui: &AppWindow, name: &str) {
    ui.set_confirm_value(name.into());
    ui.set_confirm_input(true);
}

/// Runs a change of profile in a thread: it may move thousands of files.
fn change(ui: &AppWindow, g: Game, run: impl FnOnce(&Game) -> Result<Option<String>> + Send + 'static) {
    set_progress(ui, tr!("Changing the profile…", "Trocando o perfil…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let (msg, err) = match run(&g) {
            Ok(None) => (tr!("Profile in use: {}", "Perfil em uso: {}", profiles::names(&g)[0]), false),
            Ok(Some(w)) => (tr!("Profile in use: {}, but {w}", "Perfil em uso: {}, mas {w}", profiles::names(&g)[0]), true),
            Err(e) => (tr!("The profile didn't change: {e:#}", "O perfil não mudou: {e:#}"), true),
        };
        log::line(&msg);
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_nxm_finished(g.steam.appid as i32, msg.into(), err));
    });
}

/// The dialogs of this menu were accepted.
pub fn create(ui: &AppWindow, state: &State) {
    let (name, empty) = (ui.get_confirm_value(), ui.get_confirm_choice() == 1);
    if let Some(g) = state.game().cloned() {
        change(ui, g, move |g| profiles::create(g, &name, empty));
    }
}

pub fn rename(ui: &AppWindow, state: &State, name: &str) {
    let Some(g) = state.game() else { return };
    if let Err(e) = profiles::rename(g, name, &ui.get_confirm_value()) {
        set_msg(ui, tr!("Not renamed: {e:#}", "Não renomeado: {e:#}"), true);
    }
    refresh(ui, g);
}

pub fn delete(ui: &AppWindow, state: &State, name: String) {
    if let Some(g) = state.game().cloned() {
        change(ui, g, move |g| profiles::delete(g, &name));
    }
}
