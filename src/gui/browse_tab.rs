//! "Browse" tab of a game: search the Nexus, Thunderstore or GameBanana and install from the results.

use super::nexus_get::{self, Want};
use super::versions_prompt::{self, Pick};
use super::{AppWindow, BrowseItem, FilterItem, PickItem, State, install_package};
use crate::browse::{self, Facets, Filter, Listing, Match, Sort};
use crate::gamebanana;
use crate::mods::{self, Source};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;

/// A result with how it relates to the installed mods.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Result {
    pub listing: Listing,
    pub state: u8,
    pub note: String,
    /// What it needs from the Nexus and isn't installed.
    #[serde(default)]
    pub needs: Vec<String>,
}

/// What the confirmation dialog will do.
#[derive(Debug, Clone)]
pub enum Pending {
    /// A mod of the Nexus.
    Get(Want),
    /// Missing dependencies.
    GetAll(Vec<Want>),
    /// The results that are marked.
    GetPicked,
    Install(crate::thunderstore::PackageRef),
    /// Installs (in this game) that replace files of other mods.
    Replace(u32, Vec<super::replace_prompt::Job>),
    /// The same for installs that need other downloads.
    GetNeeds(u32, Vec<super::replace_prompt::Job>),
    /// Restore this game to vanilla.
    Restore(u32),
    /// A list of mods: what was typed in the dialog.
    Import,
    Collection(Box<super::import_list::Plan>),
    /// Start a profile: its name and how it starts are in the dialog.
    NewProfile,
    RenameProfile(String),
    DeleteProfile(String),
    /// Options of a program of the "Tools" tab.
    ToolOptions(std::path::PathBuf),
    /// Send the profile in use to somebody.
    Share,
    /// Settings or saves of its own for the profile in use.
    Own(crate::sets::What, bool),
    /// Update this mod.
    Update(String),
    /// Put this copy of the saves back.
    Saves(u64),
    /// Remove these mods; with "too" chosen, the ones of the second list as well.
    Remove(Vec<String>, Vec<String>),
    /// Turn these mods off; the second list as above.
    TurnOff(Vec<String>, Vec<String>),
    /// The mods of a profile code or file.
    Profile(Box<(crate::games::Game, crate::profile_code::Profile)>),
    Wabbajack(Box<(crate::games::Game, crate::wabbajack::List)>),
    /// A group for these mods.
    NewGroup(Vec<String>),
    RenameGroup(String),
    /// Note on a mod.
    Note(String),
}

fn icon_path(l: &Listing, domain: &str) -> PathBuf {
    match l.source {
        Some(Source::Nexus) => crate::meta::nexus_icon(domain, l.id.parse().unwrap_or(0)),
        Some(Source::GameBanana) => crate::meta::nexus_icon(gamebanana::DOMAIN, l.id.parse().unwrap_or(0)),
        _ => crate::meta::icons_dir().join(format!("ts-{}.png", l.id)),
    }
}

/// "Similar to …" line, worded per site (Portuguese needs "pelo Nexus" / "pela Thunderstore").
fn similar_note(name: &str, from: Source) -> String {
    match from {
        Source::Nexus => tr!("Similar to \"{name}\", installed from the Nexus", "Parecido com \"{name}\", instalado pelo Nexus"),
        Source::Thunderstore => tr!("Similar to \"{name}\", installed from Thunderstore", "Parecido com \"{name}\", instalado pela Thunderstore"),
        Source::GameBanana => tr!("Similar to \"{name}\", installed from GameBanana", "Parecido com \"{name}\", instalado pelo GameBanana"),
        Source::Unknown => tr!("Similar to \"{name}\", already installed", "Parecido com \"{name}\", já instalado"),
    }
}

fn downloads(n: u64) -> String {
    match n {
        // GameBanana's search doesn't say.
        0 => String::new(),
        1..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3).replace(".0k", "k"),
        _ => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
    }
}

/// Is there a new version of the files installed from this page? `None`: they aren't known.
fn by_file(l: &Listing, installed: &[mods::Mod], info: &std::collections::HashMap<String, crate::meta::NexusInfo>) -> Option<bool> {
    if l.source != Some(Source::Nexus) {
        return None;
    }
    let of_page = installed.iter().filter(|m| m.source == Source::Nexus && m.nexus.as_ref().is_some_and(|n| n.mod_id.to_string() == l.id));
    let known: Vec<bool> = of_page.filter_map(|m| crate::meta::of(info, m).filter(|i| m.nexus.as_ref().is_some_and(|n| i.has_file(n.file_id))).map(|i| i.newer(m).is_some())).collect();
    (!known.is_empty()).then(|| known.contains(&true))
}

/// Marks each result against the installed mods.
fn classify(list: Vec<Listing>, installed: &[mods::Mod], installed_dirs: impl Fn(&str) -> bool) -> Vec<Result> {
    let info = crate::meta::load_info();
    let have = crate::deps::from_nexus(installed);
    list.into_iter()
        .map(|l| {
            // "Owner-Some_Lib" → "Some Lib".
            let missing: Vec<String> = l
                .deps
                .iter()
                .filter(|d| !installed_dirs(d))
                .map(|d| d.split_once('-').map_or(d.as_str(), |(_, n)| n).replace('_', " "))
                .collect();
            let deps_note = match missing.len() {
                0 => String::new(),
                n => tr!("Also installs {n}: {}", "Instala junto {n}: {}", missing.join(", ")),
            };
            let by_file = by_file(&l, installed, &info);
            let (state, note) = match browse::match_installed(&l, installed) {
                Match::Installed { .. } if by_file.is_some() => (if by_file == Some(true) { 2 } else { 1 }, String::new()),
                Match::Installed { newer: true } => (2, String::new()),
                Match::Installed { .. } => (1, String::new()),
                Match::Similar { name, from } => (3, similar_note(&name, from)),
                Match::None => (0, deps_note),
            };
            let needs = l.needs.iter().filter(|(id, _)| !have.contains(id)).map(|(_, n)| n.clone()).collect();
            Result { listing: l, state, note, needs }
        })
        .collect()
}

thread_local! {
    static DEBOUNCE: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
}

/// Typing in the search box: search 450 ms after the last key.
pub fn query_edited(ui: &AppWindow) {
    let weak = ui.as_weak();
    DEBOUNCE.with(|d| {
        let t = slint::Timer::default();
        t.start(slint::TimerMode::SingleShot, std::time::Duration::from_millis(450), move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_browse_search();
            }
        });
        *d.borrow_mut() = Some(t);
    });
}

/// Sites available for the game, set when it is selected.
pub fn on_select(ui: &AppWindow, state: &mut State) {
    let Some(g) = state.game() else { return };
    let ts = crate::thunderstore::community_cached(&g.steam).is_some();
    ui.set_has_nexus(true);
    ui.set_has_thunderstore(ts);
    find_on_gamebanana(ui, g);
    // BepInEx games live on Thunderstore more than on the Nexus.
    ui.set_browse_source(if ts && g.loader == crate::games::Loader::BepInEx { 2 } else { 1 });
    ui.set_browse_query(SharedString::new());
    ui.set_browse_items(ModelRc::default());
    ui.set_browse_status(SharedString::new());
    let appid = g.steam.appid;
    state.browse.clear();
    // The same game again, after the Settings for example, keeps its marks.
    if state.picked_in != appid {
        state.picked.clear();
        state.with_needs.clear();
        state.picked_in = appid;
        // Categories and tags are the game's own.
        state.filter = Filter::default();
    }
    show_filter(ui, state);
    show_picked(ui, state);
    if ui.get_game_tab() == 1 {
        search(ui, state);
    }
}

/// Shows GameBanana when the game has mods there. The site is asked once per game.
fn find_on_gamebanana(ui: &AppWindow, g: &crate::games::Game) {
    ui.set_has_gamebanana(gamebanana::there(g));
    let (weak, g) = (ui.as_weak(), g.clone());
    std::thread::spawn(move || {
        let there = gamebanana::game_id(&g).is_ok_and(|id| id.is_some());
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_gamebanana_found(g.steam.appid as i32, there));
    });
}

/// What the last search on the Nexus found to filter by, and for which game.
static FACETS: std::sync::Mutex<(String, Facets)> = std::sync::Mutex::new((String::new(), Facets { categories: Vec::new(), languages: Vec::new(), tags: Vec::new() }));

/// The choices of "Added".
const DAYS: [u64; 6] = [0, 1, 7, 14, 28, 365];

fn sort_names() -> [String; 9] {
    [
        tr!("Downloads", "Downloads"),
        tr!("Endorsements", "Recomendações"),
        tr!("Unique downloads", "Downloads únicos"),
        tr!("Newest", "Mais novos"),
        tr!("Last updated", "Última atualização"),
        tr!("Last comment", "Último comentário"),
        tr!("Name", "Nome"),
        tr!("File size", "Tamanho do arquivo"),
        tr!("Random", "Aleatório"),
    ]
}

fn days_name(days: u64) -> String {
    match days {
        0 => tr!("Any time", "Qualquer data"),
        1 => tr!("Last 24 hours", "Últimas 24 horas"),
        365 => tr!("Last year", "Último ano"),
        n => tr!("Last {n} days", "Últimos {n} dias"),
    }
}

/// The buttons of the filters, in the order of `ask_filter`.
fn show_filter(ui: &AppWindow, state: &State) {
    let f = &state.filter;
    let any = || tr!("Any", "Qualquer");
    let item = |name: String, value: String, on: bool| FilterItem { name: name.into(), value: value.into(), on };
    let tags = if f.tags.is_empty() { any() } else { f.tags.join(", ") };
    let items = vec![
        item(tr!("Sort by", "Ordenar por"), sort_names()[f.sort].clone(), f.sort > 0),
        item(tr!("Added", "Adicionado"), days_name(f.days), f.days > 0),
        item(tr!("Category", "Categoria"), f.category.clone().unwrap_or_else(any), f.category.is_some()),
        item(tr!("Language", "Idioma"), f.language.clone().unwrap_or_else(any), f.language.is_some()),
        item(tr!("Tags", "Etiquetas"), tags, !f.tags.is_empty()),
    ];
    ui.set_browse_filters(ModelRc::new(VecModel::from(items)));
}

/// Opens the choices of a filter: 0 order, 1 when it was added, 2 category, 3 language, 4 tags.
pub fn ask_filter(ui: &AppWindow, state: &mut State, which: usize) {
    let f = state.filter.clone();
    let plain = |title: String, current: bool| PickItem { title: title.into(), detail: Default::default(), current };
    let (title, items, values) = match which {
        0 => (tr!("Sort by", "Ordenar por"), sort_names().into_iter().enumerate().map(|(i, n)| plain(n, i == f.sort)).collect::<Vec<_>>(), Vec::new()),
        1 => (tr!("Added", "Adicionado"), DAYS.iter().map(|d| plain(days_name(*d), *d == f.days)).collect(), Vec::new()),
        _ => {
            let domain = state.game().map(|g| g.nexus_domain()).unwrap_or_default();
            let facets = FACETS.lock().unwrap_or_else(|e| e.into_inner());
            let all = match which {
                2 => &facets.1.categories,
                3 => &facets.1.languages,
                _ => &facets.1.tags,
            };
            if facets.0 != domain || all.is_empty() {
                return super::set_msg(ui, tr!("The Nexus hasn't sent this list yet.", "O Nexus ainda não enviou esta lista."), false);
            }
            let (title, chosen) = match which {
                2 => (tr!("Category", "Categoria"), f.category.into_iter().collect::<Vec<_>>()),
                3 => (tr!("Language", "Idioma"), f.language.into_iter().collect()),
                _ => (tr!("Tags", "Etiquetas"), f.tags),
            };
            // The chosen tags come first, to be taken out.
            let mut all = all.clone();
            all.sort_by_key(|(name, _)| !(which == 4 && chosen.contains(name)));
            let mut items = vec![plain(tr!("Any", "Qualquer"), chosen.is_empty())];
            items.extend(all.iter().map(|(name, n)| {
                let on = chosen.contains(name);
                let detail = if on && which == 4 { tr!("Chosen: click to take it out", "Escolhida: clique para tirar") } else { tr!("{n} mods", "{n} mods") };
                PickItem { title: name.clone().into(), detail: detail.into(), current: on && which != 4 }
            }));
            (title, items, all.into_iter().map(|(name, _)| name).collect())
        }
    };
    versions_prompt::show(ui, state, &title, items, Pick::Filter(which, values));
}

/// The choice `i` of a filter.
pub fn set_filter(ui: &AppWindow, state: &mut State, which: usize, values: Vec<String>, i: usize) {
    let value = i.checked_sub(1).and_then(|i| values.get(i)).cloned();
    let f = &mut state.filter;
    match which {
        0 => f.sort = i.min(browse::NEXUS_SORTS.len() - 1),
        1 => f.days = DAYS.get(i).copied().unwrap_or(0),
        2 => f.category = value,
        3 => f.language = value,
        _ => match value {
            None => f.tags.clear(),
            Some(t) if f.tags.contains(&t) => f.tags.retain(|x| *x != t),
            Some(t) => f.tags.push(t),
        },
    }
    show_filter(ui, state);
    search(ui, state);
}

pub fn clear_filter(ui: &AppWindow, state: &mut State) {
    state.filter = Filter { sort: state.filter.sort, ..Default::default() };
    show_filter(ui, state);
    search(ui, state);
}

pub fn search(ui: &AppWindow, state: &mut State) {
    let Some(game) = state.game().cloned() else { return };
    state.browse_gen += 1;
    let generation = state.browse_gen;
    let source = ui.get_browse_source();
    let query = ui.get_browse_query().to_string();
    let sort = match ui.get_browse_sort() {
        1 => Sort::Updated,
        2 => Sort::Name,
        _ => Sort::Popular,
    };
    let (adult, deprecated) = (ui.get_browse_adult(), ui.get_browse_deprecated());
    let filter = state.filter.clone();
    ui.set_browse_loading(true);
    ui.set_browse_status(SharedString::new());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let domain = game.nexus_domain();
        let found = match source {
            2 => match crate::thunderstore::community_for(&game.steam) {
                Some(c) => browse::ts_search(&c, &query, sort, adult, deprecated),
                None => Err(anyhow::anyhow!("{}", tr!("This game is not on Thunderstore.", "Este jogo não está na Thunderstore."))),
            },
            3 => gamebanana::search(&game, &query, sort, adult, deprecated),
            _ => browse::nexus_search(&domain, &query, &filter, adult).map(|(list, facets)| {
                *FACETS.lock().unwrap_or_else(|e| e.into_inner()) = (domain.clone(), facets);
                list
            }),
        };
        let installed = mods::list(&game);
        let plugins = game.dir().join("BepInEx/plugins");
        let off = game.dir().join(".lin-mods-disabled/BepInEx/plugins");
        let (json, err) = match found {
            Ok(list) => {
                let results = classify(list, &installed, |d| plugins.join(d).exists() || off.join(d).exists());
                (serde_json::to_string(&results).unwrap_or_default(), String::new())
            }
            Err(e) => (String::new(), format!("{e:#}")),
        };
        let listings: Vec<Listing> = serde_json::from_str::<Vec<Result>>(&json).unwrap_or_default().into_iter().map(|r| r.listing).collect();
        let w = weak.clone();
        let _ = w.upgrade_in_event_loop(move |ui| ui.invoke_browse_results(generation as i32, json.into(), err.into()));
        // Icons after the list: each one a small download, cached for good.
        let mut fresh = 0;
        for l in &listings {
            let p = icon_path(l, &domain);
            if !p.is_file() && let Some(url) = &l.icon_url && crate::meta::fetch_nexus_icon(url, &p).is_ok() {
                fresh += 1;
                if fresh % 10 == 0 {
                    let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_browse_icons(generation as i32));
                }
            }
        }
        if fresh > 0 {
            let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_browse_icons(generation as i32));
        }
    });
}

pub fn on_results(ui: &AppWindow, state: &mut State, generation: i32, json: &str, err: &str) {
    if generation as u64 != state.browse_gen {
        return;
    }
    ui.set_browse_loading(false);
    state.browse = serde_json::from_str(json).unwrap_or_default();
    let status = if !err.is_empty() {
        tr!("Search failed: {err}", "A busca falhou: {err}")
    } else if state.browse.is_empty() {
        tr!("Nothing found.", "Nada encontrado.")
    } else {
        String::new()
    };
    ui.set_browse_status(status.into());
    refresh_items(ui, state);
}

pub fn refresh_items(ui: &AppWindow, state: &State) {
    let domain = state.game().map(|g| g.nexus_domain()).unwrap_or_default();
    let hidden = crate::config::load().hidden;
    let all = ui.get_browse_hidden();
    ui.set_browse_hidden_count(state.browse.iter().filter(|r| hidden.contains(&r.listing.page)).count() as i32);
    let items: Vec<BrowseItem> = state
        .browse
        .iter()
        .filter(|r| all || !hidden.contains(&r.listing.page))
        .map(|r| {
            let l = &r.listing;
            let p = icon_path(l, &domain);
            let icon = if p.is_file() { state.icon(&p) } else { Default::default() };
            BrowseItem {
                picked: state.picked.iter().any(|p| same(&p.listing, l)),
                has_icon: icon.size().width > 0,
                icon,
                id: l.id.clone().into(),
                name: l.name.clone().into(),
                author: l.author.clone().into(),
                summary: l.summary.lines().next().unwrap_or("").into(),
                version: l.version.clone().into(),
                downloads: downloads(l.downloads).into(),
                state: r.state as i32,
                note: r.note.clone().into(),
                can_need: l.source == Some(Source::Nexus),
                needs: r.needs.join(", ").into(),
                with_needs: state.with_needs.contains(&l.id),
                hidden: hidden.contains(&l.page),
                page: l.page.clone().into(),
            }
        })
        .collect();
    ui.set_browse_items(ModelRc::new(VecModel::from(items)));
    ui.set_browse_picked(state.picked.len() as i32);
}

/// "Hide" in a result, and "Show again".
pub fn hide(ui: &AppWindow, state: &State, page: &str) {
    let mut cfg = crate::config::load();
    if !cfg.hidden.remove(page) {
        cfg.hidden.insert(page.into());
    }
    crate::config::save(&cfg);
    refresh_items(ui, state);
}

/// After an install: the installed/update marks change.
pub fn reclassify(ui: &AppWindow, state: &mut State) {
    let Some(game) = state.game().cloned() else { return };
    if state.browse.is_empty() {
        return;
    }
    let installed = mods::list(&game);
    let plugins = game.dir().join("BepInEx/plugins");
    let list = state.browse.drain(..).map(|r| r.listing).collect();
    state.browse = classify(list, &installed, |d| plugins.join(d).exists());
    refresh_items(ui, state);
}

fn want(game: &crate::games::Game, r: &Result, site: Source, installed: &[mods::Mod], state: &State) -> Option<Want> {
    let l = &r.listing;
    let mod_id = l.id.parse().ok()?;
    let domain = if site == Source::Nexus { game.nexus_domain() } else { gamebanana::DOMAIN.into() };
    let have = installed.iter().filter_map(|m| m.nexus.as_ref()).find(|n| n.mod_id == mod_id && n.domain.eq_ignore_ascii_case(&domain)).map(|n| n.file_id);
    let with_needs = site == Source::Nexus && !r.needs.is_empty() && state.with_needs.contains(&l.id);
    Some(Want { domain, mod_id, name: l.name.clone(), have, with_needs })
}

fn same(a: &Listing, b: &Listing) -> bool {
    a.source == b.source && a.id == b.id
}

/// Is this mod of the Nexus among the chosen ones?
pub fn is_picked(state: &State, nexus_id: &str) -> bool {
    state.picked.iter().any(|p| p.listing.source == Some(Source::Nexus) && p.listing.id == nexus_id)
}

/// Marks a result to be installed with others, or takes the mark off. The marks stay in the next
/// searches, on the other sites too.
pub fn pick(ui: &AppWindow, state: &mut State, id: &str) {
    let Some(r) = state.browse.iter().find(|r| r.listing.id == id).cloned() else { return };
    toggle(ui, state, r);
}

/// The same, for the update of an installed mod.
pub fn pick_update(ui: &AppWindow, state: &mut State, w: &Want) {
    let listing = Listing { source: Some(Source::Nexus), id: w.mod_id.to_string(), name: w.name.clone(), ..Default::default() };
    toggle(ui, state, Result { listing, state: 2, note: String::new(), needs: Vec::new() });
}

/// "Include dependencies" in a result.
pub fn toggle_needs(ui: &AppWindow, state: &mut State, id: &str) {
    if !state.with_needs.remove(id) {
        state.with_needs.insert(id.into());
    }
    let items = ui.get_browse_items();
    if let Some((at, mut row)) = items.iter().enumerate().find(|(_, row)| row.id == id) {
        row.with_needs = state.with_needs.contains(id);
        items.set_row_data(at, row);
    }
}

fn toggle(ui: &AppWindow, state: &mut State, r: Result) {
    match state.picked.iter().position(|p| same(&p.listing, &r.listing)) {
        Some(i) => drop(state.picked.remove(i)),
        None => state.picked.push(r),
    }
    show_picked(ui, state);
}

/// Shows the marks in both tabs. Only the rows that change: a new list would take the keyboard away from it.
fn show_picked(ui: &AppWindow, state: &State) {
    let items = ui.get_browse_items();
    for at in 0..items.row_count() {
        // Hidden results aren't among the rows.
        let Some(mut row) = items.row_data(at) else { continue };
        let picked = state.browse.iter().any(|r| r.listing.id == row.id.as_str() && state.picked.iter().any(|p| same(&p.listing, &r.listing)));
        if row.picked != picked {
            row.picked = picked;
            items.set_row_data(at, row);
        }
    }
    let mods = ui.get_mods();
    for at in 0..mods.row_count() {
        let Some(mut row) = mods.row_data(at) else { continue };
        let queued = !row.nexus_id.is_empty() && is_picked(state, &row.nexus_id);
        if row.queued != queued {
            row.queued = queued;
            mods.set_row_data(at, row);
        }
    }
    ui.set_browse_picked(state.picked.len() as i32);
}

pub fn clear_picked(ui: &AppWindow, state: &mut State) {
    state.picked.clear();
    show_picked(ui, state);
}

/// "Download" with several marked: asks first when there is something to say about one of them.
pub fn ask_picked(ui: &AppWindow, state: &mut State) {
    // Before the marks go away.
    if state.picked.iter().any(|p| p.listing.source == Some(Source::Nexus)) && !nexus_get::ready(ui) {
        return;
    }
    let notes: Vec<String> = state.picked.iter().filter(|r| !r.note.is_empty()).map(|r| format!("{}: {}.", r.listing.name, r.note)).collect();
    if notes.is_empty() {
        return get_picked(ui, state);
    }
    let title = tr!("Download {} mods?", "Baixar {} mods?", state.picked.len());
    confirm(ui, state, &title, &notes.join("\n"), &tr!("Download", "Baixar"), Pending::GetPicked);
}

fn get_picked(ui: &AppWindow, state: &mut State) {
    let Some(game) = state.game().cloned() else { return };
    let picked = std::mem::take(&mut state.picked);
    show_picked(ui, state);
    let installed = mods::list(&game);
    let (mut packages, mut wants) = (Vec::new(), Vec::new());
    for r in &picked {
        match r.listing.source {
            Some(site @ (Source::Nexus | Source::GameBanana)) => wants.extend(want(&game, r, site, &installed, state)),
            _ => packages.extend(crate::thunderstore::PackageRef::parse(&r.listing.id).ok()),
        }
    }
    if !wants.is_empty() {
        nexus_get::many(ui, game.clone(), wants);
    }
    if !packages.is_empty() {
        super::install_packages(ui, game, packages, false);
    }
}

/// "Install" / "Download" / "Update" on a result.
pub fn install(ui: &AppWindow, state: &mut State, id: &str) {
    let Some(r) = state.browse.iter().find(|r| r.listing.id == id).cloned() else { return };
    let Some(game) = state.game().cloned() else { return };
    let l = &r.listing;
    let similar = (r.state == 3).then(|| r.note.clone());
    match l.source {
        Some(site @ (Source::Nexus | Source::GameBanana)) => {
            let Some(want) = want(&game, &r, site, &mods::list(&game), state) else { return };
            match similar {
                Some(note) => confirm(ui, state, &l.name, &tr!("{note}. Download it anyway?", "{note}. Baixar mesmo assim?"), &tr!("Download", "Baixar"), Pending::Get(want)),
                None => nexus_get::one(ui, game, want),
            }
        }
        _ => {
            let Ok(pkg) = crate::thunderstore::PackageRef::parse(&l.id) else { return };
            let deps_line = (!r.note.is_empty() && r.state == 0).then(|| r.note.clone());
            if r.state == 2 || (similar.is_none() && deps_line.is_none()) {
                return start_install(ui, state, pkg, game);
            }
            let mut text = Vec::new();
            if let Some(n) = similar {
                text.push(format!("{n}."));
            }
            if let Some(d) = deps_line {
                text.push(format!("{d}."));
            }
            confirm(ui, state, &l.name, &text.join("\n\n"), &tr!("Install", "Instalar"), Pending::Install(pkg));
        }
    }
}

fn start_install(ui: &AppWindow, state: &State, pkg: crate::thunderstore::PackageRef, game: crate::games::Game) {
    super::set_progress(ui, tr!("Installing {}…", "Instalando {}…", pkg.name.replace('_', " ")));
    install_package(ui, pkg, Some(game), state.games.clone(), false);
}

pub fn confirm(ui: &AppWindow, state: &mut State, title: &str, text: &str, button: &str, action: Pending) {
    state.pending = Some(action);
    ui.set_confirm_title(title.into());
    ui.set_confirm_text(text.into());
    ui.set_confirm_button(button.into());
    ui.set_confirm_input(false);
    ui.set_confirm_gallery(false);
    ui.set_confirm_options(Default::default());
    ui.set_confirm_choice(0);
    ui.set_confirm_open(true);
}

/// The second list joins the first when the first of the two options is on.
fn with_too(ui: &AppWindow, mut ids: Vec<String>, too: Vec<String>) -> Vec<String> {
    if ui.get_confirm_choice() == 0 {
        ids.extend(too);
    }
    ids
}

pub fn confirm_accept(ui: &AppWindow, state: &mut State) {
    match state.pending.take() {
        Some(Pending::Get(want)) => {
            if let Some(game) = state.game().cloned() {
                nexus_get::one(ui, game, want);
            }
        }
        Some(Pending::GetAll(wants)) => {
            if let Some(game) = state.game().cloned() {
                nexus_get::many(ui, game, wants);
            }
        }
        Some(Pending::GetPicked) => get_picked(ui, state),
        Some(Pending::Install(pkg)) => {
            if let Some(game) = state.game().cloned() {
                start_install(ui, state, pkg, game);
            }
        }
        Some(Pending::Replace(appid, jobs)) => super::replace_prompt::run(ui, state, appid, jobs, true),
        Some(Pending::GetNeeds(appid, jobs)) => super::replace_prompt::run(ui, state, appid, jobs, false),
        Some(Pending::Restore(appid)) => super::replace_prompt::restore(ui, state, appid),
        Some(Pending::Collection(plan)) => super::import_list::run_collection(ui, *plan),
        Some(Pending::Profile(p)) => super::import_list::install_profile(ui, p.0, p.1),
        Some(Pending::Wabbajack(l)) => super::import_list::run_wabbajack(ui, l.0, l.1),
        Some(Pending::Import) => super::import_list::run(ui, state, &ui.get_confirm_value()),
        Some(Pending::NewProfile) => super::profile_menu::create(ui, state),
        Some(Pending::RenameProfile(name)) => super::profile_menu::rename(ui, state, &name),
        Some(Pending::DeleteProfile(name)) => super::profile_menu::delete(ui, state, name),
        Some(Pending::ToolOptions(p)) => super::tools_tab::set_options(ui, state, p),
        Some(Pending::Share) => super::profile_menu::share(ui, state),
        Some(Pending::Own(what, on)) => super::profile_menu::own(ui, state, what, on),
        Some(Pending::Update(id)) => {
            // Its callback takes the state, which is in use here.
            let _ = ui.as_weak().upgrade_in_event_loop(move |ui| ui.invoke_update_mod(id.into()));
        }
        Some(Pending::Saves(n)) => super::saves_menu::restore(ui, state, n),
        Some(Pending::Remove(ids, too)) => super::selection::remove_now(ui, state, with_too(ui, ids, too)),
        Some(Pending::TurnOff(ids, too)) => super::selection::switch(ui, state, &with_too(ui, ids, too), false),
        Some(Pending::NewGroup(ids)) => super::labels_menu::create(ui, state, &ids),
        Some(Pending::RenameGroup(name)) => super::labels_menu::rename(ui, state, &name),
        Some(Pending::Note(id)) => super::labels_menu::note(ui, state, &id),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_download_counts() {
        assert_eq!(downloads(950), "950");
        assert_eq!(downloads(12_400), "12.4k");
        assert_eq!(downloads(3_000_000), "3M");
    }
}
