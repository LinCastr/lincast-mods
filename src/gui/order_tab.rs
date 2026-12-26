//! The list of who wins (tab "Order"), and dragging in it and in the list of plugins.

use super::{AppWindow, OrderItem, State, refresh_mods, set_msg};
use crate::games::Game;
use crate::{mods, order, plugins};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

pub fn refresh(ui: &AppWindow, g: &Game, contests: &[mods::Contest]) {
    let tables = crate::me3::joins(g);
    ui.set_tables(tables);
    let scripts = tables || crate::witcher::applies(g);
    ui.set_scripts(scripts);
    if scripts {
        ui.set_scripts_join(!crate::records::load(g.steam.appid).apart);
        ui.set_scripts_joined(ModelRc::new(VecModel::from(if tables { crate::me3::list(g) } else { crate::join::list(g) }.into_iter().map(Into::into).collect::<Vec<slint::SharedString>>())));
    }
    if !order::applies(g) {
        ui.set_order(ModelRc::default());
        return;
    }
    let all = mods::list(g);
    let items: Vec<OrderItem> = order::list(g)
        .into_iter()
        .filter_map(|id| {
            let m = all.iter().find(|m| m.id == id)?;
            let over: Vec<&str> = contests.iter().filter(|c| c.winner == m.name).map(|c| c.loser.as_str()).collect();
            let under: Vec<&str> = contests.iter().filter(|c| c.loser == m.name).map(|c| c.winner.as_str()).collect();
            let mut note = Vec::new();
            if !over.is_empty() {
                note.push(tr!("over {}", "por cima de {}", over.join(", ")));
            }
            if !under.is_empty() {
                note.push(tr!("under {}", "por baixo de {}", under.join(", ")));
            }
            Some(OrderItem { id: id.into(), name: m.name.clone().into(), on: m.enabled, note: note.join(" · ").into() })
        })
        .collect();
    ui.set_order(ModelRc::new(VecModel::from(items)));
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_move_mod(move |id, to| {
        let Some(ui) = weak.upgrade() else { return };
        let st = st.borrow();
        let Some(g) = st.game() else { return };
        if let Err(e) = order::move_to(g, &id, to.max(0) as usize) {
            set_msg(&ui, format!("{e:#}"), true);
        }
        refresh_mods(&ui, &st);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_join_scripts(move |on| {
        let Some(ui) = weak.upgrade() else { return };
        let st = st.borrow();
        let Some(g) = st.game() else { return };
        if let Err(e) = crate::join::set(g, on) {
            set_msg(&ui, format!("{e:#}"), true);
        }
        refresh_mods(&ui, &st);
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_move_plugin(move |name, to| {
        let Some(ui) = weak.upgrade() else { return };
        let st = st.borrow();
        let Some(g) = st.game() else { return };
        if let Err(e) = plugins::move_to(g, &name, to.max(0) as usize) {
            set_msg(&ui, tr!("{name} can't go there: {e:#}", "{name} não pode ir para lá: {e:#}"), true);
        }
        super::plugins_tab::refresh(&ui, g);
    });
}
