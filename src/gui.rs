//! Main window.

use crate::games::{self, Game};
use crate::{config, desktop, downloads, gamebanana, install, ipc, loaders, log, mods, nexus, steam, theme};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

slint::include_modules!();

mod browse_tab;
mod downloads_page;
mod files_prompt;
mod fomod_prompt;
mod hunt_prompt;
mod import_list;
mod keys;
mod labels_menu;
mod nexus_get;
mod order_tab;
mod plugins_tab;
mod problems_prompt;
mod profile_menu;
mod replace_prompt;
mod saves_menu;
mod selection;
mod settings_tab;
mod tools_tab;
mod update_check;
mod versions_prompt;

struct State {
    games: Vec<Game>,
    current: Option<usize>,
    /// Newer versions on the Nexus: (appid, mod_id) → version. Checked once per game.
    updates: std::collections::HashMap<(u32, String), String>,
    /// Thunderstore packages that their authors marked as deprecated ("namespace-name").
    deprecated: std::collections::HashSet<String>,
    checked: std::collections::HashSet<u32>,
    icons: RefCell<std::collections::HashMap<PathBuf, Image>>,
    /// Last "Browse" results, and a counter so an old search can't overwrite a newer one.
    browse: Vec<browse_tab::Result>,
    browse_gen: u64,
    /// What the confirmation dialog does on "OK".
    pending: Option<browse_tab::Pending>,
    /// What the open list of choices is for.
    pick: Option<versions_prompt::Pick>,
    /// Mod whose files are open.
    files_of: String,
    /// Results of the searches marked to be installed together.
    picked: Vec<browse_tab::Result>,
    /// The game they are for.
    picked_in: u32,
    /// Results to be downloaded with what they need, by ID.
    with_needs: std::collections::BTreeSet<String>,
    /// What the search on the Nexus is limited to.
    filter: crate::browse::Filter,
    selection: selection::Selection,
    /// Missing dependencies of the open game's mods (mod id → them), and the mods seen
    /// at the last check (a new one with missing dependencies gets a prompt).
    deps: std::collections::HashMap<String, Vec<crate::deps::Missing>>,
    deps_seen: Option<(u32, std::collections::HashSet<String>)>,
}

impl State {
    fn game(&self) -> Option<&Game> {
        self.current.and_then(|i| self.games.get(i))
    }

    /// Icon image, loaded once (the list is rebuilt on every keystroke of the search).
    fn icon(&self, p: &std::path::Path) -> Image {
        self.icons
            .borrow_mut()
            .entry(p.to_path_buf())
            .or_insert_with(|| Image::load_from_path(p).unwrap_or_default())
            .clone()
    }
}

/// Proton only loads the loader's DLL when told to: by the prefix's settings (what the "Fix"
/// link sets), the launch option, or the session's WINEDLLOVERRIDES. Returns the launch option.
fn proton_override_missing(g: &Game) -> Option<String> {
    let dlls = g.dlls();
    if dlls.is_empty() || g.installed_loader.is_none() || !g.steam.uses_proton() {
        return None;
    }
    let env = std::env::var("WINEDLLOVERRIDES").unwrap_or_default();
    let options = steam::launch_options(g.steam.appid);
    let set = |dll: &str| {
        env.contains(dll) || crate::proton::has_override(&g.steam, dll) || options.iter().any(|o| o.contains("WINEDLLOVERRIDES") && o.contains(dll))
    };
    if dlls.iter().all(|d| set(d)) {
        return None;
    }
    let list: Vec<String> = dlls.iter().map(|d| format!("{d}=n,b")).collect();
    Some(format!("WINEDLLOVERRIDES=\"{}\" %command%", list.join(";")))
}

/// The game's status line, whether it is a warning, the launch option to copy (if missing) and
/// whether the app can fix it by itself.
fn status_of(g: &Game) -> (String, bool, String, bool) {
    if g.installed_loader.is_none() {
        return (tr!("{} is not installed: mods won't load.", "{} não está instalado: os mods não vão carregar.", g.loader.label()), true, String::new(), false);
    }
    if let Some(opt) = proton_override_missing(g) {
        return (
            tr!("Proton will ignore {}: mods won't load.", "O Proton vai ignorar o {}: os mods não vão carregar.", if g.loader == games::Loader::Files { g.dlls().join(", ") } else { g.loader.label().into() }),
            true,
            opt,
            true,
        );
    }
    if let Some(name) = crate::bethesda::not_started(g) {
        return (tr!("The game starts without {name}: the mods that need it won't work.", "O jogo abre sem o {name}: os mods que precisam dele não vão funcionar."), true, String::new(), true);
    }
    if crate::darktide::missing(g) {
        return (tr!("The game starts without its mods until you open it with \"Play\": its updates turn them off.", "O jogo abre sem os mods até você abrir pelo \"Jogar\": as atualizações dele desligam os mods."), true, String::new(), false);
    }
    if crate::me3::missing(g) {
        return (tr!("The mods need me3 (experimental)", "Os mods precisam do me3 (experimental)"), true, String::new(), false);
    }
    if crate::me3::starts(g) {
        return (tr!("Starts with me3 (experimental)", "Abre com o me3 (experimental)"), false, String::new(), false);
    }
    if let Some((name, opt)) = crate::bethesda::missing_option(g).or_else(|| loaders::missing_option(g)) {
        return (tr!("The game starts without {name}: it needs a launch option on Steam.", "O jogo abre sem o {name}: falta uma opção de inicialização na Steam."), true, opt, false);
    }
    let missing = g.missing();
    if !missing.is_empty() {
        let names = missing.iter().map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ");
        return (tr!("Missing, and some mods need it: {names}.", "Falta, e alguns mods precisam: {names}."), true, String::new(), false);
    }
    let from = match &g.steam.other {
        Some(l) => format!(" · {}", l.name),
        None if g.steam.uses_proton() => " · Proton".into(),
        None => String::new(),
    };
    (format!("{}{from}", g.kind()), false, String::new(), false)
}

/// Copies to the clipboard (wl-copy on Wayland, xclip/xsel on X11).
fn copy_text(text: &str) -> bool {
    use std::io::Write;
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some() || WAYLAND_DISPLAY.get().is_some();
    let cmds: &[(&str, &[&str])] = if wayland {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"])]
    } else {
        &[("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])]
    };
    for (cmd, args) in cmds {
        let mut command = Command::new(cmd);
        command.args(*args).stdin(std::process::Stdio::piped());
        if let Some(w) = WAYLAND_DISPLAY.get() {
            command.env("WAYLAND_DISPLAY", w);
        }
        let child = command.spawn();
        if let Ok(mut c) = child {
            if let Some(mut stdin) = c.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if c.wait().is_ok_and(|s| s.success()) {
                return true;
            }
        }
    }
    false
}

fn load_image(p: Option<PathBuf>) -> Image {
    p.and_then(|p| Image::load_from_path(&p).ok()).unwrap_or_default()
}

fn refresh_mods(ui: &AppWindow, state: &State) {
    let Some(g) = state.game() else {
        ui.set_mods(ModelRc::default());
        return;
    };
    let contests = mods::contests(g);
    order_tab::refresh(ui, g, &contests);
    let contests: Vec<ConflictItem> = contests
        .into_iter()
        .map(|c| ConflictItem {
            count: if c.files.len() == 1 { tr!("1 file", "1 arquivo") } else { tr!("{} files", "{} arquivos", c.files.len()) }.into(),
            files: c.files.join("\n").into(),
            winner: c.winner.into(),
            loser: c.loser.into(),
        })
        .collect();
    if contests.is_empty() && ui.get_order().row_count() < 2 && ui.get_game_tab() == 2 {
        ui.set_game_tab(0);
    }
    ui.set_conflicts(ModelRc::new(VecModel::from(contests)));
    plugins_tab::refresh(ui, g);
    settings_tab::refresh(ui, g);
    tools_tab::refresh(ui, g);
    profile_menu::refresh(ui, g);
    hunt_prompt::refresh(ui, g);
    let mut all = mods::list(g);
    saves_menu::watch(g, &all);
    let community = crate::thunderstore::community_cached(&g.steam);
    ui.set_updatable(updatable(state, g, all.clone()).len() as i32);
    ui.set_pages_left(import_list::left(g.steam.appid) as i32);
    if ui.get_sort_desc() {
        all.reverse();
    }
    let total = all.len();
    ui.set_selected(all.iter().filter(|m| state.selection.ids.contains(&m.id)).count() as i32);
    let on = all.iter().filter(|m| m.enabled).count();
    ui.set_mods_on(on as i32);
    ui.set_show_author(all.iter().any(|m| m.author.is_some()));
    let q = ui.get_filter().to_lowercase();
    let mode = ui.get_filter_mode();
    let labels = crate::records::load(g.steam.appid).labels;
    let items: Vec<ModItem> = all
        .into_iter()
        .filter(|m| q.is_empty() || m.name.to_lowercase().contains(&q) || m.id.to_lowercase().contains(&q))
        .filter(|m| match mode {
            1 => m.enabled,
            2 => !m.enabled,
            _ => true,
        })
        .map(|m| {
            let missing = state.deps.get(&m.id).map(|d| d.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            let pinned = labels.pinned.contains(&m.id);
            let update = update_key(&m).filter(|_| !pinned).and_then(|k| state.updates.get(&(g.steam.appid, k))).cloned().unwrap_or_default();
            let icon_path = m
                .icon_src
                .as_ref()
                .map(|p| crate::meta::local_icon(p))
                .filter(|p| p.is_file())
                .or_else(|| m.nexus_key.as_ref().map(|(d, id)| crate::meta::nexus_icon(d, *id)).filter(|p| p.is_file()));
            let icon = icon_path.map(|p| state.icon(&p)).unwrap_or_default();
            let nexus_id = m.nexus_key.as_ref().filter(|(d, _)| !gamebanana::is(d)).map(|(_, id)| id.to_string());
            ModItem {
                selected: state.selection.ids.contains(&m.id),
                has_icon: icon.size().width > 0,
                icon,
                page: match (&m.ts_key, &m.nexus_key, &community) {
                    (Some((ns, n)), _, Some(c)) => crate::thunderstore::package_page(c, ns, n),
                    (_, Some((d, id)), _) => nexus::mod_page(d, *id),
                    _ => String::new(),
                }
                .into(),
                id: m.id.into(),
                name: m.name.into(),
                author: m.author.unwrap_or_default().into(),
                version: m.version.unwrap_or_else(|| "—".into()).into(),
                source: match m.source {
                    mods::Source::Unknown => 0,
                    mods::Source::Nexus => 1,
                    mods::Source::Thunderstore => 2,
                    mods::Source::GameBanana => 3,
                },
                update: update.into(),
                missing: missing.into(),
                pinned,
                deprecated: m.ts_key.as_ref().is_some_and(|(ns, n)| state.deprecated.contains(&format!("{ns}-{n}").to_lowercase())),
                enabled: m.enabled,
                queued: nexus_id.as_ref().is_some_and(|id| browse_tab::is_picked(state, id)),
                nexus_id: nexus_id.unwrap_or_default().into(),
                ..Default::default()
            }
        })
        .collect();
    let counts = if !q.is_empty() || mode != 0 {
        tr!("{} of {total}", "{} de {total}", items.len())
    } else {
        match total {
            0 => String::new(),
            1 => tr!("1 mod · {on} enabled", "1 mod · {on} ligado"),
            _ => tr!("{total} mods · {on} enabled", "{total} mods · {on} ligados"),
        }
    };
    ui.set_counts(counts.into());
    let items = labels_menu::arrange(items, &labels, !q.is_empty() || mode != 0);
    ui.set_mods(ModelRc::new(VecModel::from(items)));
}

fn show_status(ui: &AppWindow, g: &Game) {
    let (status, warn, fix, can_fix) = status_of(g);
    ui.set_game_status(status.into());
    ui.set_game_warning(warn);
    ui.set_game_fix(fix.clone().into());
    ui.set_game_can_fix(can_fix);
    // Only when that is what the line says: the other warnings come first.
    let get = g.missing().first().map(|n| n.page.clone()).filter(|_| warn && fix.is_empty() && !can_fix && g.installed_loader.is_some());
    ui.set_game_get(get.unwrap_or_default().into());
}

fn select(ui: &AppWindow, state: &mut State, i: usize) {
    if state.current != Some(i) {
        state.selection = Default::default();
    }
    state.current = Some(i);
    let Some(g) = state.game() else { return };
    ui.set_game_name(g.steam.name.clone().into());
    show_status(ui, g);
    ui.set_game_on_steam(g.steam.other.is_none());
    ui.set_vcrun_missing(g.steam.uses_proton() && g.installed_loader.is_some() && crate::proton::vcrun_missing(&g.steam));
    let missing = if g.installed_loader.is_none() { g.loader.label() } else if crate::me3::missing(g) { crate::me3::NAME } else { "" };
    ui.set_game_missing_loader(missing.into());
    let appid = g.steam.appid;
    ui.set_hero(load_image(steam::art(appid, "library_hero.jpg").or_else(|| steam::art(appid, "library_hero_blur.jpg"))));
    ui.set_logo(load_image(steam::art(g.steam.appid, "logo.png")));
    ui.set_filter(SharedString::new());
    ui.set_filter_mode(0);
    refresh_mods(ui, state);
    check_updates(ui, state, appid, false);
    browse_tab::on_select(ui, state);
    state.deps.clear();
    check_deps(ui, state);
    ui.set_problems_link(SharedString::new());
    if let Some(g) = state.game() {
        problems_prompt::check(&ui.as_weak(), g.clone(), None);
    }
    let mut cfg = config::load();
    if cfg.last_game != Some(appid) {
        cfg.last_game = Some(appid);
        config::save(&cfg);
    }
}

/// Key of a mod in `State::updates`: its Thunderstore package or its Nexus ID.
fn update_key(m: &mods::Mod) -> Option<String> {
    match (&m.ts_key, &m.nexus_key) {
        (Some((ns, n)), _) => Some(format!("ts:{}-{}", ns, n).to_lowercase()),
        (_, Some((d, id))) if gamebanana::is(d) => Some(format!("gb:{id}")),
        // By its file: a page can have several, and only one of them a new version.
        (_, Some((_, id))) => Some(format!("nexus:{id}:{}", m.nexus.as_ref().map_or(0, |n| n.file_id))),
        _ => None,
    }
}

/// The mods of the game with a newer version on their site.
fn updatable(state: &State, g: &Game, mods: Vec<mods::Mod>) -> Vec<mods::Mod> {
    let pinned = crate::records::load(g.steam.appid).labels.pinned;
    mods.into_iter().filter(|m| !pinned.contains(&m.id) && update_key(m).is_some_and(|k| state.updates.contains_key(&(g.steam.appid, k)))).collect()
}

fn nexus_want(m: &mods::Mod) -> Option<nexus_get::Want> {
    let (domain, mod_id) = m.nexus_key.clone()?;
    Some(nexus_get::Want { domain, mod_id, name: m.name.clone(), have: m.nexus.as_ref().map(|n| n.file_id), with_needs: false })
}

/// Icons and versions of the game's mods, once per game per session, off the UI thread:
/// local icon.png thumbnails first, then Thunderstore versions (the community's package
/// list) and Nexus version and picture (cached for 6 h). None of it needs a key. Ends by
/// reporting mods with a newer version.
fn check_updates(ui: &AppWindow, state: &mut State, appid: u32, force: bool) {
    if !state.checked.insert(appid) && !force {
        return;
    }
    if force {
        state.updates.retain(|(a, _), _| *a != appid);
        ui.set_checking(true);
        set_progress(ui, tr!("Checking for updates…", "Buscando atualizações…"));
    }
    let Some(g) = state.game().cloned() else { return };
    let steam = g.steam.clone();
    let list = mods::list(&g);
    let locals: Vec<PathBuf> = list.iter().filter_map(|m| m.icon_src.clone()).collect();
    let packages: Vec<(String, Option<String>)> = list
        .iter()
        .filter_map(|m| m.ts_key.as_ref().map(|(ns, n)| (format!("{ns}-{n}").to_lowercase(), m.version.clone())))
        .collect();
    let bananas: Vec<(u64, Option<String>, Option<u64>)> = list
        .iter()
        .filter(|m| m.source == mods::Source::GameBanana)
        .filter_map(|m| Some((m.nexus_key.as_ref()?.1, m.version.clone(), m.nexus.as_ref().map(|n| n.file_id))))
        .collect();
    let remotes: Vec<mods::Mod> = list.iter().filter(|m| m.source == mods::Source::Nexus && m.nexus_key.is_some()).cloned().collect();
    let weak = ui.as_weak();
    let ping = move |w: &slint::Weak<AppWindow>, json: String| {
        let _ = w.upgrade_in_event_loop(move |ui| ui.invoke_updates_found(appid as i32, json.into()));
    };
    std::thread::spawn(move || {
        if locals.iter().filter(|p| crate::meta::ensure_local_icon(p).is_some()).count() > 0 {
            ping(&weak, "{}".into());
        }
        let mut found = serde_json::Map::new();
        if !packages.is_empty()
            && let Some(c) = crate::thunderstore::community_for(&steam)
        {
            for full in crate::browse::ts_deprecated(&c).unwrap_or_default().into_iter().filter(|p| packages.iter().any(|(full, _)| full == p)) {
                found.insert(format!("old:{full}"), "".into());
            }
            match crate::browse::ts_latest(&c) {
                Ok(latest) => {
                    for (full, local) in &packages {
                        if let (Some(remote), Some(local)) = (latest.get(full), local)
                            && nexus::is_newer(remote, local)
                        {
                            found.insert(format!("ts:{full}"), remote.clone().into());
                        }
                    }
                }
                Err(e) => log::line(&format!("thunderstore {c}: {e:#}")),
            }
        }
        if !bananas.is_empty() {
            let pages = gamebanana::pages(&bananas.iter().map(|b| b.0).collect::<Vec<_>>());
            for p in pages.inspect_err(|e| log::line(&format!("gamebanana: {e:#}"))).unwrap_or_default() {
                let icon = crate::meta::nexus_icon(gamebanana::DOMAIN, p.id);
                if let Some(url) = p.picture.as_ref().filter(|_| !icon.is_file()) {
                    let _ = crate::meta::fetch_nexus_icon(url, &icon);
                }
                if let Some(v) = bananas.iter().find(|b| b.0 == p.id).and_then(|(_, version, file)| p.newer(version.as_deref(), *file)) {
                    found.insert(format!("gb:{}", p.id), v.into());
                }
            }
        }
        let total = remotes.len() + packages.len() + bananas.len();
        let mut info = crate::meta::load_info();
        let offline = nexus::refresh_info(&mut info, &remotes, force).err().map(|e| format!("{e:#}"));
        if let Some(e) = &offline {
            log::line(&format!("nexus versions: {e}"));
        }
        let mut fresh_icons = 0;
        for m in &remotes {
            let (Some(i), Some((domain, id))) = (crate::meta::of(&info, m), &m.nexus_key) else { continue };
            let icon = crate::meta::nexus_icon(domain, *id);
            if !icon.is_file()
                && let Some(url) = &i.picture
                && crate::meta::fetch_nexus_icon(url, &icon).is_ok()
            {
                fresh_icons += 1;
                if fresh_icons % 12 == 0 {
                    ping(&weak, "{}".into());
                }
            }
            if let (Some(v), Some(k)) = (i.newer(m), update_key(m)) {
                found.insert(k, v.into());
            }
        }
        if !remotes.is_empty() {
            crate::meta::save_info(&info);
        }
        for (c, n) in crate::curated::newer(&g) {
            let msg = tr!("Revision {n} of {} is out: profile menu › Collections.", "Saiu a revisão {n} de {}: menu do perfil › Coleções.", c.name);
            let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, false));
        }
        let n = found.len();
        ping(&weak, serde_json::Value::Object(found).to_string());
        if force {
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_checking(false);
                if n > 0 {
                    return;
                }
                let msg = if total == 0 {
                    tr!("None of these mods has a link to a site to check.", "Nenhum destes mods tem link de um site para conferir.")
                } else if let Some(e) = offline {
                    return set_msg(&ui, e, true);
                } else {
                    tr!("All {total} mods with a site link are up to date.", "Os {total} mods com link de site estão atualizados.")
                };
                set_msg(&ui, msg, false);
            });
        }
    });
}

/// "2026-10-11" from a Unix time (UTC), without pulling a date crate.
pub fn date(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn size_of(p: &std::path::Path) -> (u64, usize) {
    if p.is_file() {
        return (std::fs::metadata(p).map(|m| m.len()).unwrap_or(0), 1);
    }
    let mut total = (0, 0);
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let (b, n) = size_of(&e.path());
            total.0 += b;
            total.1 += n;
        }
    }
    total
}

fn human_size(b: u64) -> String {
    match b {
        0..1024 => format!("{b} B"),
        1024..1_048_576 => format!("{:.0} KB", b as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", b as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", b as f64 / 1_073_741_824.0),
    }
}

/// Rows of the Properties dialog.
fn properties(g: &Game, id: &str) -> Option<(String, Vec<PropRow>)> {
    let m = mods::list(g).into_iter().find(|m| m.id == id)?;
    let path = mods::mod_path(g, id)?;
    let mut rows = Vec::new();
    let mut add = |label: String, value: String| {
        if !value.is_empty() {
            rows.push(PropRow { label: label.to_uppercase().into(), value: value.into() });
        }
    };
    add(tr!("Status", "Estado"), if m.enabled { tr!("Enabled", "Ligado") } else { tr!("Disabled", "Desligado") });
    add(tr!("Version", "Versão"), m.version.clone().unwrap_or_default());
    add(tr!("Author", "Autor"), m.author.clone().unwrap_or_default());
    if let Some(man) = mods::manifest(&path) {
        add(tr!("Description", "Descrição"), mods::json_field(&man, "Description").unwrap_or_default());
        add("ID".into(), mods::json_field(&man, "UniqueID").unwrap_or_default());
    }
    let (bytes, files) = size_of(&path);
    add(tr!("Size", "Tamanho"), tr!("{} in {files} files", "{} em {files} arquivos", human_size(bytes)));
    add(tr!("Location", "Local"), path.display().to_string());
    let recs = crate::records::load(g.steam.appid);
    let owner = if g.loader == games::Loader::Files { recs.mods.iter().position(|r| r.name == m.name) } else { recs.owner(&format!("{}/{}", g.mods_rel(), id)) };
    if let Some(r) = owner.map(|i| &recs.mods[i]) {
        add(tr!("Installed on", "Instalado em"), date(r.installed_at));
        add(tr!("From file", "Do arquivo"), r.archive.clone());
        if r.files.len() > 1 {
            add(tr!("Also installed", "Também instalou"), r.files.iter().skip(1).cloned().collect::<Vec<_>>().join("\n"));
        }
    }
    if let Some((d, nid)) = &m.nexus_key {
        add(if gamebanana::is(d) { "GameBanana" } else { "Nexus" }.into(), nexus::mod_page(d, *nid).replace("?tab=files", ""));
    }
    Some((m.name, rows))
}

/// Selects the file in the file manager (FileManager1 over D-Bus, which Dolphin,
/// Nautilus and others implement); falls back to opening the folder.
fn show_in_folder(p: &std::path::Path) {
    let uri = file_uri(p);
    let ok = Command::new("dbus-send")
        .args([
            "--session",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("array:string:{uri}"),
            "string:",
        ])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        open(&p.parent().unwrap_or(p).to_string_lossy());
    }
}

/// file:// URI with the path percent-encoded. A raw comma would split dbus-send's
/// `array:string:` argument in two, and spaces or '#' make an invalid URI.
fn file_uri(p: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

fn color(c: theme::Rgb) -> slint::Color {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    slint::Color::from_rgb_u8(b(c.0), b(c.1), b(c.2))
}

/// Applies the chosen theme. Without a wallust palette, falls back to the default.
fn apply_theme(ui: &AppWindow) {
    let palette = theme::find_palette();
    ui.set_wallust_available(palette.is_some());
    ui.set_wallust_path(
        palette
            .as_ref()
            .map(|p| p.to_string_lossy().replace(&steam::home().to_string_lossy().to_string(), "~"))
            .unwrap_or_default()
            .into(),
    );
    let use_wallust = config::load().theme == "wallust" && palette.is_some();
    ui.set_theme_mode(if use_wallust { 1 } else { 0 });
    let c = palette
        .filter(|_| use_wallust)
        .and_then(|p| theme::load_palette(&p))
        .map(|p| theme::wallust_colors(&p))
        .unwrap_or_else(theme::default_colors);
    let t = ui.global::<Theme>();
    t.set_bg(color(c.bg));
    t.set_sidebar(color(c.sidebar));
    t.set_surface(color(c.surface));
    t.set_raised(color(c.raised));
    t.set_hover(color(c.hover));
    t.set_line(color(c.line));
    t.set_text(color(c.text));
    t.set_dim(color(c.dim));
    t.set_faint(color(c.faint));
    t.set_accent(color(c.accent));
    t.set_on_accent(color(c.on_accent));
}

fn game_items(games: &[Game]) -> Vec<GameItem> {
    games
        .iter()
        .map(|g| GameItem {
            appid: g.steam.appid as i32,
            name: g.steam.name.clone().into(),
            loader: match (g.installed_loader, &g.steam.other) {
                (Some(_), Some(o)) => format!("{} · {}", g.kind(), o.name).into(),
                (Some(_), None) => g.kind().into(),
                (None, _) => tr!("{} not installed", "{} não instalado", g.loader.label()).into(),
            },
            icon: load_image(steam::icon(g.steam.appid)),
        })
        .collect()
}

/// Opens a folder, a file or a page. Says so when the page can't be opened: the user would wait for it.
fn open(target: &str) {
    let web = target.starts_with("https://");
    let target = target.to_string();
    std::thread::spawn(move || {
        let browser = if web { stuck_browser() } else { None };
        let mut cmd = match &browser {
            Some(id) => {
                let mut c = Command::new("flatpak");
                c.args(["run", "--no-documents-portal", id]);
                c
            }
            None => Command::new("xdg-open"),
        };
        let start = std::time::Instant::now();
        let ok = cmd.arg(&target).status().is_ok_and(|s| s.success());
        // A browser that this started ends when the user closes it, whatever it says then.
        if !ok && web && start.elapsed().as_secs() < 5 {
            // Without the address: the pages of a sign-in have a key in it.
            log::line("the browser didn't open");
            if let Some(w) = WINDOW.get() {
                let _ = w.upgrade_in_event_loop(|ui| set_msg(&ui, tr!("The browser didn't open. Check which one is your system's default.", "O navegador não abriu. Veja qual é o padrão do seu sistema."), true));
            }
        }
    });
}

/// Do the pages of mods open in the app's own window?
fn own_window() -> bool {
    !crate::config::load().use_browser && crate::web::available()
}

/// Opens a page of the Nexus with something to do on it: in the app's own window, unless the user prefers the browser.
fn open_download(page: &str) {
    if !(own_window() && crate::web::show(page, WAYLAND_DISPLAY.get())) {
        open(page);
    }
}

/// Opens the page of a mod, in the app's own window when it is one that shows there.
fn open_to_read(page: &str) {
    if !(own_window() && crate::web::read(page, WAYLAND_DISPLAY.get())) {
        open(page);
    }
}

/// Loads pages of the Nexus that come next, when the app's own window is the one in use.
fn open_ahead(pages: &[String]) {
    if own_window() {
        crate::web::ahead(pages);
    }
}

/// The window, for what has no other way to reach it.
static WINDOW: std::sync::OnceLock<slint::Weak<AppWindow>> = std::sync::OnceLock::new();

/// Shows how something slow is going: in the window, or in the terminal without one.
pub fn progress(msg: &str) {
    let msg = msg.to_string();
    match WINDOW.get() {
        Some(w) => drop(w.upgrade_in_event_loop(move |ui| set_progress(&ui, msg))),
        None => eprint!("\r\x1b[K{msg}"),
    }
}

/// The default browser, when it is a Flatpak that wouldn't start: Flatpak's documents folder can lose its
/// mount while its service goes on running. Nothing opens then, and xdg-open says that all went well.
fn stuck_browser() -> Option<String> {
    let run = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    if !run.join("doc").is_dir() || run.join("doc/by-app").exists() {
        return None;
    }
    let out = Command::new("xdg-mime").args(["query", "default", "x-scheme-handler/https"]).output().ok()?;
    let id = String::from_utf8_lossy(&out.stdout).trim().strip_suffix(".desktop")?.to_string();
    let there = |d: PathBuf| d.join("flatpak/app").join(&id).is_dir();
    (there("/var/lib".into()) || there(steam::home().join(".local/share"))).then_some(id)
}

/// App notices: a stack in the corner (each disappears after 2.5 s) and a history under the bell.
struct Notes {
    toasts: Rc<VecModel<Notice>>,
    history: Rc<VecModel<Notice>>,
    /// Time (seconds) of each notice in the history, for the "3 min ago".
    stamps: Vec<u64>,
    next: i32,
    unseen: i32,
}

thread_local! {
    static NOTES: RefCell<Option<Notes>> = const { RefCell::new(None) };
}

const TOAST_MS: u64 = 2500;
const HISTORY_MAX: usize = 50;

fn notes_init(ui: &AppWindow) {
    let n = Notes {
        toasts: Rc::new(VecModel::default()),
        history: Rc::new(VecModel::default()),
        stamps: Vec::new(),
        next: 1,
        unseen: 0,
    };
    ui.set_toasts(ModelRc::from(n.toasts.clone()));
    ui.set_notices(ModelRc::from(n.history.clone()));
    NOTES.with(|c| *c.borrow_mut() = Some(n));
}

fn ago(t: u64) -> String {
    let d = crate::records::now().saturating_sub(t);
    match d {
        0..=59 => tr!("now", "agora"),
        60..=3599 => tr!("{} min ago", "há {} min", d / 60),
        3600..=86399 => tr!("{} h ago", "há {} h", d / 3600),
        _ => tr!("{} days ago", "há {} dias", d / 86400),
    }
}

fn remove_toast(id: i32) {
    NOTES.with(|c| {
        if let Some(n) = c.borrow().as_ref()
            && let Some(i) = (0..n.toasts.row_count()).find(|&i| n.toasts.row_data(i).is_some_and(|t| t.id == id)) {
            n.toasts.remove(i);
        }
    });
}

/// Notice: goes on the stack (disappears after 2.5 s) and into the history. An empty
/// message only clears the progress.
fn set_msg(ui: &AppWindow, msg: impl Into<SharedString>, err: bool) {
    let msg: SharedString = msg.into();
    ui.set_progress(SharedString::new());
    if msg.is_empty() {
        return;
    }
    let open = ui.get_panel_open();
    let id = NOTES.with(|c| {
        let mut c = c.borrow_mut();
        let n = c.as_mut()?;
        let id = n.next;
        n.next += 1;
        let notice = Notice { id, text: msg.clone(), error: err, when: tr!("now", "agora").into() };
        n.toasts.push(notice.clone());
        n.history.insert(0, notice);
        n.stamps.insert(0, crate::records::now());
        if n.history.row_count() > HISTORY_MAX {
            n.history.remove(HISTORY_MAX);
            n.stamps.truncate(HISTORY_MAX);
        }
        if !open {
            n.unseen += 1;
        }
        Some((id, n.unseen))
    });
    if let Some((id, unseen)) = id {
        ui.set_unseen(unseen);
        slint::Timer::single_shot(std::time::Duration::from_millis(TOAST_MS), move || remove_toast(id));
    }
}

/// Progress (download, install): stays on top of the stack until the next notice.
fn set_progress(ui: &AppWindow, msg: impl Into<SharedString>) {
    ui.set_progress(msg.into());
}

/// System notification, only for what comes from outside the window (a click on the
/// website): at that moment the app is usually behind the browser.
fn notify(summary: &str, body: &str, err: bool) {
    let mut n = notify_rust::Notification::new();
    n.appname("lin-mods").summary(summary).body(body).icon("applications-games");
    if err {
        n.urgency(notify_rust::Urgency::Critical);
    }
    if let Err(e) = n.show() {
        log::line(&format!("notification failed: {e}"));
    }
}

/// For what stops the app before it has a window: whoever clicked on the icon sees no terminal.
pub fn tell(text: &str) {
    use std::io::IsTerminal;
    if !std::io::stderr().is_terminal() {
        notify("lin-mods", text, true);
    }
}

/// nxm:// link received (from the browser or another instance): downloads and installs
/// off the UI thread, showing progress in the message line.
fn handle_nxm(ui: &AppWindow, state: &mut State, url: &str) {
    let link = match nexus::NxmLink::parse(url) {
        Ok(l) => l,
        Err(e) => {
            log::line(&format!("link rejected: {e:#}"));
            return set_msg(ui, tr!("Nexus link: {e:#}", "Link do Nexus: {e:#}"), true);
        }
    };
    log::line(&format!("received {}", link.redacted()));
    let of_collection = import_list::arrived(ui, &link);
    if let Some(g) = state.game() {
        ui.set_pages_left(import_list::left(g.steam.appid) as i32);
    }
    let Some(i) = Game::of_nexus(&state.games, &link.domain, state.current) else {
        return set_msg(
            ui,
            tr!("The link is for \"{}\", which is not among the detected games with a mod loader.", "O link é de \"{}\", que não está entre os jogos detectados com loader de mods.", link.domain),
            true,
        );
    };
    // Whoever is watching the downloads stays there.
    if ui.get_page() != 3 {
        ui.set_page(0);
        // The game that is open stays as it is, with its search.
        if state.current != Some(i) {
            ui.set_current(i as i32);
            select(ui, state, i);
        }
    }
    let game = state.games[i].clone();
    let id = downloads::add(game.steam.appid, &game.steam.name, link);
    download_and_install(ui.as_weak(), game, id, of_collection);
}

/// Downloads an item of the queue and installs it, off the UI thread.
fn download_and_install(weak: slint::Weak<AppWindow>, game: Game, id: u64, of_collection: bool) {
    let _ = weak.upgrade_in_event_loop(|ui| set_progress(&ui, tr!("Downloading…", "Baixando…")));
    std::thread::spawn(move || {
        let appid = game.steam.appid as i32;
        let game_name = game.steam.name.clone();
        let finish = |w: &slint::Weak<AppWindow>, msg: String, err: bool| {
            log::line(&msg);
            if err {
                notify(&tr!("Mod not installed", "Mod não instalado"), &msg, true);
            } else {
                notify(msg.split_once(": ").map_or(msg.as_str(), |(_, n)| n), &tr!("Installed in {game_name}", "Instalado em {game_name}"), false);
            }
            let _ = w.upgrade_in_event_loop(move |ui| ui.invoke_nxm_finished(appid, msg.into(), err));
        };
        let changed = || downloads_page::changed(&weak, Some(id));
        let dl = match downloads::run(id, &changed) {
            Ok(d) => d,
            Err(e) if e.is::<crate::fetch::Stopped>() => {
                let _ = weak.upgrade_in_event_loop(|ui| set_progress(&ui, ""));
                return;
            }
            Err(e) => return finish(&weak, tr!("Download failed: {e:#}", "Download falhou: {e:#}"), true),
        };
        let mod_id = dl.source.mod_id;
        let _ = weak.upgrade_in_event_loop(|ui| set_progress(&ui, tr!("Installing…", "Instalando…")));
        let fresh = downloads::take_fresh(&dl.source);
        let how = install::How { fresh, ..Default::default() };
        // A mod of a collection goes in the way its author chose.
        let made = crate::curated::waiting(&game, mod_id, dl.source.file_id).and_then(|c| crate::curated::load(&game, &c).ok());
        let installed = match &made {
            Some(m) => crate::curated::install(&game, m, &dl.path, &dl.mod_name, &dl.source, fresh),
            None => install::install_archive(&game, &dl.path, Some(dl.mod_name.clone()), Some(dl.source.clone()), &how),
        };
        match installed {
            Ok(rec) => {
                downloads::installed(&dl.path);
                changed();
                if let Some(text) = crate::curated::arrived(&game, &dl.source) {
                    return finish(&weak, text, false);
                }
                // Other games: the Nexus lists the mod's requirements. SMAPI mods are
                // checked from their manifests when the mods folder changes.
                if !of_collection {
                    ask_nexus_deps(&weak, &game, &rec.name, &dl.source);
                }
                match rec.warning.or_else(|| twin_warning(&game, &rec.name, mods::Source::of(&dl.source.domain))) {
                    Some(w) => finish(&weak, tr!("{} installed, but {w}", "{} instalado, mas {w}", rec.name), true),
                    None => finish(&weak, tr!("Installed: {}", "Instalado: {}", rec.name), false),
                }
            }
            Err(e) => match replace_prompt::stop(e) {
                Ok(stop) => {
                    let what = match &stop {
                        replace_prompt::Stop::Conflict(_) => tr!("It replaces files of other mods: choose in the window.", "Ele substitui arquivos de outros mods: escolha na janela."),
                        replace_prompt::Stop::Choose(_) => tr!("It asks what to install: choose in the window.", "Ele pergunta o que instalar: escolha na janela."),
                        replace_prompt::Stop::Needs(_) => tr!("It needs other downloads: choose in the window.", "Ele precisa de outros downloads: escolha na janela."),
                    };
                    notify(&dl.mod_name, &what, false);
                    let job = replace_prompt::Job::Archive { path: dl.path, name: Some(dl.mod_name), nexus: Some(dl.source), choices: None, fresh, get: false };
                    replace_prompt::ask(&weak, &game, vec![(job, stop)]);
                }
                Err(e) => finish(
                    &weak,
                    tr!("{}: {e:#} (the file was kept in {})", "{}: {e:#} (o arquivo ficou em {})", dl.mod_name, dl.path.display()),
                    true,
                ),
            },
        }
    });
}

/// Offers the download pages of what the mod's Nexus page says it needs. SMAPI mods are
/// checked from their manifests instead.
fn ask_nexus_deps(weak: &slint::Weak<AppWindow>, game: &Game, mod_name: &str, source: &crate::records::NexusSource) {
    // Mods for Reloaded-II say themselves what they need, and it is there by now.
    let known = || crate::records::load(game.steam.appid).mods.iter().any(|r| r.name == mod_name && crate::reloaded::is_mod(r));
    if !gamebanana::is(&source.domain)
        && game.loader != games::Loader::Smapi
        && !known()
        && let Ok(mut missing) = crate::deps::nexus_missing(game, source.mod_id)
        && {
            missing.retain(|d| !d.nexus_id.is_some_and(|id| import_list::coming(game.steam.appid, id)));
            !missing.is_empty()
        }
    {
        let (appid, name) = (game.steam.appid as i32, mod_name.to_string());
        let json = serde_json::to_string(&missing).unwrap_or_default();
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_deps_prompt(appid, name.into(), json.into()));
    }
}

/// ror2mm:// link from Thunderstore's "Install with Mod Manager" button. The link doesn't
/// say which game the package is for: the open game is tried first, then the others,
/// against Thunderstore's communities. Installs with dependencies, off the UI thread.
fn handle_thunderstore(ui: &AppWindow, state: &State, url: &str) {
    let r = match crate::thunderstore::PackageRef::parse(url) {
        Ok(r) => r,
        Err(e) => return set_msg(ui, tr!("Thunderstore link: {e:#}", "Link da Thunderstore: {e:#}"), true),
    };
    log::line(&format!("received thunderstore {}", r.full_name()));
    let mut games = state.games.clone();
    if let Some(i) = state.current {
        games.swap(0, i);
    }
    set_progress(ui, tr!("Looking up {} on Thunderstore…", "Procurando {} na Thunderstore…", r.full_name()));
    install_package(ui, r, None, games, false);
}

/// Installs a Thunderstore package with its dependencies off the UI thread: in `known`,
/// or in whichever of `games` the package is for. A link from the website (no `known`)
/// also gets a system notification, since the window may be behind the browser.
fn install_package(ui: &AppWindow, r: crate::thunderstore::PackageRef, known: Option<Game>, games: Vec<Game>, replace: bool) {
    let weak = ui.as_weak();
    let from_link = known.is_none();
    std::thread::spawn(move || {
        let finish = |w: &slint::Weak<AppWindow>, appid: i32, msg: String, err: bool| {
            log::line(&msg);
            if from_link {
                notify(&if err { tr!("Mod not installed", "Mod não instalado") } else { msg.clone() }, if err { &msg } else { "Thunderstore" }, err);
            }
            let _ = w.upgrade_in_event_loop(move |ui| ui.invoke_nxm_finished(appid, msg.into(), err));
        };
        let Some(game) = known.or_else(|| crate::thunderstore::game_for(&r, &games).cloned()) else {
            return finish(&weak, -1, tr!("{} is not for any of the detected games with BepInEx or MelonLoader.", "{} não é de nenhum dos jogos detectados com BepInEx ou MelonLoader.", r.full_name()), true);
        };
        let game = &game;
        let appid = game.steam.appid as i32;
        let w2 = weak.clone();
        let res = crate::thunderstore::install(game, &r, replace, |step| {
            let txt = tr!("Installing {step}…", "Instalando {step}…");
            let _ = w2.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
        });
        let game_name = &game.steam.name;
        match res {
            Ok(recs) => match recs.last() {
                Some(rec) => {
                    let deps = recs.len() - 1;
                    let msg = if deps > 0 {
                        tr!("Installed in {game_name}: {} (+{deps} dependencies)", "Instalado em {game_name}: {} (+{deps} dependências)", rec.name)
                    } else {
                        tr!("Installed in {game_name}: {}", "Instalado em {game_name}: {}", rec.name)
                    };
                    let twin = twin_warning(game, &rec.name, mods::Source::Thunderstore);
                    match recs.iter().find_map(|r| r.warning.clone()).or(twin) {
                        Some(w) => finish(&weak, appid, tr!("{msg}, but {w}", "{msg}, mas {w}"), true),
                        None => finish(&weak, appid, msg, false),
                    }
                }
                None => finish(&weak, appid, tr!("Nothing to install: only loader packs.", "Nada para instalar: só pacotes do loader."), false),
            },
            Err(e) => match replace_prompt::stop(e) {
                Ok(c) => replace_prompt::ask(&weak, game, vec![(replace_prompt::Job::Package(r.versioned()), c)]),
                Err(e) => finish(&weak, appid, tr!("{}: {e:#}", "{}: {e:#}", r.full_name()), true),
            },
        }
    });
}

/// Missing dependencies of the open game's mods (SMAPI manifests), off the UI thread.
fn check_deps(ui: &AppWindow, state: &State) {
    let Some(game) = state.game().cloned() else { return };
    if game.loader != games::Loader::Smapi {
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = crate::deps::smapi_missing(&game);
        let json = serde_json::to_string(&found).unwrap_or_default();
        let appid = game.steam.appid as i32;
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_deps_found(appid, json.into()));
    });
}

/// The missing dependencies of a mod that smapi.io or the Nexus know.
fn deps_wanted(game: &Game, missing: &[crate::deps::Missing]) -> Vec<nexus_get::Want> {
    missing.iter().filter_map(|d| Some(nexus_get::Want { domain: game.nexus_domain(), mod_id: d.nexus_id?, name: d.name.clone(), have: None, with_needs: false })).collect()
}

/// Asks to get the missing dependencies of a just-installed mod.
fn prompt_deps(ui: &AppWindow, state: &mut State, mod_name: &str, missing: &[crate::deps::Missing]) {
    let Some(game) = state.game().cloned() else { return };
    let names: Vec<&str> = missing.iter().map(|d| d.name.as_str()).collect();
    let wants = deps_wanted(&game, missing);
    let premium = ui.get_nexus_premium();
    let text = if wants.is_empty() {
        tr!("It needs {}, which is not installed. Look for it on the mod's page.", "Ele precisa de {}, que não está instalado. Procure na página do mod.", names.join(", "))
    } else if premium {
        tr!("It needs {}, which is not installed. Download it too?", "Ele precisa de {}, que não está instalado. Baixar também?", names.join(", "))
    } else {
        tr!(
            "It needs {}, which is not installed. Open the download pages? On each one, click \"Mod Manager Download\".",
            "Ele precisa de {}, que não está instalado. Abrir as páginas de download? Em cada uma, clique em \"Mod Manager Download\".",
            names.join(", ")
        )
    };
    if wants.is_empty() {
        return set_msg(ui, tr!("{mod_name}: {text}", "{mod_name}: {text}"), true);
    }
    let button = if premium { tr!("Download", "Baixar") } else { tr!("Open download pages", "Abrir páginas de download") };
    browse_tab::confirm(ui, state, &tr!("{mod_name} needs other mods", "{mod_name} precisa de outros mods"), &text, &button, browse_tab::Pending::GetAll(wants));
}

/// Installs or updates Thunderstore packages one after the other, each with its dependencies.
fn install_packages(ui: &AppWindow, game: Game, refs: Vec<crate::thunderstore::PackageRef>, update: bool) {
    let weak = ui.as_weak();
    ui.set_busy(true);
    std::thread::spawn(move || {
        let appid = game.steam.appid as i32;
        let (mut done, mut failed) = (0, Vec::new());
        for r in &refs {
            let w2 = weak.clone();
            let res = crate::thunderstore::install(&game, r, false, |step| {
                let txt = if update { tr!("Updating {step}…", "Atualizando {step}…") } else { tr!("Installing {step}…", "Instalando {step}…") };
                let _ = w2.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            });
            match res {
                Ok(_) => done += 1,
                Err(e) => {
                    log::line(&format!("update {}: {e:#}", r.full_name()));
                    failed.push(r.name.replace('_', " "));
                }
            }
        }
        let (msg, err) = match (done, failed.is_empty()) {
            (1, true) if !update => (tr!("1 mod installed.", "1 mod instalado."), false),
            (_, true) if !update => (tr!("{done} mods installed.", "{done} mods instalados."), false),
            _ if !update => (tr!("{done} installed; failed: {}", "{done} instalados; falharam: {}", failed.join(", ")), true),
            (_, true) if done == 1 => (tr!("1 mod updated.", "1 mod atualizado."), false),
            (_, true) => (tr!("{done} mods updated.", "{done} mods atualizados."), false),
            _ => (tr!("{done} updated; failed: {}", "{done} atualizados; falharam: {}", failed.join(", ")), true),
        };
        log::line(&msg);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            ui.invoke_nxm_finished(appid, msg.into(), err);
        });
    });
}

/// After an install: another mod with the same name from a different site (the same
/// mod twice usually means conflicts).
fn twin_warning(game: &Game, installed_name: &str, from: mods::Source) -> Option<String> {
    let key = crate::browse::normalize(installed_name);
    let twin = mods::list(game).into_iter().find(|m| m.source != from && crate::browse::normalize(&m.name) == key)?;
    let name = twin.name;
    Some(match twin.source {
        mods::Source::Nexus => tr!("\"{name}\" from the Nexus is also installed: keep only one", "o \"{name}\" do Nexus também está instalado: deixe só um"),
        mods::Source::Thunderstore => tr!("\"{name}\" from Thunderstore is also installed: keep only one", "o \"{name}\" da Thunderstore também está instalado: deixe só um"),
        mods::Source::GameBanana => tr!("\"{name}\" from GameBanana is also installed: keep only one", "o \"{name}\" do GameBanana também está instalado: deixe só um"),
        mods::Source::Unknown => tr!("\"{name}\" is also installed: keep only one", "o \"{name}\" também está instalado: deixe só um"),
    })
}

/// Nexus key status, read off the UI thread (the keyring can be slow).
fn refresh_nexus_status(ui: &AppWindow) {
    ui.set_handler_ok(desktop::is_nxm_handler());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let (txt, ok, premium) = match nexus::load_key() {
            None => (tr!("No key saved. Without it the website button can't download.", "Nenhuma chave salva. Sem ela o botão do site não consegue baixar."), false, false),
            Some(k) => match nexus::validate(&k) {
                Ok((name, premium)) => (connected(&name, premium), true, premium),
                Err(e) => (tr!("A key is saved, but it didn't work: {e:#}", "Há uma chave salva, mas não funcionou: {e:#}"), false, false),
            },
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_nexus_status(txt.into());
            ui.set_nexus_ok(ok);
            ui.set_nexus_premium(premium);
        });
    });
}

/// The first time the app opens: helps with the key of the Nexus. Only once, and not when there is one.
fn welcome(ui: &AppWindow) {
    if config::load().welcomed || std::env::var_os("LINMODS_SNAPSHOT").is_some() {
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let has_key = nexus::load_key().is_some();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let mut c = config::load();
            c.welcomed = true;
            config::save(&c);
            if !has_key {
                ui.invoke_show_setup(0);
            }
        });
    });
}

/// Saves a key the Nexus accepts, and says how it went. Off the UI thread.
fn use_key(weak: &slint::Weak<AppWindow>, key: &str) {
    let (txt, ok) = match nexus::validate(key) {
        Ok((name, premium)) => match nexus::save_key(key) {
            Ok(place) => (tr!("{}. Key saved {place}.", "{}. Chave guardada {place}.", connected(&name, premium)), true),
            Err(e) => (tr!("The key works, but it couldn't be saved: {e:#}", "A chave funciona, mas não deu para guardar: {e:#}"), false),
        },
        Err(e) => (tr!("Key not accepted: {e:#}", "Chave não aceita: {e:#}"), false),
    };
    let _ = weak.upgrade_in_event_loop(move |ui| {
        ui.set_key_busy(false);
        ui.set_nexus_status(txt.into());
        ui.set_nexus_ok(ok);
        nexus_get::learn(&ui);
    });
}

fn connected(name: &str, premium: bool) -> String {
    if premium { tr!("Signed in as {name} · premium account", "Conectado como {name} · conta premium") } else { tr!("Signed in as {name} · free account", "Conectado como {name} · conta gratuita") }
}

/// Test mode (development): LINMODS_SNAPSHOT=file.png saves a screenshot of the window
/// and quits. LINMODS_GAME picks the game (part of the name), LINMODS_PAGE=1 opens
/// Settings, LINMODS_MESSAGE shows a notice.
fn snapshot_mode(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    let Ok(out) = std::env::var("LINMODS_SNAPSHOT") else { return };
    if let Ok(q) = std::env::var("LINMODS_GAME") {
        let q = q.to_lowercase();
        let pos = state.borrow().games.iter().position(|g| g.steam.name.to_lowercase().contains(&q));
        if let Some(i) = pos {
            ui.set_current(i as i32);
            select(ui, &mut state.borrow_mut(), i);
        }
    }
    match std::env::var("LINMODS_PAGE").as_deref() {
        Ok("1") => {
            ui.set_page(1);
            ui.invoke_show_settings();
        }
        Ok("2") => {
            ui.set_page(2);
            ui.invoke_show_add_game();
        }
        Ok("3") => {
            ui.set_page(3);
            ui.invoke_show_downloads();
        }
        _ => {}
    }
    if let Some(step) = std::env::var("LINMODS_SETUP").ok().and_then(|s| s.parse().ok()) {
        ui.invoke_show_setup(step);
    }
    if let Ok(m) = std::env::var("LINMODS_MESSAGE") {
        for (i, part) in m.split('|').enumerate() {
            set_msg(ui, part.to_string(), i == 1);
        }
    }
    if let Ok(id) = std::env::var("LINMODS_PROPS") {
        ui.invoke_show_properties(id.into());
    }
    if std::env::var("LINMODS_SORT_DESC").as_deref() == Ok("1") {
        ui.set_sort_desc(true);
        ui.invoke_filter_changed(ui.get_filter());
    }
    if std::env::var("LINMODS_PANEL").as_deref() == Ok("1") {
        ui.set_panel_open(true);
        ui.invoke_open_panel();
    }
    // Real flows without a mouse: drop a file, ask to restore, and answer the dialog.
    if let Ok(f) = std::env::var("LINMODS_DROP") {
        install_files(ui, &state.borrow(), vec![f.into()]);
    }
    if std::env::var("LINMODS_HUNT").as_deref() == Ok("1") {
        ui.invoke_find_broken();
    }
    if std::env::var("LINMODS_PROBLEMS").as_deref() == Ok("1") {
        ui.set_problems_open(true);
    }
    if std::env::var("LINMODS_RESTORE").as_deref() == Ok("1") {
        ui.invoke_restore_game();
    }
    if let Ok(v) = std::env::var("LINMODS_IMPORT") {
        ui.invoke_import_list();
        ui.set_confirm_value(v.into());
    }
    if let Some(tab) = std::env::var("LINMODS_TAB").ok().and_then(|t| t.parse().ok()) {
        ui.set_game_tab(tab);
        ui.invoke_open_plugins();
    }
    if std::env::var("LINMODS_ACCEPT").as_deref() == Ok("1") {
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(900), move || {
            if let Some(ui) = weak.upgrade().filter(|ui| ui.get_confirm_open()) {
                ui.set_confirm_open(false);
                ui.invoke_confirm_accept();
            }
        });
    }
    let weak = ui.as_weak();
    let delay = std::env::var("LINMODS_SNAPSHOT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(1800);
    slint::Timer::single_shot(std::time::Duration::from_millis(delay), move || {
        let Some(ui) = weak.upgrade() else { return };
        match ui.window().take_snapshot() {
            Ok(buf) => {
                let f = std::fs::File::create(&out).expect("arquivo do print");
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), buf.width(), buf.height());
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut w = enc.write_header().expect("png");
                w.write_image_data(buf.as_bytes()).expect("png");
            }
            Err(e) => eprintln!("print falhou: {e}"),
        }
        let _ = slint::quit_event_loop();
    });
}

/// The languages in Settings, and the chosen one.
fn show_languages(ui: &AppWindow, chosen: &str) {
    let langs = &crate::i18n::LANGS;
    let names: Vec<slint::SharedString> = std::iter::once(tr!("Automatic", "Automático").into()).chain(langs.iter().map(|l| l.2.into())).collect();
    ui.set_languages(ModelRc::new(VecModel::from(names)));
    ui.set_lang_mode(langs.iter().position(|l| l.0 == chosen).map_or(0, |i| i as i32 + 1));
}

/// The choices of size in Settings, in percent.
const SIZES: [u32; 6] = [0, 100, 125, 150, 175, 200];

/// Original WAYLAND_DISPLAY, when the app opens through XWayland (see `prefer_x11`).
static WAYLAND_DISPLAY: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// Dragging files onto the window only works on X11: winit (Slint's windowing layer)
/// doesn't implement drag and drop on Wayland yet. With XWayland available, the app
/// opens through it (LINMODS_WAYLAND=1 forces Wayland). Must run before any thread.
pub fn prefer_x11() {
    if std::env::var_os("LINMODS_WAYLAND").is_some() || std::env::var_os("DISPLAY").is_none() {
        return;
    }
    if let Some(w) = std::env::var_os("WAYLAND_DISPLAY") {
        let _ = WAYLAND_DISPLAY.set(w);
        // Without Xft.dpi, winit computes the scale from the monitor's physical size and
        // the window opened about 33% larger than on Wayland. With Xft.dpi (KDE sets it
        // when there is scaling), the system's choice wins.
        let xft = Command::new("xrdb")
            .arg("-query")
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Xft.dpi"));
        // SAFETY: called at the start of main, with a single thread.
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
            if !xft && std::env::var_os("WINIT_X11_SCALE_FACTOR").is_none() {
                std::env::set_var("WINIT_X11_SCALE_FACTOR", "1");
            }
        }
    }
}

/// One install at a time: dragging several files starts several threads, and each
/// game's record is read and rewritten whole.
static INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn is_archive(p: &std::path::Path) -> bool {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| matches!(e.as_str(), "zip" | "7z" | "rar"))
}

/// A profile saved by this app or by r2modman.
fn is_profile(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("r2z")) || crate::wabbajack::is_list(p)
}

/// Installs files dropped on the window into the open game.
fn install_files(ui: &AppWindow, state: &State, files: Vec<PathBuf>) {
    if ui.get_page() != 0 {
        return set_msg(ui, tr!("Open a game before dropping the file.", "Abra um jogo antes de soltar o arquivo."), true);
    }
    let Some(game) = state.game().cloned() else {
        return set_msg(ui, tr!("Open a game before dropping the file.", "Abra um jogo antes de soltar o arquivo."), true);
    };
    if let Some(p) = files.iter().find(|f| is_profile(f)) {
        return import_list::file(ui, game, p.clone());
    }
    let (ok, bad): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| is_archive(f));
    for b in bad {
        set_msg(ui, tr!("{}: not a .zip, .7z or .rar file.", "{}: não é .zip, .7z nem .rar.", b.file_name().unwrap_or_default().to_string_lossy()), true);
    }
    if ok.is_empty() {
        return;
    }
    set_progress(ui, tr!("Installing in {}…", "Instalando em {}…", game.steam.name));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let (mut results, mut conflicts) = (Vec::new(), Vec::new());
        for f in &ok {
            let name = install::clean_stem(f);
            results.push(match install::install_archive(&game, f, None, None, &install::How::default()) {
                Ok(rec) => match rec.warning {
                    Some(w) => (tr!("{} installed, but {w}", "{} instalado, mas {w}", rec.name), true),
                    None => (tr!("Installed: {}", "Instalado: {}", rec.name), false),
                },
                Err(e) => match replace_prompt::stop(e) {
                    Ok(c) => {
                        conflicts.push((replace_prompt::Job::archive(f), c));
                        continue;
                    }
                    Err(e) => (format!("{name}: {e:#}"), true),
                },
            });
        }
        replace_prompt::ask(&weak, &game, conflicts);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_progress(SharedString::new());
            for (m, e) in results {
                set_msg(&ui, m, e);
            }
            ui.invoke_filter_changed(ui.get_filter());
        });
    });
}

fn unity_items() -> Vec<UnityItem> {
    loaders::unity_games_without_loader()
        .into_iter()
        .map(|u| UnityItem {
            appid: u.steam.appid as i32,
            unreal: false,
            linux: u.native,
            name: u.steam.name.clone().into(),
            kind: format!("Unity · {}{}{}", if u.il2cpp { "IL2CPP" } else { "Mono" }, if u.native { " · Linux" } else { "" }, u.steam.other.as_ref().map(|o| format!(" · {}", o.name)).unwrap_or_default()).into(),
            icon: load_image(steam::icon(u.steam.appid)),
        })
        .chain(loaders::unknown_unreal_games().into_iter().map(|g| UnityItem {
            appid: g.appid as i32,
            unreal: true,
            linux: false,
            kind: format!("Unreal Engine{}", g.other.as_ref().map(|o| format!(" · {}", o.name)).unwrap_or_default()).into(),
            icon: load_image(steam::icon(g.appid)),
            name: g.name.into(),
        }))
        .collect()
}

fn install_me3(ui: &AppWindow, appid: i32) {
    ui.set_installing(appid);
    set_progress(ui, tr!("Downloading {}…", "Baixando o {}…", crate::me3::NAME));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let r = crate::me3::install(|_, _| {}).and_then(|v| {
            log::line(&format!("me3 {v} installed"));
            games::find(&appid.to_string()).map_or(Ok(()), |g| crate::bethesda::prepare(&g))
        });
        let (msg, err) = match r {
            Ok(()) => (tr!("me3 installed. \"Play\" starts the game with the mods.", "me3 instalado. O \"Jogar\" abre o jogo com os mods."), false),
            Err(e) => (tr!("Couldn't install {}: {e:#}", "Não deu para instalar o {}: {e:#}", crate::me3::NAME), true),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_loader_finished(appid, msg.into(), err));
    });
}

fn install_loader(ui: &AppWindow, state: &State, appid: i32, which: &str) {
    let loader = match which.to_lowercase().as_str() {
        "melonloader" => games::Loader::MelonLoader,
        "bepinex" => games::Loader::BepInEx,
        "smapi" => games::Loader::Smapi,
        "unreal" => {
            let Some(g) = games::installed().into_iter().find(|g| g.appid as i32 == appid) else { return };
            let (msg, err) = match crate::defs::add_unreal(&g) {
                Ok(()) => (tr!("{} is in the list now.", "{} já está na lista.", g.name), false),
                Err(e) => (format!("{e:#}"), true),
            };
            // Asked from inside a callback that holds the state: it runs right after.
            let weak = ui.as_weak();
            let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_loader_finished(appid, msg.into(), err));
            return;
        }
        crate::me3::NAME => return install_me3(ui, appid),
        _ => return,
    };
    let game = state
        .games
        .iter()
        .find(|g| g.steam.appid as i32 == appid)
        .map(|g| g.steam.clone())
        .or_else(|| games::installed().into_iter().find(|g| g.appid as i32 == appid));
    let Some(game) = game else { return };
    ui.set_installing(appid);
    set_progress(ui, tr!("Downloading {}…", "Baixando o {}…", loader.label()));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut last = u64::MAX;
        let w2 = weak.clone();
        let label = loader.label();
        let r = loaders::install(&game, loader, |done, total| {
            let step = (done * 100).checked_div(total).unwrap_or(done / (1024 * 1024));
            if step != last {
                last = step;
                let txt = if total > 0 { tr!("Downloading {label}… {step}%", "Baixando o {label}… {step}%") } else { tr!("Downloading {label}… {step} MB", "Baixando o {label}… {step} MB") };
                let _ = w2.upgrade_in_event_loop(move |ui| set_progress(&ui, txt));
            }
        });
        let (msg, err) = match r {
            Ok(file) => {
                if let Some(g) = games::find(&appid.to_string())
                    && loader != games::Loader::Smapi
                    && loaders::linux_unity(g.dir()).is_none()
                    && let Err(e) = crate::proton::fix(&g)
                {
                    log::line(&format!("override after the loader install: {e:#}"));
                }
                log::line(&format!("loader installed: {file} in {}", game.dir.display()));
                if loader == games::Loader::Smapi {
                    (tr!("{label} installed. Mods load the next time the game starts.", "{label} instalado. Os mods carregam na próxima vez que o jogo abrir."), false)
                } else {
                    (tr!("{label} installed. Start the game once so it can finish setting itself up.", "{label} instalado. Abra o jogo uma vez para ele terminar de se configurar."), false)
                }
            }
            Err(e) => (tr!("Couldn't install {label}: {e:#}", "Não deu para instalar o {label}: {e:#}"), true),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_loader_finished(appid, msg.into(), err));
    });
}

pub fn run(initial_nxm: Option<String>) -> anyhow::Result<()> {
    desktop::refresh_desktop_file();
    let ui = AppWindow::new()?;
    // Only works after the platform exists (AppWindow::new creates it).
    let app_id = std::env::var("LINMODS_APP_ID").unwrap_or_else(|_| "lin-mods".into());
    let _ = slint::set_xdg_app_id(app_id);
    let state = Rc::new(RefCell::new(State {
        games: games::moddable_games(),
        current: None,
        updates: Default::default(),
        deprecated: Default::default(),
        checked: Default::default(),
        icons: Default::default(),
        browse: Vec::new(),
        browse_gen: 0,
        pending: None,
        pick: None,
        files_of: String::new(),
        picked: Vec::new(),
        picked_in: 0,
        with_needs: Default::default(),
        filter: Default::default(),
        selection: Default::default(),
        deps: Default::default(),
        deps_seen: None,
    }));

    {
        let lang = config::load().lang;
        crate::i18n::apply(&lang);
        show_languages(&ui, &lang);
    }
    let size = config::load().size;
    ui.set_size_mode(SIZES.iter().position(|s| *s == size).unwrap_or(0) as i32);
    apply_theme(&ui);
    notes_init(&ui);
    let _ = WINDOW.set(ui.as_weak());
    {
        let weak = ui.as_weak();
        ui.on_open_panel(move || {
            let Some(ui) = weak.upgrade() else { return };
            NOTES.with(|c| {
                if let Some(n) = c.borrow_mut().as_mut() {
                    n.unseen = 0;
                    for (i, t) in n.stamps.iter().enumerate() {
                        if let Some(mut row) = n.history.row_data(i) {
                            row.when = ago(*t).into();
                            n.history.set_row_data(i, row);
                        }
                    }
                }
            });
            ui.set_unseen(0);
        });
    }
    ui.on_clear_notices(|| {
        NOTES.with(|c| {
            if let Some(n) = c.borrow_mut().as_mut() {
                n.history.clear();
                n.stamps.clear();
            }
        });
    });
    ui.on_dismiss_toast(remove_toast);
    {
        let state = state.clone();
        ui.on_open_mod_folder(move |id| {
            if let Some(p) = state.borrow().game().and_then(|g| mods::mod_path(g, &id)) {
                show_in_folder(&p);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_show_properties(move |id| {
            let Some(ui) = weak.upgrade() else { return };
            let Some((title, rows)) = state.borrow().game().and_then(|g| properties(g, &id)) else { return };
            ui.set_props_title(title.into());
            ui.set_props(ModelRc::new(VecModel::from(rows)));
            ui.set_props_open(true);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_check_updates(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let Some(appid) = st.game().map(|g| g.steam.appid) else { return };
            check_updates(&ui, &mut st, appid, true);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_show_add_game(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_unity_games(ModelRc::new(VecModel::from(unity_items())));
                // r2modman profiles need Thunderstore's game list (network the first time).
                let weak = weak.clone();
                std::thread::spawn(move || {
                    let list: Vec<(i32, String, String, usize)> =
                        crate::r2modman::profiles().into_iter().map(|p| (p.game.appid as i32, p.game.name, p.name, p.mods)).collect();
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        let items: Vec<ProfileItem> = list
                            .into_iter()
                            .map(|(appid, game, profile, n)| ProfileItem {
                                appid,
                                game: game.into(),
                                profile: profile.into(),
                                count: if n == 1 { tr!("1 mod", "1 mod") } else { tr!("{n} mods", "{n} mods") }.into(),
                                icon: load_image(steam::icon(appid as u32)),
                            })
                            .collect();
                        ui.set_r2_profiles(ModelRc::new(VecModel::from(items)));
                    });
                });
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_import_profile(move |appid, profile| {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_installing(appid);
            let weak = weak.clone();
            std::thread::spawn(move || {
                let _lock = INSTALL_LOCK.lock();
                let found = crate::r2modman::profiles().into_iter().find(|p| p.game.appid as i32 == appid && p.name == profile.as_str());
                let (msg, err) = match found.map(|p| (crate::r2modman::import(&p), p)) {
                    Some((Ok(r), p)) => {
                        let mut m = tr!("{} mods imported into {} from r2modman.", "{} mods importados do r2modman para o {}.", r.mods, p.game.name);
                        if r.loader_installed {
                            m.push_str(&tr!(" BepInEx was installed too.", " O BepInEx também foi instalado."));
                        }
                        (m, false)
                    }
                    Some((Err(e), _)) => (tr!("Import failed: {e:#}", "A importação falhou: {e:#}"), true),
                    None => (tr!("Profile not found.", "Perfil não encontrado."), true),
                };
                log::line(&msg);
                let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_loader_finished(appid, msg.into(), err));
            });
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_install_loader(move |appid, which| {
            if let Some(ui) = weak.upgrade() {
                install_loader(&ui, &state.borrow(), appid, &which);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_loader_finished(move |appid, msg, err| {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_installing(-1);
            set_msg(&ui, msg, err);
            if err {
                return;
            }
            // The game now has a loader: it joins (or updates in) the list and opens.
            let mut st = state.borrow_mut();
            st.games = games::moddable_games();
            ui.set_games(ModelRc::new(VecModel::from(game_items(&st.games))));
            ui.set_unity_games(ModelRc::new(VecModel::from(unity_items())));
            if let Some(i) = st.games.iter().position(|g| g.steam.appid as i32 == appid) {
                ui.set_page(0);
                ui.set_current(i as i32);
                select(&ui, &mut st, i);
            }
        });
    }
    {
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
        let (weak, state) = (ui.as_weak(), state.clone());
        // X11 sends one event per file; group the ones that arrive together.
        let pending: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
        let held = std::cell::Cell::new(slint::winit_030::winit::keyboard::ModifiersState::empty());
        ui.window().on_winit_window_event(move |_, ev| {
            let Some(ui) = weak.upgrade() else { return EventResult::Propagate };
            match ev {
                WindowEvent::ModifiersChanged(m) => held.set(m.state()),
                // Another screen: the size chosen in Settings goes on top of its own.
                WindowEvent::ScaleFactorChanged { .. } => {
                    let weak = weak.clone();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if let Some(ui) = weak.upgrade() {
                            keys::apply_size(&ui);
                        }
                    });
                }
                WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                    let now = ui.global::<Keys>();
                    if let Some(act) = keys::of_keyboard(&event.logical_key, held.get(), now.get_typing(), now.get_popup()) {
                        keys::press(&ui, act);
                        return EventResult::PreventDefault;
                    }
                }
                WindowEvent::HoveredFile(_) => ui.set_drop_hover(true),
                WindowEvent::HoveredFileCancelled => ui.set_drop_hover(false),
                WindowEvent::DroppedFile(p) => {
                    ui.set_drop_hover(false);
                    let first = pending.borrow().is_empty();
                    pending.borrow_mut().push(p.clone());
                    if first {
                        let (weak, state, pending) = (weak.clone(), state.clone(), pending.clone());
                        slint::Timer::single_shot(std::time::Duration::from_millis(150), move || {
                            let files = std::mem::take(&mut *pending.borrow_mut());
                            if let Some(ui) = weak.upgrade() {
                                install_files(&ui, &state.borrow(), files);
                            }
                        });
                    }
                }
                _ => return EventResult::Propagate,
            }
            EventResult::Propagate
        });
    }
    ui.set_games(ModelRc::new(VecModel::from(game_items(&state.borrow().games))));

    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_select_game(move |i| {
            if let Some(ui) = weak.upgrade() {
                select(&ui, &mut state.borrow_mut(), i as usize);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_filter_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                refresh_mods(&ui, &state.borrow());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_play(move || {
            let Some(g) = state.borrow().game().cloned() else { return };
            let weak = weak.clone();
            std::thread::spawn(move || {
                let started = std::time::SystemTime::now();
                match crate::play::run(&g) {
                    Err(e) => {
                        log::line(&format!("{e:#}"));
                        let text = tr!("Couldn't open {}: {e:#}", "Não deu para abrir {}: {e:#}", g.steam.name);
                        let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, text, true));
                    }
                    Ok(()) => problems_prompt::check(&weak, g, Some(started)),
                }
            });
        });
    }
    {
        let state = state.clone();
        ui.on_open_folder(move || {
            if let Some(g) = state.borrow().game() {
                let dir = g.mods_dir();
                let _ = std::fs::create_dir_all(&dir);
                open(&dir.to_string_lossy());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_add_mod(move || {
            let Some(ui) = weak.upgrade() else { return };
            let Some(game) = state.borrow().game().cloned() else { return };
            ui.set_busy(true);
            let weak = weak.clone();
            // The file picker and the extraction run off the UI thread.
            std::thread::spawn(move || {
                let _lock = INSTALL_LOCK.lock();
                let files = rfd::FileDialog::new()
                    .set_title(tr!("Choose the mod files", "Escolha os arquivos do mod"))
                    .add_filter(tr!("Mod archives", "Arquivos de mod"), &["zip", "7z", "rar", "r2z", "wabbajack"])
                    .pick_files()
                    .unwrap_or_default();
                if let Some(p) = files.iter().find(|f| is_profile(f)).cloned() {
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        ui.set_busy(false);
                        import_list::file(&ui, game, p);
                    });
                    return;
                }
                let (mut ok, mut conflicts) = (Vec::new(), Vec::new());
                let mut errors = Vec::new();
                for f in &files {
                    let name = install::clean_stem(f);
                    match install::install_archive(&game, f, None, None, &install::How::default()) {
                        Ok(rec) => match rec.warning {
                            Some(w) => errors.push(tr!("{name} installed, but {w}", "{name} instalado, mas {w}")),
                            None => ok.push(name),
                        },
                        Err(e) => match replace_prompt::stop(e) {
                            Ok(c) => conflicts.push((replace_prompt::Job::archive(f), c)),
                            Err(e) => errors.push(format!("{name}: {e:#}")),
                        },
                    }
                }
                replace_prompt::ask(&weak, &game, conflicts);
                let (msg, is_err) = if !errors.is_empty() {
                    (tr!("Failed — {}", "Falhou — {}", errors.join(" | ")), true)
                } else if ok.len() == 1 {
                    (tr!("Installed: {}", "Instalado: {}", ok[0]), false)
                } else if !ok.is_empty() {
                    (tr!("{} mods installed", "{} mods instalados", ok.len()), false)
                } else {
                    (String::new(), false)
                };
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_busy(false);
                    set_msg(&ui, msg, is_err);
                    ui.invoke_filter_changed(ui.get_filter());
                });
            });
        });
    }

    {
        let state = state.clone();
        let weak = ui.as_weak();
        ui.on_nxm_received(move |url| {
            if let Some(ui) = weak.upgrade() {
                if let Some(file) = url.strip_prefix(crate::web::FILE) {
                    nexus_get::by_hand(&ui, &mut state.borrow_mut(), file);
                } else if url.starts_with("ror2mm://") {
                    handle_thunderstore(&ui, &state.borrow(), &url);
                } else if let Some(l) = crate::collections::parse(&url) {
                    log::line(&format!("received collection {} of {}", l.slug, l.domain));
                    import_list::collection(&ui, &mut state.borrow_mut(), l);
                } else {
                    handle_nxm(&ui, &mut state.borrow_mut(), &url);
                }
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_file_received(move |path| {
            if let Some(ui) = weak.upgrade() {
                ui.set_page(0);
                install_files(&ui, &state.borrow(), vec![path.as_str().into()]);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_nxm_finished(move |appid, msg, err| {
            let Some(ui) = weak.upgrade() else { return };
            set_msg(&ui, msg, err);
            let mut st = state.borrow_mut();
            if let Some(g) = st.game().filter(|g| g.steam.appid as i32 == appid).cloned() {
                // Updated mods drop their "→ new version" mark.
                for m in mods::list(&g) {
                    if let (Some(k), Some(v)) = (update_key(&m), &m.version)
                        // Known by its file: another one has another key.
                        && !m.nexus.as_ref().is_some_and(|n| k.ends_with(&format!(":{}", n.file_id)))
                        && st.updates.get(&(g.steam.appid, k.clone())).is_some_and(|new| !nexus::is_newer(new, v))
                    {
                        st.updates.remove(&(g.steam.appid, k));
                    }
                }
                refresh_mods(&ui, &st);
                show_status(&ui, &g);
                browse_tab::reclassify(&ui, &mut st);
                // A new icon.png (installed or updated package) needs its thumbnail.
                let icons: Vec<PathBuf> = mods::list(&g).into_iter().filter_map(|m| m.icon_src).collect();
                let weak = ui.as_weak();
                std::thread::spawn(move || {
                    if icons.iter().filter(|p| crate::meta::ensure_local_icon(p).is_some()).count() > 0 {
                        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_updates_found(appid, "{}".into()));
                    }
                });
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_show_settings(move || {
            if let Some(ui) = weak.upgrade() {
                refresh_nexus_status(&ui);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_save_key(move |key| {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_key_busy(true);
            let weak = weak.clone();
            let key = key.to_string();
            std::thread::spawn(move || use_key(&weak, &key));
        });
    }
    ui.set_can_sign_in(crate::nexus_login::available());
    {
        let weak = ui.as_weak();
        ui.on_sign_in(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_key_busy(true);
            ui.set_nexus_status(tr!("Accept in the page that opened in your browser.", "Aceite na página que abriu no navegador.").into());
            let weak = weak.clone();
            std::thread::spawn(move || match crate::nexus_login::run(open) {
                Ok(key) => use_key(&weak, &key),
                Err(e) => {
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        ui.set_key_busy(false);
                        ui.set_nexus_status(tr!("Not signed in: {e:#}", "Não conectado: {e:#}").into());
                    });
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_clear_key(move || {
            nexus::clear_key();
            if let Some(ui) = weak.upgrade() {
                ui.set_nexus_ok(false);
                ui.set_nexus_premium(false);
                ui.invoke_nexus_account_changed();
                ui.set_nexus_status(tr!("Key deleted.", "Chave apagada.").into());
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_register_handler(move || {
            let Some(ui) = weak.upgrade() else { return };
            match desktop::register_nxm_handler() {
                Ok(()) => set_msg(&ui, tr!("Done: the Nexus and Thunderstore download buttons now open here.", "Pronto: os botões de download do Nexus e da Thunderstore agora abrem aqui."), false),
                Err(e) => set_msg(&ui, tr!("Couldn't register: {e:#}", "Não deu para registrar: {e:#}"), true),
            }
            ui.set_handler_ok(desktop::is_nxm_handler());
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_filter(move |i| {
            if let Some(ui) = weak.upgrade() {
                browse_tab::ask_filter(&ui, &mut state.borrow_mut(), i as usize);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_filter_clear(move || {
            if let Some(ui) = weak.upgrade() {
                browse_tab::clear_filter(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_search(move || {
            if let Some(ui) = weak.upgrade() {
                browse_tab::search(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_browse_query_edited(move |_| {
            if let Some(ui) = weak.upgrade() {
                browse_tab::query_edited(&ui);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_results(move |generation, json, err| {
            if let Some(ui) = weak.upgrade() {
                browse_tab::on_results(&ui, &mut state.borrow_mut(), generation, &json, &err);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_icons(move |generation| {
            let st = state.borrow();
            if let Some(ui) = weak.upgrade()
                && generation as u64 == st.browse_gen
            {
                browse_tab::refresh_items(&ui, &st);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_pick(move |id| {
            if let Some(ui) = weak.upgrade() {
                browse_tab::pick(&ui, &mut state.borrow_mut(), &id);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_with_needs(move |id| {
            if let Some(ui) = weak.upgrade() {
                browse_tab::toggle_needs(&ui, &mut state.borrow_mut(), &id);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_hide(move |page| {
            if let Some(ui) = weak.upgrade() {
                browse_tab::hide(&ui, &state.borrow(), &page);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_hidden_changed(move || {
            if let Some(ui) = weak.upgrade() {
                browse_tab::refresh_items(&ui, &state.borrow());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_pick_clear(move || {
            if let Some(ui) = weak.upgrade() {
                browse_tab::clear_picked(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_pick_get(move || {
            if let Some(ui) = weak.upgrade() {
                browse_tab::ask_picked(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_browse_install(move |id| {
            if let Some(ui) = weak.upgrade() {
                browse_tab::install(&ui, &mut state.borrow_mut(), &id);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_confirm_accept(move || {
            if let Some(ui) = weak.upgrade() {
                browse_tab::confirm_accept(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_replace_prompt(move |appid, files, jobs| {
            if let Some(ui) = weak.upgrade() {
                replace_prompt::on_prompt(&ui, &mut state.borrow_mut(), appid, &files, &jobs);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_needs_prompt(move |appid, name, list, jobs| {
            if let Some(ui) = weak.upgrade() {
                replace_prompt::on_needs(&ui, &mut state.borrow_mut(), appid, &name, &list, &jobs);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_restore_game(move || {
            if let Some(ui) = weak.upgrade() {
                replace_prompt::ask_restore(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_restore_finished(move |msg, err| {
            if let Some(ui) = weak.upgrade() {
                replace_prompt::on_restored(&ui, &mut state.borrow_mut(), &msg, err);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_update_mod(move |id| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(g) = state.borrow().game().cloned() else { return };
            let Some(m) = mods::list(&g).into_iter().find(|m| m.id == id.as_str()) else { return };
            match (&m.ts_key, &m.nexus_key) {
                (Some((ns, n)), _) => {
                    let r = crate::thunderstore::PackageRef { namespace: ns.clone(), name: n.clone(), version: None };
                    install_packages(&ui, g, vec![r], true);
                }
                _ => {
                    if let Some(want) = nexus_want(&m) {
                        // With a page to click on, it waits for the others.
                        if want.domain.eq_ignore_ascii_case(&g.nexus_domain()) && !ui.get_nexus_premium() {
                            return browse_tab::pick_update(&ui, &mut state.borrow_mut(), &want);
                        }
                        nexus_get::one(&ui, g, want);
                    }
                }
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_update_all(move || {
            let Some(ui) = weak.upgrade() else { return };
            let st = state.borrow();
            let Some(g) = st.game().cloned() else { return };
            let (packages, rest): (Vec<_>, Vec<_>) = updatable(&st, &g, mods::list(&g)).into_iter().partition(|m| m.ts_key.is_some());
            let wants: Vec<_> = rest.iter().filter_map(nexus_want).collect();
            if !wants.is_empty() {
                nexus_get::many(&ui, g.clone(), wants);
            }
            let refs: Vec<_> = packages
                .into_iter()
                .filter_map(|m| m.ts_key.map(|(ns, n)| crate::thunderstore::PackageRef { namespace: ns, name: n, version: None }))
                .collect();
            if !refs.is_empty() {
                install_packages(&ui, g, refs, true);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_deps_found(move |appid, json| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let Some(g) = st.game().filter(|g| g.steam.appid as i32 == appid).cloned() else { return };
            st.deps = serde_json::from_str(&json).unwrap_or_default();
            let ids: std::collections::HashSet<String> = mods::list(&g).into_iter().map(|m| m.id).collect();
            // A mod that appeared since the last check and lacks something: ask now.
            let fresh: Vec<String> = match &st.deps_seen {
                Some((a, seen)) if *a == g.steam.appid => ids.iter().filter(|i| !seen.contains(*i) && st.deps.contains_key(*i)).cloned().collect(),
                _ => Vec::new(),
            };
            st.deps_seen = Some((g.steam.appid, ids));
            refresh_mods(&ui, &st);
            if let Some(id) = fresh.first() {
                let missing = st.deps.get(id).cloned().unwrap_or_default();
                let name = mods::list(&g).into_iter().find(|m| &m.id == id).map(|m| m.name).unwrap_or_else(|| id.clone());
                prompt_deps(&ui, &mut st, &name, &missing);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_deps_prompt(move |appid, name, json| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            if st.game().is_some_and(|g| g.steam.appid as i32 == appid) {
                let missing: Vec<crate::deps::Missing> = serde_json::from_str(&json).unwrap_or_default();
                prompt_deps(&ui, &mut st, &name, &missing);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_get_deps(move |id| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let Some(g) = st.game().cloned() else { return };
            let missing = st.deps.get(id.as_str()).cloned().unwrap_or_default();
            let wants = deps_wanted(&g, &missing);
            if wants.is_empty() {
                let name = missing.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
                return set_msg(&ui, tr!("{name}: not found on the Nexus; look for it on the mod's page.", "{name}: não achei no Nexus; procure na página do mod."), true);
            }
            nexus_get::many(&ui, g, wants);
            st.pending = None;
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_copy_diagnostics(move || {
            let Some(ui) = weak.upgrade() else { return };
            if copy_text(&crate::diagnose::report(state.borrow().game())) {
                set_msg(&ui, tr!("Copied. Look it over before you post it.", "Copiado. Dê uma olhada antes de publicar."), false);
            } else {
                set_msg(&ui, tr!("Couldn't copy (wl-copy or xclip is missing). In a terminal, use: lin-mods diagnose", "Não deu para copiar (falta o wl-copy ou xclip). No terminal, use: lin-mods diagnose"), true);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_setup_shown(move || {
            let weak = weak.clone();
            std::thread::spawn(move || {
                let on = desktop::is_nxm_handler();
                let _ = weak.upgrade_in_event_loop(move |ui| ui.set_handler_ok(on));
            });
        });
    }
    ui.on_open_key_page(|| open_download(nexus::API_KEYS_PAGE));
    ui.on_open_url(|u| open_to_read(&u));
    ui.set_can_own_window(crate::web::available());
    ui.set_window_mode(crate::config::load().use_browser.into());
    ui.set_window_used(crate::web::has_data());
    ui.on_window_changed(|i| {
        let mut c = crate::config::load();
        c.use_browser = i == 1;
        crate::config::save(&c);
    });
    let weak = ui.as_weak();
    ui.on_forget_window(move || {
        let Some(ui) = weak.upgrade() else { return };
        match crate::web::forget() {
            Ok(()) => set_msg(&ui, tr!("Signed out of the Nexus in lin-mods' window.", "Você saiu do Nexus na janela do lin-mods."), false),
            Err(e) => set_msg(&ui, e.to_string(), true),
        }
        ui.set_window_used(crate::web::has_data());
    });
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_updates_found(move |appid, json| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let map: std::collections::HashMap<String, String> = serde_json::from_str(&json).unwrap_or_default();
            let (old, map): (Vec<_>, Vec<_>) = map.into_iter().partition(|(k, _)| k.starts_with("old:"));
            st.deprecated.extend(old.into_iter().map(|(k, _)| k[4..].to_string()));
            let n = map.len();
            for (k, v) in map {
                st.updates.insert((appid as u32, k), v);
            }
            if st.game().is_some_and(|g| g.steam.appid as i32 == appid) {
                refresh_mods(&ui, &st);
                if n > 0 {
                    browse_tab::reclassify(&ui, &mut st);
                    set_msg(&ui, if n == 1 { tr!("1 mod has a new version.", "1 mod tem versão nova.") } else { tr!("{n} mods have a new version.", "{n} mods têm versão nova.") }, false);
                }
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_pages_changed(move || {
            if let (Some(ui), Some(g)) = (weak.upgrade(), state.borrow().game()) {
                ui.set_pages_left(import_list::left(g.steam.appid) as i32);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_pages_go(move |on| {
            if let (Some(ui), Some(g)) = (weak.upgrade(), state.borrow().game()) {
                import_list::go_on(&ui, g.steam.appid, on);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_nexus_account_changed(move || {
            if let Some(ui) = weak.upgrade() {
                refresh_mods(&ui, &state.borrow());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_gamebanana_found(move |appid, there| {
            if let Some(ui) = weak.upgrade()
                && state.borrow().game().is_some_and(|g| g.steam.appid == appid as u32)
            {
                ui.set_has_gamebanana(there);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_show_gallery(move || {
            if let Some(ui) = weak.upgrade() {
                import_list::gallery(&ui, &state.borrow());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_gallery_found(move |appid, json| {
            if let Some(ui) = weak.upgrade() {
                import_list::gallery_found(&ui, &mut state.borrow_mut(), appid, &json);
            }
        });
    }
    nexus_get::learn(&ui);
    downloads_page::connect(&ui, &state);
    versions_prompt::connect(&ui, &state);
    selection::connect(&ui, &state);
    labels_menu::connect(&ui, &state);
    files_prompt::connect(&ui, &state);
    problems_prompt::connect(&ui, &state);
    hunt_prompt::connect(&ui, &state);
    order_tab::connect(&ui, &state);
    settings_tab::connect(&ui, &state);
    tools_tab::connect(&ui, &state);
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_tools_changed(move |appid| {
            let (Some(ui), st) = (weak.upgrade(), state.borrow()) else { return };
            if st.game().is_some_and(|g| g.steam.appid == appid as u32) {
                refresh_mods(&ui, &st);
            }
        });
    }
    fomod_prompt::connect(&ui, &state);
    plugins_tab::connect(&ui, &state);
    profile_menu::connect(&ui, &state);
    saves_menu::connect(&ui, &state);
    update_check::connect(&ui);
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_collection_ready(move || {
            if let Some(ui) = weak.upgrade() {
                import_list::list_ready(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_import_list(move || {
            if let Some(ui) = weak.upgrade() {
                import_list::ask(&ui, &mut state.borrow_mut());
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_prefer_mod(move |name, over| {
            let Some(ui) = weak.upgrade() else { return };
            let st = state.borrow();
            let Some(g) = st.game() else { return };
            match mods::prefer(g, &name, &over) {
                Ok(_) => set_msg(&ui, tr!("{name} now wins over {over}.", "{name} agora vence {over}."), false),
                Err(e) => set_msg(&ui, format!("{e:#}"), true),
            }
            refresh_mods(&ui, &st);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_apply_fix(move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let (Some(g), Some(i)) = (st.game().cloned(), st.current) else { return };
            let what = crate::bethesda::not_started(&g).unwrap_or(g.loader.label());
            match crate::proton::fix(&g).and_then(|()| crate::bethesda::prepare(&g)) {
                Ok(()) => set_msg(&ui, tr!("Done: {} will load the next time you open {}.", "Pronto: o {} vai carregar na próxima vez que você abrir {}.", what, g.steam.name), false),
                Err(e) if g.steam.other.is_some() || ui.get_game_fix().is_empty() => set_msg(&ui, tr!("Not fixed: {e:#}.", "Não corrigido: {e:#}."), true),
                Err(e) => set_msg(&ui, tr!("Not fixed: {e:#}. Or copy the option and paste it in Steam → Properties → Launch options.", "Não corrigido: {e:#}. Ou copie a opção e cole em Steam → Propriedades → Opções de inicialização."), true),
            }
            select(&ui, &mut st, i);
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_install_vcrun(move || {
            let Some(ui) = weak.upgrade() else { return };
            let Some(g) = state.borrow().game().cloned() else { return };
            set_progress(&ui, tr!("Installing the Visual C++ runtime, this takes a few minutes…", "Instalando o Visual C++, leva alguns minutos…"));
            ui.set_vcrun_missing(false);
            let weak = weak.clone();
            std::thread::spawn(move || {
                let r = crate::proton::install_vcrun(&g.steam);
                let _ = weak.upgrade_in_event_loop(move |ui| match r {
                    Ok(()) => set_msg(&ui, tr!("Visual C++ installed in {}.", "Visual C++ instalado em {}.", g.steam.name), false),
                    Err(e) => {
                        set_msg(&ui, tr!("Visual C++ not installed: {e:#}", "Visual C++ não instalado: {e:#}"), true);
                        ui.set_vcrun_missing(true);
                    }
                });
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_copy_fix(move || {
            let Some(ui) = weak.upgrade() else { return };
            if copy_text(&ui.get_game_fix()) {
                set_msg(&ui, tr!("Copied. Paste it in the game's launch options and restart the game.", "Copiado. Cole nas opções de inicialização do jogo e reabra o jogo."), false);
            } else {
                set_msg(&ui, tr!("Couldn't copy (wl-copy or xclip is missing). Use: {}", "Não deu para copiar (falta o wl-copy ou xclip). Use: {}", ui.get_game_fix()), true);
            }
        });
    }
    // Refresh the list when the mods folder changes from outside (file manager,
    // another program): checks every 2 s.
    let watch_timer = slint::Timer::default();
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        let last = RefCell::new(None);
        watch_timer.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(2), move || {
            let st = state.borrow();
            let Some(g) = st.game() else { return };
            let stamp = |p: PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            let now = (
                g.steam.appid,
                stamp(g.mods_dir()),
                stamp(g.disabled_dir()),
                stamp(crate::records::data_dir().join(format!("{}.json", g.steam.appid))),
            );
            let changed = last.borrow().as_ref().is_some_and(|l| *l != now);
            *last.borrow_mut() = Some(now);
            if changed
                && let Some(ui) = weak.upgrade() {
                refresh_mods(&ui, &st);
                check_deps(&ui, &st);
                problems_prompt::check(&weak, g.clone(), None);
            }
        });
    }

    // Links handed over by another instance (a click on the website with the window open).
    {
        let weak = ui.as_weak();
        ipc::listen(move |msg| {
            if msg.starts_with("nxm://") || msg.starts_with("ror2mm://") || msg.starts_with(crate::web::FILE) {
                let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_nxm_received(msg.into()));
            }
        });
    }

    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_lang_changed(move |i| {
            let mut cfg = config::load();
            cfg.lang = usize::try_from(i - 1).ok().and_then(|i| crate::i18n::LANGS.get(i)).map_or("", |l| l.0).into();
            config::save(&cfg);
            crate::i18n::apply(&cfg.lang);
            // Texts built in Rust (status line, counts, game list) follow on the next
            // refresh; do it now.
            let Some(ui) = weak.upgrade() else { return };
            show_languages(&ui, &cfg.lang);
            let mut st = state.borrow_mut();
            ui.set_games(ModelRc::new(VecModel::from(game_items(&st.games))));
            if let Some(i) = st.current {
                select(&ui, &mut st, i);
            }
            refresh_nexus_status(&ui);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_size_changed(move |i| {
            let mut cfg = config::load();
            cfg.size = SIZES[i.clamp(0, 5) as usize];
            config::save(&cfg);
            if let Some(ui) = weak.upgrade() {
                keys::apply_size(&ui);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_theme_changed(move |i| {
            let mut cfg = config::load();
            cfg.theme = if i == 1 { "wallust".into() } else { "default".into() };
            config::save(&cfg);
            if let Some(ui) = weak.upgrade() {
                apply_theme(&ui);
            }
        });
    }
    // The palette changes when the wallpaper changes: checks every 3 s.
    let theme_timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        let last = RefCell::new(theme::find_palette().and_then(|p| theme::mtime(&p)));
        theme_timer.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(3), move || {
            let now = theme::find_palette().and_then(|p| theme::mtime(&p));
            if *last.borrow() != now {
                *last.borrow_mut() = now;
                if let Some(ui) = weak.upgrade() {
                    apply_theme(&ui);
                }
            }
        });
    }

    // Open on the last game used.
    let start = {
        let st = state.borrow();
        let last = config::load().last_game;
        st.games.iter().position(|g| Some(g.steam.appid) == last).or((!st.games.is_empty()).then_some(0))
    };
    if let Some(i) = start {
        ui.set_current(i as i32);
        select(&ui, &mut state.borrow_mut(), i);
    }
    if let Some(url) = initial_nxm {
        ui.invoke_nxm_received(url.into());
    }
    for p in crate::defs::problems() {
        set_msg(&ui, p.clone(), true);
    }
    snapshot_mode(&ui, &state);
    welcome(&ui);
    {
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade() {
                keys::when_shown(&ui);
                keys::watch_controllers(&ui);
            }
        });
    }
    let r = ui.run();
    ipc::cleanup();
    r?;
    update_check::restart_if_asked();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uri_escapes_commas_and_spaces() {
        let u = file_uri(std::path::Path::new("/games/Mods/A, B #2/ção"));
        assert_eq!(u, "file:///games/Mods/A%2C%20B%20%232/%C3%A7%C3%A3o");
        assert!(!u.contains(','));
    }
}
