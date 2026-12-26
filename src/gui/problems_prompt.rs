//! "Problems": what the mod loader wrote about the last run, on the game's page.

use super::{AppWindow, ProblemItem, State, ago, log, open, refresh_mods, set_msg, versions_prompt};
use crate::games::Game;
use crate::{health, mods, nexus, problems, witcher};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::SystemTime;

fn items(g: &Game, found: &[problems::Problem]) -> Vec<ProblemItem> {
    let mods = mods::list(g);
    found
        .iter()
        .map(|p| {
            let of = problems::of_mod(p, &mods).filter(|m| m.enabled);
            // A newer version, when there is one, is on its page.
            let newer = of.filter(|_| matches!(p.why, problems::Why::Scripts(_))).and_then(|m| m.nexus_key.as_ref()).map(|(d, id)| nexus::mod_page(d, *id));
            ProblemItem { name: p.name.clone().into(), text: p.text().into(), page: p.page().map(String::from).or(newer).unwrap_or_default().into(), id: of.map(|m| m.id.clone()).unwrap_or_default().into(), ..Default::default() }
        })
        .collect()
}

/// What goes on the game's page.
struct Page {
    items: Vec<ProblemItem>,
    link: String,
    note: String,
    log: bool,
}

/// Looks for problems off the UI thread and shows them on the game's page. `since`: when the game was started from
/// here, for a notice about mods that didn't load.
pub fn check(weak: &slint::Weak<AppWindow>, g: Game, since: Option<SystemTime>) {
    let weak = weak.clone();
    std::thread::spawn(move || {
        match health::after_update(&g) {
            Ok(true) => {
                let msg = tr!("{} was updated. If a mod stops working, look for a new version of it.", "{} foi atualizado. Se um mod parar de funcionar, procure uma versão nova dele.", g.steam.name);
                let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, false));
            }
            Ok(false) => {}
            Err(e) => log::line(&format!("update of {}: {e:#}", g.steam.name)),
        }
        let page = if witcher::applies(&g) {
            Some(scripts(&g))
        } else if crate::hades::applies(&g) || crate::me3::is_for(&g) {
            Some(changes(&g))
        } else {
            last_run(&weak, &g, since)
        };
        // After a run without a log of it there is nothing new, but for the files.
        let mut page = page.unwrap_or_else(|| Page { items: Vec::new(), link: String::new(), note: String::new(), log: false });
        let damage = health::check(&g);
        if !damage.is_empty() {
            let link = match damage.len() {
                1 => tr!("1 mod lost files", "1 mod perdeu arquivos"),
                n => tr!("{n} mods lost files", "{n} mods perderam arquivos"),
            };
            page.link = if page.link.is_empty() { link } else { format!("{link} · {}", page.link) };
            let lost = damage.iter().map(|d| ProblemItem { name: d.name.clone().into(), text: d.text().into(), fix: d.id.clone().into(), ..Default::default() });
            page.items = lost.chain(page.items).collect();
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if ui.get_games().row_data(ui.get_current() as usize).is_none_or(|i| i.appid != g.steam.appid as i32) {
                return;
            }
            ui.set_problems_log(page.log);
            ui.set_problems_note(page.note.into());
            ui.set_problems_link(page.link.into());
            // The open dialog keeps what was turned off in it.
            if !ui.get_problems_open() || ui.get_problems().row_count() == 0 {
                ui.set_problems(ModelRc::new(VecModel::from(page.items)));
            }
        });
    });
}

fn last_run(weak: &slint::Weak<AppWindow>, g: &Game, since: Option<SystemTime>) -> Option<Page> {
    let (when, found) = problems::last_run(g)?;
    let failed = found.iter().filter(|p| !p.loaded()).count();
    let link = match (failed, found.len()) {
        (_, 0) => String::new(),
        (0, 1) => tr!("1 mod had errors", "1 mod teve erros"),
        (0, n) => tr!("{n} mods had errors", "{n} mods tiveram erros"),
        (1, _) => tr!("1 mod didn't load", "1 mod não carregou"),
        (n, _) => tr!("{n} mods didn't load", "{n} mods não carregaram"),
    };
    if failed > 0 && since.is_some_and(|s| when >= s) {
        let msg = format!("{}: {link}.", g.steam.name);
        let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, true));
    }
    let secs = when.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let note = tr!("Last run: {}. What you change now shows here after the game runs again.", "Última vez que o jogo abriu: {}. O que você mudar agora aparece aqui depois que o jogo abrir de novo.", ago(secs));
    Some(Page { items: items(g, &found), link, note, log: true })
}

/// The Witcher 3: the mods with scripts that the installed game won't take.
fn scripts(g: &Game) -> Page {
    let found = witcher::check(g);
    let link = match found.len() {
        0 => String::new(),
        1 => tr!("1 mod has a problem", "1 mod tem problema"),
        n => tr!("{n} mods have problems", "{n} mods têm problemas"),
    };
    let note = if found.is_empty() { String::new() } else { tr!("The game compiles the scripts of the mods when it opens. These don't fit the version that is installed, or each other.", "O jogo compila os scripts dos mods quando abre. Estes não combinam com a versão instalada, ou entre si.") };
    Page { items: items(g, &found), link, note, log: false }
}

/// Hades and ELDEN RING: the mods whose changes the app couldn't make, or that another one wins over.
fn changes(g: &Game) -> Page {
    let mut by_mod: Vec<(String, Vec<String>)> = Vec::new();
    for (name, what) in crate::hades::problems(g).into_iter().chain(crate::me3::problems(g)) {
        match by_mod.iter_mut().find(|(n, _)| *n == name) {
            Some((_, l)) => l.push(what),
            None => by_mod.push((name, vec![what])),
        }
    }
    let link = match by_mod.len() {
        0 => String::new(),
        1 => tr!("1 mod has a problem", "1 mod tem problema"),
        n => tr!("{n} mods have problems", "{n} mods têm problemas"),
    };
    let mods = mods::list(g);
    let id = |name: &str| mods.iter().find(|m| m.enabled && m.name == name).map(|m| m.id.clone()).unwrap_or_default();
    let items = by_mod.into_iter().map(|(n, l)| ProblemItem { id: id(&n).into(), name: n.into(), text: (l.join("; ") + ".").into(), ..Default::default() }).collect();
    Page { items, link, note: String::new(), log: false }
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let st = state.clone();
    ui.on_open_log(move || {
        if let Some(f) = st.borrow().game().and_then(problems::log_file) {
            open(&f.to_string_lossy());
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_problem_fix(move |id| {
        if let Some(ui) = weak.upgrade() {
            versions_prompt::again(&ui, &st.borrow(), &id);
        }
    });
    let (weak, st) = (ui.as_weak(), state.clone());
    ui.on_problem_off(move |id| {
        let (Some(ui), st) = (weak.upgrade(), st.borrow()) else { return };
        let Some(g) = st.game() else { return };
        match mods::set_enabled(g, &id, false) {
            Ok(None) => {}
            Ok(Some(w)) => set_msg(&ui, format!("{id}: {w}"), true),
            Err(e) => set_msg(&ui, tr!("Couldn't disable {id}: {e:#}", "Não deu para desligar {id}: {e:#}"), true),
        }
        refresh_mods(&ui, &st);
        let list: Vec<ProblemItem> = ui.get_problems().iter().map(|mut p| {
            if p.id == id {
                p.id = Default::default();
                p.off = true;
            }
            p
        }).collect();
        ui.set_problems(ModelRc::new(VecModel::from(list)));
    });
}
