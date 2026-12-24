//! "Files…" of a mod: what it has, whose copy is in use, and turning single files off.

use super::{AppWindow, FileItem, State, refresh_mods, set_msg};
use crate::files::{self, Use};
use crate::mods;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

fn fill(ui: &AppWindow, state: &State) {
    let Some(g) = state.game() else { return };
    let found = match files::list(g, &state.files_of) {
        Ok(f) => f,
        Err(e) => {
            ui.set_files_open(false);
            return set_msg(ui, format!("{e:#}"), true);
        }
    };
    let q = ui.get_files_query().to_lowercase();
    let itself = format!("{}/{}", g.mods_rel(), state.files_of);
    let items: Vec<FileItem> = found
        .list
        .into_iter()
        .filter(|(f, _)| q.is_empty() || f.to_lowercase().contains(&q))
        .map(|(f, used)| FileItem {
            on: used != Use::Off,
            fixed: found.fixed || f == itself,
            note: match used {
                Use::Covered(by) => tr!("{by} replaces it", "{by} substitui este"),
                _ => String::new(),
            }
            .into(),
            path: f.into(),
        })
        .collect();
    ui.set_files_note(if found.fixed { tr!("To turn single files off, the mod has to be on and installed by the app.", "Para desligar arquivos separados, o mod precisa estar ligado e ter sido instalado pelo app.") } else { tr!("A file that is off stays off when the mod is updated.", "Um arquivo desligado continua desligado quando o mod é atualizado.") }.into());
    ui.set_files(ModelRc::new(VecModel::from(items)));
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_show_files(move |id| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        let Some(name) = st.game().and_then(|g| mods::list(g).into_iter().find(|m| m.id == id.as_str())).map(|m| m.name) else { return };
        st.files_of = id.into();
        ui.set_files_title(name.into());
        ui.set_files_query(Default::default());
        ui.set_files_open(true);
        fill(&ui, &st);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_files_search(move || {
        if let Some(ui) = weak.upgrade() {
            fill(&ui, &st.borrow());
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_toggle_file(move |f, on| {
        let Some(ui) = weak.upgrade() else { return };
        let st = st.borrow();
        let Some(g) = st.game() else { return };
        match files::set(g, &st.files_of, &f, on) {
            Ok(None) => {}
            Ok(Some(w)) => set_msg(&ui, w, true),
            Err(e) => set_msg(&ui, format!("{f}: {e:#}"), true),
        }
        fill(&ui, &st);
        refresh_mods(&ui, &st);
    });
}
