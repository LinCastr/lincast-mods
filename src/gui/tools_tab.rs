//! The "Tools" tab: programs that run in the game's Windows.

use super::browse_tab::{self, Pending};
use super::{AppWindow, State, ToolItem, log, set_msg};
use crate::games::Game;
use crate::tools;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;

/// The programs that are open: game and file.
static OPEN: Mutex<Vec<(u32, PathBuf)>> = Mutex::new(Vec::new());

fn open() -> std::sync::MutexGuard<'static, Vec<(u32, PathBuf)>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The programs being downloaded, and for which game.
static GETTING: Mutex<Vec<(u32, &'static str)>> = Mutex::new(Vec::new());

fn getting() -> std::sync::MutexGuard<'static, Vec<(u32, &'static str)>> {
    GETTING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Downloads one of the programs the app offers.
fn get(ui: &AppWindow, g: &Game, name: &str) {
    let Some(o) = tools::offers(g).into_iter().find(|o| o.name == name) else { return };
    let at = (g.steam.appid, o.name);
    if getting().contains(&at) {
        return;
    }
    getting().push(at);
    refresh(ui, g);
    let (weak, g) = (ui.as_weak(), g.clone());
    std::thread::spawn(move || {
        let mut last = u64::MAX;
        let mut progress = |n: u64, total: u64| {
            let percent = (n * 100).checked_div(total).unwrap_or(0);
            if std::mem::replace(&mut last, percent) != percent {
                let txt = tr!("Downloading {}… {percent}%", "Baixando {}… {percent}%", o.name);
                let _ = weak.upgrade_in_event_loop(move |ui| super::set_progress(&ui, txt));
            }
        };
        let r = tools::get(&g, &o, &mut progress).map(|t| tr!("{} is ready to run.", "O {} está pronto para abrir.", t.name));
        getting().retain(|x| *x != at);
        let _ = weak.upgrade_in_event_loop(|ui| super::set_progress(&ui, ""));
        done(weak, at.0, r);
    });
}

pub fn refresh(ui: &AppWindow, g: &Game) {
    ui.set_has_tools(tools::applies(g));
    if ui.get_game_tab() != 5 {
        return;
    }
    if !ui.get_has_tools() {
        return ui.set_game_tab(0);
    }
    let mut items: Vec<ToolItem> = tools::list(g)
        .into_iter()
        .map(|t| {
            let args = tools::join(&t.args);
            ToolItem {
                running: open().iter().any(|(a, p)| *a == g.steam.appid && *p == t.path),
                missing: !t.path.is_file(),
                place: if args.is_empty() { t.place(g) } else { format!("{}  {args}", t.place(g)) }.into(),
                name: t.name.into(),
                found: t.found,
                offer: false,
            }
        })
        .collect();
    items.extend(tools::offers(g).into_iter().map(|o| ToolItem {
        running: getting().contains(&(g.steam.appid, o.name)),
        place: o.what.into(),
        name: o.name.into(),
        offer: true,
        ..Default::default()
    }));
    ui.set_tools(ModelRc::new(VecModel::from(items)));
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_open_tools(move || {
        if let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game()) {
            refresh(&ui, g);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_run_tool(move |i| {
        if let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game()) {
            run(&ui, g, i as usize);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_get_tool(move |name| {
        if let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game()) {
            get(&ui, g, &name);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_add_tool(move || {
        let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game().cloned()) else { return };
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let file = rfd::FileDialog::new()
                .set_title(tr!("Choose the program", "Escolha o programa"))
                .set_directory(g.dir())
                .add_filter(tr!("Windows programs", "Programas de Windows"), &["exe", "EXE", "bat"])
                .add_filter(tr!("All files", "Todos os arquivos"), &["*"])
                .pick_file();
            if let Some(f) = file {
                done(weak, g.steam.appid, tools::add(&g, &f, None).map(|_| String::new()));
            }
        });
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_remove_tool(move |i| {
        let (Some(ui), Some(g)) = (weak.upgrade(), st.borrow().game().cloned()) else { return };
        if let Some(t) = tools::list(&g).get(i as usize) {
            done(ui.as_weak(), g.steam.appid, tools::remove(&g, &t.path).map(|()| String::new()));
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_tool_options(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = st.borrow_mut();
        let Some(t) = st.game().and_then(|g| tools::list(g).into_iter().nth(i as usize)) else { return };
        let text = tr!("What goes after the program's name when it starts. Quotes around a value with spaces.", "O que vai depois do nome do programa quando ele abre. Aspas em volta de um valor com espaços.");
        browse_tab::confirm(&ui, &mut st, &tr!("Options of {}", "Opções do {}", t.name), &text, &tr!("Save", "Salvar"), Pending::ToolOptions(t.path));
        super::profile_menu::ask_name(&ui, &tools::join(&t.args));
    });
}

pub fn set_options(ui: &AppWindow, state: &State, path: PathBuf) {
    let Some(g) = state.game() else { return };
    done(ui.as_weak(), g.steam.appid, tools::add(g, &path, Some(tools::split(&ui.get_confirm_value()))).map(|_| String::new()));
}

fn run(ui: &AppWindow, g: &Game, i: usize) {
    let Some(t) = tools::list(g).into_iter().nth(i) else { return };
    let at = (g.steam.appid, t.path.clone());
    if open().contains(&at) {
        return;
    }
    open().push(at.clone());
    refresh(ui, g);
    let (weak, g) = (ui.as_weak(), g.clone());
    std::thread::spawn(move || {
        let made = tools::run(&g, &t);
        open().retain(|o| *o != at);
        let msg = made.map(|m| match m.len() {
            0 => String::new(),
            1 => tr!("{} made 1 file. It is in the list as a mod.", "{} criou 1 arquivo. Ele está na lista como um mod.", t.name),
            n => tr!("{} made {n} files. They are in the list as a mod.", "{} criou {n} arquivos. Eles estão na lista como um mod.", t.name),
        });
        done(weak, at.0, msg);
    });
}

/// Says how it went and reads the lists again, when the game is still the open one.
fn done(weak: slint::Weak<AppWindow>, appid: u32, r: anyhow::Result<String>) {
    let (msg, err) = r.map_or_else(|e| (format!("{e:#}"), true), |m| (m, false));
    if !msg.is_empty() {
        log::line(&msg);
    }
    let _ = weak.upgrade_in_event_loop(move |ui| {
        if !msg.is_empty() {
            set_msg(&ui, msg, err);
        }
        ui.invoke_tools_changed(appid as i32);
    });
}
