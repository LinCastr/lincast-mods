//! "Import a list": a profile code from r2modman or the Thunderstore app, or a collection of
//! the Nexus (which also arrives as a link from the site).

use super::browse_tab::{self, Pending};
use super::{AppWindow, INSTALL_LOCK, State, replace_prompt, set_msg, set_progress};
use crate::collections::{self, Collection, Item, Link};
use crate::games::Game;
use crate::profile_code::Profile;
use crate::{downloads, install, log, mods, nexus, profile_code, profiles};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::collections::VecDeque;
use std::path::PathBuf;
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
        return read(ui, game, move || profile_code::fetch(&value));
    }
    set_msg(ui, tr!("This is neither a profile code nor the address of a collection.", "Isto não é um código de perfil nem o endereço de uma coleção."), true);
}

/// A profile file, chosen or dropped on the window.
pub fn file(ui: &AppWindow, game: Game, path: PathBuf) {
    read(ui, game, move || profile_code::read_file(&path));
}

/// Reads a profile in a thread; `list_ready` asks where it goes.
fn read(ui: &AppWindow, game: Game, get: impl FnOnce() -> anyhow::Result<Profile> + Send + 'static) {
    set_progress(ui, tr!("Reading the profile…", "Lendo o perfil…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || match get() {
        Ok(p) => {
            *READY.lock().unwrap_or_else(|e| e.into_inner()) = Some(Ready::Profile(Box::new((game, p))));
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_collection_ready());
        }
        Err(e) => {
            let msg = tr!("Import failed: {e:#}", "A importação falhou: {e:#}");
            log::line(&msg);
            let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, true));
        }
    });
}

/// Asks whether the list goes in the profile in use or in a new one.
fn ask_where(ui: &AppWindow) {
    let options = [tr!("In a new profile", "Num perfil novo"), tr!("In {}", "Em {}", ui.get_profile())];
    ui.set_confirm_options(ModelRc::new(VecModel::from(options.map(SharedString::from).to_vec())));
}

/// Was "In a new profile" chosen?
fn is_new(ui: &AppWindow) -> bool {
    ui.get_confirm_choice() == 0
}

pub fn install_profile(ui: &AppWindow, game: Game, p: Profile) {
    let new = is_new(ui);
    set_progress(ui, tr!("Installing {}…", "Instalando {}…", p.name));
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let result = (if new { profile_code::start(&game, &p) } else { Ok(()) }).and_then(|()| {
            let r = profile_code::install(&game, &p, new, |step| {
                let txt = tr!("Installing {step}…", "Instalando {step}…");
                let _ = weak.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            })?;
            Ok((profile_code::report_text(&p, &r), !r.failed.is_empty()))
        });
        if result.is_ok() && !p.extra.nexus.is_empty() {
            let list = Collection { name: p.name.clone(), revision: 0, items: p.extra.nexus.clone(), elsewhere: Vec::new() };
            let (items, there) = (collections::missing(&game, &list), collections::installed(&game, &list));
            let premium = nexus::load_key().is_some_and(|k| nexus::validate(&k).is_ok_and(|(_, premium)| premium));
            return collect(weak, Plan { game, name: p.name, items, there, premium }, false);
        }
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
    /// Ids of the mods of the collection that are already installed.
    there: Vec<String>,
    premium: bool,
}

enum Ready {
    Collection(Box<Plan>, String),
    Profile(Box<(Game, Profile)>),
}

/// Read by a thread, shown by `list_ready` in the window's.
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
            let there = collections::installed(&game, &c);
            Ok(Ready::Collection(Box::new(Plan { game, name: c.name, items, there, premium }), text))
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

pub fn list_ready(ui: &AppWindow, state: &mut State) {
    let ready = READY.lock().unwrap_or_else(|e| e.into_inner()).take();
    set_progress(ui, "");
    let (plan, text) = match ready {
        Some(Ready::Collection(p, t)) => (p, t),
        Some(Ready::Profile(p)) => {
            let title = if p.1.name.is_empty() { tr!("Profile", "Perfil") } else { p.1.name.clone() };
            let n = p.1.extra.nexus.len() + p.1.mods.iter().filter(|m| !crate::thunderstore::is_loader_pack(&m.package)).count();
            let mut text = if n == 1 { "1 mod".to_string() } else { tr!("{n} mods", "{n} mods") };
            if !p.1.configs.is_empty() {
                text += &tr!(" and their settings", " e as configurações deles");
            }
            text += ".";
            if !p.1.extra.others.is_empty() {
                text += &tr!(" Get these yourself: {}.", " Estes você precisa pegar por conta própria: {}.", p.1.extra.others.join(", "));
            }
            if !p.1.extra.nexus.is_empty() {
                text += "\n\n";
                text += &tr!("The ones from the Nexus are downloaded with your account; with a free one, their pages open one at a time.", "Os do Nexus são baixados com a sua conta; com uma gratuita, as páginas abrem uma de cada vez.");
            }
            browse_tab::confirm(ui, state, &title, &text, &tr!("Install", "Instalar"), Pending::Profile(p));
            return ask_where(ui);
        }
        None => return,
    };
    let button = match (plan.items.is_empty(), plan.premium) {
        (true, _) => tr!("Use them", "Usar"),
        (_, true) => tr!("Install", "Instalar"),
        _ => tr!("Open the first page", "Abrir a primeira página"),
    };
    let title = plan.name.clone();
    browse_tab::confirm(ui, state, &title, &text, &button, Pending::Collection(plan));
    ask_where(ui);
}

pub fn run_collection(ui: &AppWindow, plan: Plan) {
    let new = is_new(ui);
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        collect(weak, plan, new);
    });
}

/// Turns on what is there and gets the rest. In a thread that holds the install lock.
fn collect(weak: slint::Weak<AppWindow>, plan: Plan, new: bool) {
    if let Err(e) = turn_on(&plan, new) {
        let msg = format!("{}: {e:#}", plan.name);
        log::line(&msg);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            set_msg(&ui, msg, true);
        });
        return;
    }
    if plan.premium && !plan.items.is_empty() {
        return download_all(weak, plan);
    }
    let appid = plan.game.steam.appid as i32;
    let first = plan.items.first().map(collections::page);
    *pages() = plan.items.into();
    let msg = if first.is_none() { tr!("{}: every mod is on.", "{}: todos os mods estão ligados.", plan.name) } else { String::new() };
    let _ = weak.upgrade_in_event_loop(move |ui| {
        ui.set_busy(false);
        ui.invoke_nxm_finished(appid, msg.into(), false);
    });
    if let Some(p) = first {
        super::open(&p);
    }
}

/// Before the downloads: the new profile, and the mods of the collection that are there but off.
fn turn_on(plan: &Plan, new: bool) -> anyhow::Result<()> {
    if new {
        profiles::create(&plan.game, &profiles::free_name(&plan.game, &plan.name), true)?;
    }
    let off: Vec<String> = mods::list(&plan.game).into_iter().filter(|m| !m.enabled && plan.there.contains(&m.id)).map(|m| m.id).collect();
    for id in off {
        mods::set_enabled(&plan.game, &id, true)?;
    }
    Ok(())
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

fn download_all(weak: slint::Weak<AppWindow>, plan: Plan) {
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
}
