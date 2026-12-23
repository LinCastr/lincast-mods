//! "Import a list": a profile code from r2modman or the Thunderstore app, or a collection of
//! the Nexus (which also arrives as a link from the site).

use super::browse_tab::{self, Pending};
use super::{AppWindow, INSTALL_LOCK, State, replace_prompt, set_msg, set_progress};
use crate::collections::{self, Collection, Item, Link};
use crate::games::Game;
use crate::{downloads, install, log, nexus, profile_code};
use slint::ComponentHandle;
use std::collections::VecDeque;
use std::sync::Mutex;

pub fn ask(ui: &AppWindow, state: &mut State) {
    let Some(g) = state.game() else { return };
    let title = tr!("Import a list of mods into {}", "Importar uma lista de mods para o {}", g.steam.name);
    let text = tr!("Paste a profile code (r2modman, Thunderstore app) or the address of a Nexus collection.", "Cole um código de perfil (r2modman, app da Thunderstore) ou o endereço de uma coleção do Nexus.");
    browse_tab::confirm(ui, state, &title, &text, &tr!("Import", "Importar"), Pending::Import);
    ui.set_confirm_value(Default::default());
    ui.set_confirm_input(true);
}

/// The dialog was accepted.
pub fn run(ui: &AppWindow, state: &mut State, value: &str) {
    if let Some(link) = collections::parse(value) {
        return collection(ui, state, link);
    }
    let Some(game) = state.game().cloned() else { return };
    let value = value.trim().to_string();
    if profile_code::is_code(&value) {
        return profile(ui, game, value);
    }
    set_msg(ui, tr!("This is neither a profile code nor the address of a collection.", "Isto não é um código de perfil nem o endereço de uma coleção."), true);
}

fn profile(ui: &AppWindow, game: Game, code: String) {
    set_progress(ui, tr!("Reading the profile…", "Lendo o perfil…"));
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let result = profile_code::fetch(&code).and_then(|p| {
            let r = profile_code::install(&game, &p, |step| {
                let txt = tr!("Installing {step}…", "Instalando {step}…");
                let _ = weak.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            })?;
            Ok((profile_code::report_text(&p, &r), !r.failed.is_empty()))
        });
        let (msg, err) = result.unwrap_or_else(|e| (tr!("Import failed: {e:#}", "A importação falhou: {e:#}"), true));
        log::line(&msg);
        let appid = game.steam.appid as i32;
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            ui.invoke_nxm_finished(appid, msg.into(), err);
        });
    });
}

// ---- Nexus collections ------------------------------------------------------

/// A collection read from the site, for the user to accept.
#[derive(Debug, Clone)]
pub struct Plan {
    game: Game,
    name: String,
    items: Vec<Item>,
    premium: bool,
}

struct Ready {
    plan: Plan,
    text: String,
}

/// Read by a thread, shown by `collection_ready` in the window's.
static READY: Mutex<Option<Ready>> = Mutex::new(None);
/// Files whose pages are still to be opened, for free accounts: one page at a time.
static PAGES: Mutex<VecDeque<Item>> = Mutex::new(VecDeque::new());

fn pages() -> std::sync::MutexGuard<'static, VecDeque<Item>> {
    PAGES.lock().unwrap_or_else(|e| e.into_inner())
}

/// A link from the site, or pasted.
pub fn collection(ui: &AppWindow, state: &mut State, link: Link) {
    let Some(i) = state.games.iter().position(|g| g.matches_nexus(&link.domain)) else {
        return set_msg(ui, tr!("The collection is for \"{}\", which is not among the detected games.", "A coleção é de \"{}\", que não está entre os jogos detectados.", link.domain), true);
    };
    ui.set_page(0);
    ui.set_current(i as i32);
    super::select(ui, state, i);
    let game = state.games[i].clone();
    set_progress(ui, tr!("Reading the collection…", "Lendo a coleção…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let read = || -> anyhow::Result<Ready> {
            let c = collections::fetch(&link)?;
            let key = nexus::load_key().ok_or_else(|| anyhow::anyhow!("{}", tr!("the Nexus API key is missing: see Settings", "falta a chave da API do Nexus: veja em Configurações")))?;
            let premium = nexus::validate(&key)?.1;
            let items = collections::missing(&game, &c);
            let text = describe(&c, items.len(), premium);
            Ok(Ready { plan: Plan { game, name: c.name, items, premium }, text })
        };
        match read() {
            Ok(r) => {
                *READY.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_collection_ready());
            }
            Err(e) => {
                let msg = tr!("Collection: {e:#}", "Coleção: {e:#}");
                log::line(&msg);
                let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, true));
            }
        }
    });
}

fn describe(c: &Collection, missing: usize, premium: bool) -> String {
    let optional = c.items.iter().filter(|i| i.optional).count();
    let there = c.items.len() - optional - missing;
    let mut t = tr!("{missing} mods to download", "{missing} mods para baixar");
    if there > 0 {
        t += &tr!(", {there} already installed", ", {there} já instalados");
    }
    if optional > 0 {
        t += &tr!(", {optional} optional left out", ", {optional} opcionais de fora");
    }
    t += ".";
    if !c.elsewhere.is_empty() {
        t += &tr!(" Not on the Nexus, so you have to get them yourself: {}.", " Não estão no Nexus, então você precisa pegar por conta própria: {}.", c.elsewhere.join(", "));
    }
    if !premium && missing > 0 {
        t += "\n\n";
        t += &tr!(
            "With a free account the Nexus asks for a click on each file. The pages open one at a time: click \"Slow download\", and the next one opens when the mod arrives here.",
            "Com conta gratuita, o Nexus pede um clique em cada arquivo. As páginas abrem uma de cada vez: clique em \"Slow download\", e a próxima abre quando o mod chegar aqui."
        );
    }
    t
}

pub fn collection_ready(ui: &AppWindow, state: &mut State) {
    let Some(r) = READY.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    set_progress(ui, "");
    if r.plan.items.is_empty() {
        return set_msg(ui, tr!("{}: nothing to download. {}", "{}: nada para baixar. {}", r.plan.name, r.text), false);
    }
    let button = if r.plan.premium { tr!("Install", "Instalar") } else { tr!("Open the first page", "Abrir a primeira página") };
    let title = r.plan.name.clone();
    browse_tab::confirm(ui, state, &title, &r.text, &button, Pending::Collection(Box::new(r.plan)));
}

pub fn run_collection(ui: &AppWindow, plan: Plan) {
    if plan.premium {
        return download_all(ui, plan);
    }
    let first = collections::page(&plan.items[0]);
    *pages() = plan.items.into();
    super::open(&first);
}

/// A download from the site arrived. When it is of the collection, opens the next page and
/// returns true.
pub fn arrived(ui: &AppWindow, l: &nexus::NxmLink) -> bool {
    let mut q = pages();
    let Some(at) = q.iter().position(|i| i.mod_id == l.mod_id && i.file_id == l.file_id) else { return false };
    q.remove(at);
    match q.front() {
        Some(next) => {
            super::open(&collections::page(next));
            log::line(&format!("collection: {} pages left", q.len()));
        }
        None => set_msg(ui, tr!("That was the last mod of the collection.", "Esse foi o último mod da coleção."), false),
    }
    true
}

fn download_all(ui: &AppWindow, plan: Plan) {
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let (total, game) = (plan.items.len(), &plan.game);
        let (mut done, mut failed, mut stopped) = (0, Vec::new(), Vec::new());
        for (n, i) in plan.items.iter().enumerate() {
            let txt = tr!("Installing {} ({}/{total})…", "Instalando {} ({}/{total})…", i.name, n + 1);
            let _ = weak.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            let link = nexus::NxmLink { domain: i.domain.clone(), mod_id: i.mod_id, file_id: i.file_id, key: None, expires: None };
            let id = downloads::add(game.steam.appid, &game.steam.name, link);
            let dl = match downloads::run(id, &|| super::downloads_page::changed(&weak, None)) {
                Ok(d) => d,
                Err(e) => {
                    log::line(&format!("collection, {}: {e:#}", i.name));
                    failed.push(i.name.clone());
                    continue;
                }
            };
            match install::install_archive(game, &dl.path, Some(dl.mod_name.clone()), Some(dl.source.clone()), &install::How::default()) {
                Ok(_) => {
                    downloads::installed(&dl.path);
                    done += 1;
                }
                Err(e) => match replace_prompt::stop(e) {
                    Ok(s) => stopped.push((replace_prompt::Job::Archive { path: dl.path, name: Some(dl.mod_name), nexus: Some(dl.source), choices: None, fresh: false }, s)),
                    Err(e) => {
                        log::line(&format!("collection, {}: {e:#}", i.name));
                        failed.push(i.name.clone());
                    }
                },
            }
        }
        let mut msg = tr!("{}: {done} of {total} mods installed", "{}: {done} de {total} mods instalados", plan.name);
        if !stopped.is_empty() {
            msg += &tr!(", {} waiting for your answer", ", {} esperando sua resposta", stopped.len());
        }
        if !failed.is_empty() {
            msg += &tr!("; failed: {}", "; falharam: {}", failed.join(", "));
        }
        log::line(&msg);
        let (appid, err) = (game.steam.appid as i32, !failed.is_empty());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            ui.invoke_nxm_finished(appid, msg.into(), err);
        });
        replace_prompt::ask(&weak, game, stopped);
    });
}
