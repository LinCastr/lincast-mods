//! "Import a list": a profile code from r2modman or the Thunderstore app, or a collection of
//! the Nexus (which also arrives as a link from the site).

use super::browse_tab::{self, Pending};
use super::versions_prompt::{self, Pick};
use super::{AppWindow, INSTALL_LOCK, PickItem, State, replace_prompt, set_msg, set_progress};
use crate::collections::{self, Collection, Item, Link};
use crate::games::Game;
use crate::profile_code::Profile;
use crate::curated::{self, Installed, Manifest};
use crate::records::NexusSource;
use crate::wabbajack::{self, List};
use crate::{downloads, log, mods, nexus, profile_code, profiles};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Mutex;

pub fn ask(ui: &AppWindow, state: &mut State) {
    let Some(g) = state.game() else { return };
    let lists = g.loader == crate::games::Loader::Files;
    let title = tr!("Import a list of mods into {}", "Importar uma lista de mods para o {}", g.steam.name);
    let text = tr!("Paste a profile code (r2modman, Thunderstore app) or the address of a Nexus collection. Files of profiles (.r2z) and of Wabbajack lists can be dropped on the window.", "Cole um código de perfil (r2modman, app da Thunderstore) ou o endereço de uma coleção do Nexus. Arquivos de perfil (.r2z) e de listas do Wabbajack podem ser soltos na janela.");
    browse_tab::confirm(ui, state, &title, &text, &tr!("Import", "Importar"), Pending::Import);
    ui.set_confirm_value(Default::default());
    ui.set_confirm_input(true);
    ui.set_confirm_gallery(lists);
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

/// The lists of Wabbajack's gallery for this game.
pub fn gallery(ui: &AppWindow, state: &State) {
    let Some(game) = state.game().cloned() else { return };
    ui.set_confirm_open(false);
    set_progress(ui, tr!("Looking for lists…", "Procurando listas…"));
    let (weak, adult) = (ui.as_weak(), ui.get_browse_adult());
    std::thread::spawn(move || {
        let found = crate::gallery::lists(&game, adult);
        let appid = game.steam.appid as i32;
        let _ = weak.upgrade_in_event_loop(move |ui| match found {
            Ok(l) => ui.invoke_gallery_found(appid, serde_json::to_string(&l).unwrap_or_default().into()),
            Err(e) => set_msg(&ui, format!("{e:#}"), true),
        });
    });
}

pub fn gallery_found(ui: &AppWindow, state: &mut State, appid: i32, json: &str) {
    set_progress(ui, "");
    let Some(g) = state.game().filter(|g| g.steam.appid == appid as u32) else { return };
    let all: Vec<crate::gallery::Entry> = serde_json::from_str(json).unwrap_or_default();
    if all.is_empty() {
        return set_msg(ui, tr!("Wabbajack has no lists for {}.", "O Wabbajack não tem listas para o {}.", g.steam.name), false);
    }
    let title = tr!("Wabbajack lists for {}", "Listas do Wabbajack para o {}", g.steam.name);
    let items = all.iter().map(|e| super::PickItem { title: e.title.clone().into(), detail: e.describe().into(), current: false }).collect();
    super::versions_prompt::show(ui, state, &title, items, super::versions_prompt::Pick::Gallery(all));
}

/// Gets the list itself. What it installs is asked after reading it.
pub fn gallery_picked(ui: &AppWindow, state: &State, e: crate::gallery::Entry) {
    let Some(game) = state.game().cloned() else { return };
    let weak = ui.as_weak();
    set_progress(ui, tr!("Downloading the list {}…", "Baixando a lista {}…", e.title));
    std::thread::spawn(move || {
        let last = std::cell::Cell::new(0);
        let step = |n: u64| {
            let percent = n * 100 / e.size.max(1);
            if last.replace(percent) != percent {
                let txt = tr!("Downloading the list {}… {percent}%", "Baixando a lista {}… {percent}%", e.title);
                let _ = weak.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            }
        };
        let got = e.download(&step);
        let title = e.title.clone();
        let _ = weak.upgrade_in_event_loop(move |ui| match got {
            Ok(path) => wabbajack(&ui, game, path),
            Err(e) => set_msg(&ui, format!("{title}: {e:#}"), true),
        });
    });
}

/// A profile file, chosen or dropped on the window.
pub fn file(ui: &AppWindow, game: Game, path: PathBuf) {
    if wabbajack::is_list(&path) {
        return wabbajack(ui, game, path);
    }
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

/// A list of Wabbajack: reading it takes some seconds, it may name a hundred thousand files.
fn wabbajack(ui: &AppWindow, game: Game, path: PathBuf) {
    set_progress(ui, tr!("Reading the list…", "Lendo a lista…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || match wabbajack::read(&path).and_then(|l| wabbajack::check(&game, &l).map(|()| l)) {
        Ok(l) => {
            *READY.lock().unwrap_or_else(|e| e.into_inner()) = Some(Ready::Wabbajack(Box::new((game, l))));
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_collection_ready());
        }
        Err(e) => {
            let msg = tr!("Import failed: {e:#}", "A importação falhou: {e:#}");
            log::line(&msg);
            let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, true));
        }
    });
}

pub fn run_wabbajack(ui: &AppWindow, game: Game, list: List) {
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let said = std::cell::RefCell::new(String::new());
        let step = |txt: String| {
            if *said.borrow() != txt {
                said.replace(txt.clone());
                let _ = weak.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            }
        };
        let r = wabbajack::install(&game, &list, &step);
        // The folder where the files downloaded by hand go.
        if r.as_ref().is_err_and(|e| e.is::<wabbajack::ByHand>()) {
            super::open(&wabbajack::store().to_string_lossy());
        }
        let (msg, err) = match r {
            Ok(notes) if notes.is_empty() => (tr!("{} is installed, in a profile of its own.", "{} está instalada, num perfil só dela.", list.name), false),
            Ok(notes) => (tr!("{} is installed, but:\n{}", "{} está instalada, mas:\n{}", list.name, notes.join("\n")), true),
            Err(e) => (format!("{}: {e:#}", list.name), true),
        };
        log::line(&msg);
        let appid = game.steam.appid as i32;
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            ui.invoke_nxm_finished(appid, msg.into(), err);
        });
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
            let list = Collection { name: p.name.clone(), revision: 0, items: p.extra.nexus.clone(), elsewhere: Vec::new(), archive: String::new() };
            let (items, there) = (collections::missing(&game, &list), collections::installed(&game, &list));
            let premium = nexus::load_key().is_some_and(|k| nexus::validate(&k).is_ok_and(|(_, premium)| premium));
            return collect(weak, Plan { game, name: p.name, items, there, premium, of: None, fresh: BTreeSet::new(), gone: Vec::new() }, false);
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
    /// For a collection of the site: what goes in the record, and what its author chose.
    of: Option<(Installed, Manifest)>,
    /// Mods whose version from the revision before goes away.
    fresh: BTreeSet<u64>,
    /// Ids of mods that the collection doesn't have any more.
    gone: Vec<String>,
}

enum Ready {
    Collection(Box<Plan>, String),
    Profile(Box<(Game, Profile)>),
    Wabbajack(Box<(Game, List)>),
}

/// Read by a thread, shown by `list_ready` in the window's.
static READY: Mutex<Option<Ready>> = Mutex::new(None);
/// A file whose page is still to be opened, and the game it is for.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Page {
    appid: u32,
    item: Item,
}

/// For free accounts: one page at a time. Kept in a file, to go on another day.
static PAGES: Mutex<Option<Vec<Page>>> = Mutex::new(None);
/// How many pages load before their turn.
const AHEAD: usize = 2;

fn pages_file() -> PathBuf {
    crate::records::data_dir().join("pages.json")
}

/// Reads or changes the list, and saves it when it changed.
fn pages<R>(f: impl FnOnce(&mut Vec<Page>) -> R) -> R {
    let mut all = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(|| std::fs::read(pages_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
    let before = all.clone();
    let r = f(all);
    if *all != before {
        let saved = match all.is_empty() {
            true => std::fs::remove_file(pages_file()),
            false => std::fs::create_dir_all(crate::records::data_dir()).and_then(|_| std::fs::write(pages_file(), serde_json::to_vec(all).unwrap_or_default())),
        };
        if let Err(e) = saved {
            log::line(&format!("list of pages: {e}"));
        }
    }
    r
}

/// These come first, then the ones that this game already had waiting.
fn put(all: &mut Vec<Page>, appid: u32, items: Vec<Item>) {
    all.retain(|p| p.appid != appid || !items.iter().any(|i| i.mod_id == p.item.mod_id && i.domain == p.item.domain));
    all.splice(0..0, items.into_iter().map(|item| Page { appid, item }));
}

/// Takes the file that arrived out of the list. The game it was for, when it was there.
fn take(all: &mut Vec<Page>, l: &nexus::NxmLink) -> Option<u32> {
    let at = all.iter().position(|p| p.item.domain.eq_ignore_ascii_case(&l.domain) && p.item.mod_id == l.mod_id && (p.item.file_id == l.file_id || p.item.file_id == collections::ANY_FILE))?;
    Some(all.remove(at).appid)
}

/// The addresses that wait, of a game.
fn waiting(appid: u32) -> Vec<String> {
    pages(|all| all.iter().filter(|p| p.appid == appid).map(|p| collections::page(&p.item)).collect())
}

/// Is the mod among the ones that were chosen and didn't come yet?
pub fn coming(appid: u32, mod_id: u64) -> bool {
    pages(|all| all.iter().any(|p| p.appid == appid && p.item.mod_id == mod_id && !crate::gamebanana::is(&p.item.domain)))
}

/// How many mods of the game were chosen and didn't come yet.
pub fn left(appid: u32) -> usize {
    pages(|all| all.iter().filter(|p| p.appid == appid).count())
}

/// Goes on with the mods that didn't come, or forgets them.
pub fn go_on(ui: &AppWindow, appid: u32, on: bool) {
    if !on {
        pages(|all| all.retain(|p| p.appid != appid));
        ui.set_pages_left(0);
    } else if super::nexus_get::ready(ui)
        && let Some(p) = waiting(appid).first() {
        super::open_download(p);
    }
}

/// A link from the site, or pasted.
pub fn collection(ui: &AppWindow, state: &mut State, link: Link) {
    let Some(i) = crate::games::Game::of_nexus(&state.games, &link.domain, state.current) else {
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
            let mut items = collections::missing(&game, &c);
            let mut text = describe(&c, items.len(), premium);
            let gone = curated::dropped(&game, &link.slug, &c);
            if !gone.is_empty() {
                text = tr!("{} mods that this revision doesn't have will be turned off.", "{} mods que esta revisão não tem serão desligados.", gone.len()) + "\n\n" + &text;
            }
            let mut of = None;
            match curated::fetch(&game, &c, &link.slug, &key) {
                Ok(m) => {
                    m.arrange(&mut items);
                    text = format!("{text}\n\n{}", m.describe()).trim_end().to_string();
                    of = Some((Installed::new(&link.domain, &link.slug, &c, &items), m));
                }
                Err(e) => {
                    log::line(&format!("collection {}: {e:#}", link.slug));
                    text += "\n\n";
                    text += &tr!("The author's choices (options, order, patches) couldn't be read, so only the mods would be installed: {e:#}", "Não deu para ler as escolhas do autor (opções, ordem, patches), então só os mods seriam instalados: {e:#}");
                }
            }
            let (there, fresh) = (collections::installed(&game, &c), curated::replaced(&game, &link.slug, &c, &items));
            Ok(Ready::Collection(Box::new(Plan { game, name: c.name, items, there, premium, of, fresh, gone }), text))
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
        Some(Ready::Wabbajack(l)) => {
            let title = if l.1.version.is_empty() { l.1.name.clone() } else { format!("{} {}", l.1.name, l.1.version) };
            return browse_tab::confirm(ui, state, &title, &l.1.describe(), &tr!("Install", "Instalar"), Pending::Wabbajack(l));
        }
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
fn collect(weak: slint::Weak<AppWindow>, mut plan: Plan, new: bool) {
    if let Err(e) = turn_on(&plan, new) {
        let msg = format!("{}: {e:#}", plan.name);
        log::line(&msg);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            set_msg(&ui, msg, true);
        });
        return;
    }
    if plan.items.is_empty() && plan.of.is_some() || plan.premium && !plan.items.is_empty() {
        return download_all(weak, plan);
    }
    // GameBanana's need no click on a page.
    let (now, rest) = std::mem::take(&mut plan.items).into_iter().partition::<Vec<_>, _>(|i| crate::gamebanana::is(&i.domain));
    plan.items = rest;
    if !now.is_empty() {
        get_items(weak.clone(), plan.game.clone(), now, Vec::new());
        if plan.items.is_empty() {
            return;
        }
    }
    let appid = plan.game.steam.appid as i32;
    let first = plan.items.first().map(collections::page);
    pages(|all| put(all, plan.game.steam.appid, std::mem::take(&mut plan.items)));
    let msg = if first.is_none() { tr!("{}: every mod is on.", "{}: todos os mods estão ligados.", plan.name) } else { String::new() };
    let _ = weak.upgrade_in_event_loop(move |ui| {
        ui.set_busy(false);
        ui.invoke_nxm_finished(appid, msg.into(), false);
    });
    if let Some(p) = first {
        super::open_download(&p);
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
    // In a new profile they are off already.
    for id in plan.gone.iter().filter(|_| !new) {
        mods::set_enabled(&plan.game, id, false)?;
    }
    if let Some((c, _)) = &plan.of {
        plan.fresh.iter().for_each(|id| downloads::want_fresh(&nexus_source(plan, *id)));
        curated::begin(&plan.game, c.clone())?;
    }
    Ok(())
}

fn nexus_source(plan: &Plan, mod_id: u64) -> NexusSource {
    let i = plan.items.iter().find(|i| i.mod_id == mod_id);
    NexusSource { domain: i.map(|i| i.domain.clone()).unwrap_or_default(), mod_id, file_id: i.map_or(0, |i| i.file_id), version: None }
}

/// The collections of the game: choosing one looks for its last revision, or goes on with what
/// is missing.
pub fn list(ui: &AppWindow, state: &mut State) {
    let Some(g) = state.game() else { return };
    let all = crate::records::load(g.steam.appid).collections;
    let items = all.iter().map(|c| {
        let mut detail = tr!("revision {}", "revisão {}", c.revision);
        if c.pending {
            detail += &tr!(" · not finished", " · não terminada");
        }
        PickItem { title: c.name.clone().into(), detail: detail.into(), current: false }
    });
    let title = tr!("Update or finish which collection?", "Atualizar ou terminar qual coleção?");
    versions_prompt::show(ui, state, &title, items.collect(), Pick::Collection(all.iter().map(|c| Link { domain: c.domain.clone(), slug: c.slug.clone(), revision: None }).collect()));
}

/// A download from the site arrived. When it is of those whose pages wait, opens the next one and
/// returns true.
pub fn arrived(ui: &AppWindow, l: &nexus::NxmLink) -> bool {
    let Some(appid) = pages(|all| take(all, l)) else { return false };
    let next = waiting(appid);
    match next.split_first() {
        Some((first, rest)) => {
            super::open_download(first);
            // Not before the first download: by now the user is signed in on the site.
            super::open_ahead(&rest[..rest.len().min(AHEAD)]);
            log::line(&format!("{} pages left", next.len()));
        }
        None => set_msg(ui, tr!("That was the last one.", "Esse foi o último."), false),
    }
    true
}

/// Downloads and installs files that need no click on a page. `failed`: what is known to be left out, for the
/// message at the end. In a thread that holds the install lock.
pub fn get_items(weak: slint::Weak<AppWindow>, game: Game, items: Vec<Item>, failed: Vec<String>) {
    let plan = Plan { game, name: tr!("Mods", "Mods"), items, there: Vec::new(), premium: true, of: None, fresh: BTreeSet::new(), gone: Vec::new() };
    download_rest(weak, plan, failed);
}

/// Opens the page of the first file; the others follow as each one arrives.
pub fn open_pages(weak: &slint::Weak<AppWindow>, appid: u32, items: Vec<Item>, left_out: Vec<String>) {
    pages(|all| put(all, appid, items));
    let waiting = waiting(appid);
    let (first, total) = (waiting.first().cloned(), waiting.len());
    let mut msg = match total {
        0 => String::new(),
        1 => tr!("Click the download button on the page that opened: the mod comes back here and installs.", "Clique no botão de download da página que abriu: o mod volta para cá e instala."),
        _ => tr!("Click the download button on the page that opened. When the mod arrives, the next page opens: {total} in all.", "Clique no botão de download da página que abriu. Quando o mod chegar, a próxima página abre: são {total} no total."),
    };
    if !left_out.is_empty() {
        msg += &tr!("\nLeft out: {}", "\nFicaram de fora: {}", left_out.join("\n"));
    }
    log::line(&msg);
    let _ = weak.upgrade_in_event_loop(move |ui| {
        ui.set_busy(false);
        ui.invoke_pages_changed();
        set_msg(&ui, msg.trim_start(), !left_out.is_empty());
    });
    if let Some(p) = first {
        super::open_download(&p);
    }
}

fn download_all(weak: slint::Weak<AppWindow>, plan: Plan) {
    download_rest(weak, plan, Vec::new());
}

fn download_rest(weak: slint::Weak<AppWindow>, plan: Plan, left_out: Vec<String>) {
    let (total, game) = (plan.items.len() + left_out.len(), &plan.game);
    let step = |txt: String| {
        let _ = weak.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
    };
    let of = plan.of.as_ref().map(|(c, m)| (m, c.slug.as_str()));
    let r = curated::download_all(game, &plan.items, of, &plan.fresh, &step, &|| super::downloads_page::changed(&weak, None));
    let mut failed = left_out;
    failed.extend(r.failed);
    let mut stopped = Vec::new();
    for (dl, e) in r.stopped {
        match replace_prompt::stop(e) {
            Ok(s) => stopped.push((replace_prompt::Job::Archive { path: dl.path, name: Some(dl.mod_name), nexus: Some(dl.source), choices: None, fresh: false, get: false }, s)),
            Err(e) => failed.push(format!("{}: {e:#}", dl.mod_name)),
        }
    }
    let mut msg = if total == 0 { tr!("{}: every mod is on.", "{}: todos os mods estão ligados.", plan.name) } else { tr!("{}: {} of {total} mods installed", "{}: {} de {total} mods instalados", plan.name, r.done) };
    if !stopped.is_empty() {
        msg += &tr!(", {} waiting for your answer", ", {} esperando sua resposta", stopped.len());
    }
    if !failed.is_empty() {
        msg += "\n";
        msg += &tr!("Not installed: {}", "Não instalados: {}", failed.join("\n"));
    }
    if !r.problems.is_empty() {
        msg += "\n";
        msg += &r.problems.join("\n");
    }
    log::line(&msg);
    let (appid, err) = (game.steam.appid as i32, !failed.is_empty() || !r.problems.is_empty());
    let _ = weak.upgrade_in_event_loop(move |ui| {
        ui.set_busy(false);
        ui.invoke_nxm_finished(appid, msg.into(), err);
    });
    replace_prompt::ask(&weak, game, stopped);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_pages_goes_on() {
        let item = |id: u64, file: u64| Item { domain: "witcher3".into(), mod_id: id, file_id: file, name: format!("Mod{id}"), optional: false };
        let link = |id: u64, file: u64| nexus::NxmLink::parse(&format!("nxm://witcher3/mods/{id}/files/{file}?key=a&expires=1")).unwrap();
        let mut all = Vec::new();
        put(&mut all, 1, vec![item(1, 10), item(2, 20)]);
        put(&mut all, 2, vec![item(9, 90)]);
        // Chosen again, and one more: once each, the new ones first.
        put(&mut all, 1, vec![item(3, 30), item(2, collections::ANY_FILE)]);
        let of = |all: &[Page], g: u32| all.iter().filter(|p| p.appid == g).map(|p| p.item.mod_id).collect::<Vec<_>>();
        assert_eq!((of(&all, 1), of(&all, 2)), (vec![3, 2, 1], vec![9]));
        assert_eq!(take(&mut all, &link(3, 31)), None);
        assert_eq!(take(&mut all, &link(2, 21)), Some(1));
        assert_eq!(take(&mut all, &link(9, 90)), Some(2));
        assert_eq!(of(&all, 1), [3, 1]);
    }
}
