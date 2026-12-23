//! The profile menu of the game page: which list of mods is in use, and changing it.

use super::browse_tab::{self, Pending};
use super::{AppWindow, INSTALL_LOCK, State, log, refresh_mods, set_msg, set_progress};
use crate::games::Game;
use crate::{mods, profiles};
use anyhow::Result;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

pub fn refresh(ui: &AppWindow, g: &Game) {
    let mut names = profiles::names(g);
    ui.set_profile(names[0].clone().into());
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
        let text = tr!("The mods stay installed once; each profile keeps which ones are on. Their settings and your saves are the same in all of them.", "Os mods ficam instalados uma vez só; cada perfil guarda quais estão ligados. As configurações deles e os seus saves são os mesmos em todos.");
        browse_tab::confirm(&ui, &mut st.borrow_mut(), &tr!("New profile", "Perfil novo"), &text, &tr!("Create", "Criar"), Pending::NewProfile);
        ask_name(&ui, "");
        let options = [tr!("With the mods that are on", "Com os mods ligados agora"), tr!("Empty", "Vazio")];
        ui.set_confirm_options(ModelRc::new(VecModel::from(options.map(SharedString::from).to_vec())));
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

/// Removes a mod, asking first when other profiles use it.
pub fn remove_mod(ui: &AppWindow, state: &mut State, id: &str) {
    let Some(g) = state.game().cloned() else { return };
    let others = profiles::with_mod(&g, id);
    if others.is_empty() {
        return remove_now(ui, state, id);
    }
    let name = mods::list(&g).into_iter().find(|m| m.id == id).map_or(id.to_string(), |m| m.name);
    let text = tr!("It is also on in: {}. To keep it there, turn it off here instead.", "Ele também está ligado em: {}. Para manter lá, só desligue ele aqui.", others.join(", "));
    browse_tab::confirm(ui, state, &tr!("Remove {name} from every profile?", "Remover {name} de todos os perfis?"), &text, &tr!("Move to trash", "Mover para a Lixeira"), Pending::RemoveMod(id.into()));
}

pub fn remove_now(ui: &AppWindow, state: &State, id: &str) {
    let Some(g) = state.game() else { return };
    match mods::uninstall(g, id) {
        Ok(name) => set_msg(ui, tr!("{name} was moved to the trash.", "{name} foi para a Lixeira."), false),
        Err(e) => set_msg(ui, tr!("Couldn't remove {id}: {e:#}", "Não deu para remover {id}: {e:#}"), true),
    }
    refresh_mods(ui, state);
}
