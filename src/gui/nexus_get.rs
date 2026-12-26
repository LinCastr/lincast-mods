//! Getting a mod from the Nexus or GameBanana by its ID, from the search, the update links and the
//! missing dependencies: finds which file it is, downloads and installs it. The Nexus only gives
//! files to the app for Premium accounts: the others get the page of that file, where the site wants its own button clicked.

use super::{AppWindow, INSTALL_LOCK, import_list, set_msg, set_progress, versions_prompt};
use crate::collections::{ANY_FILE, Item};
use crate::games::Game;
use crate::versions::{self, From, Version};
use crate::{gamebanana, log, nexus};
use anyhow::Context;
use slint::ComponentHandle;

/// A mod to get. `have`: the file of it that is installed.
#[derive(Debug, Clone)]
pub struct Want {
    pub domain: String,
    pub mod_id: u64,
    pub name: String,
    pub have: Option<u64>,
    /// Get what it needs too.
    pub with_needs: bool,
}

/// Asks the site what the account can do: what the window offers depends on it.
pub fn learn(ui: &AppWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let account = nexus::load_key().and_then(|k| nexus::validate(&k).ok());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_nexus_ok(account.is_some());
            ui.set_nexus_premium(account.is_some_and(|(_, premium)| premium));
            ui.invoke_nexus_account_changed();
        });
    });
}

fn is_premium() -> bool {
    nexus::load_key().is_some_and(|k| nexus::validate(&k).is_ok_and(|(_, premium)| premium))
}

/// Does this site give its files to the app, without a click on the page?
pub fn direct(domain: &str) -> bool {
    gamebanana::is(domain) || is_premium()
}

/// The files to choose from. Nothing: only the page can tell.
fn find(want: &Want, key: Option<&str>) -> anyhow::Result<Vec<Version>> {
    match key {
        _ if gamebanana::is(&want.domain) => gamebanana::to_get(want.mod_id, want.have),
        Some(key) => Ok(versions::to_get(&nexus::files(&want.domain, want.mod_id, key)?, &want.domain, want.mod_id, want.have)),
        None => Ok(Vec::new()),
    }
}

fn open_page(weak: &slint::Weak<AppWindow>, page: &str) {
    super::open_download(page);
    let text = match super::own_window() {
        // There, both buttons of the site work.
        true => tr!("On the page, click a download button: the mod comes back here and installs.", "Na página, clique em um botão de download: o mod volta para cá e instala."),
        false => tr!("On the page, click \"Mod Manager Download\": the mod comes back here and installs.", "Na página, clique em \"Mod Manager Download\": o mod volta para cá e instala."),
    };
    let _ = weak.upgrade_in_event_loop(move |ui| {
        set_msg(&ui, text, false);
    });
}

/// A file that came through "Manual Download" in the app's own window (`web::FILE`): finds out which one it is, and
/// goes on as with a link of the site. When the site doesn't know it, it installs as a file dropped on the window.
pub fn by_hand(ui: &AppWindow, state: &mut super::State, msg: &str) {
    let Some((path, page)) = msg.split_once('\t') else { return };
    let path = std::path::PathBuf::from(path);
    // Only what the window saves.
    if !path.is_file() || !path.starts_with(crate::downloads::dir()) || path.components().any(|c| c == std::path::Component::ParentDir) {
        return log::line("a file that isn't among the downloads was refused");
    }
    let about = nexus::page_of(page);
    if let Some((domain, ..)) = &about {
        let Some(i) = crate::games::Game::of_nexus(&state.games, domain, state.current) else {
            return set_msg(ui, tr!("The file is for \"{domain}\", which is not among the games here. It is in {}", "O arquivo é de \"{domain}\", que não está entre os jogos daqui. Ele está em {}", path.display()), true);
        };
        if state.current != Some(i) {
            ui.set_current(i as i32);
            super::select(ui, state, i);
        }
    }
    let Some(game) = state.game().cloned() else { return };
    set_progress(ui, tr!("Installing…", "Instalando…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let found = about.context("no page").and_then(|(domain, mod_id, on_page)| {
            let key = nexus::load_key().context("no key")?;
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let list = nexus::files(&domain, mod_id, &key)?;
            let file_id = nexus::which_file(&list, &name, path.metadata()?.len(), on_page).context("not a file of the page")?;
            let link = nexus::NxmLink { domain, mod_id, file_id, key: None, expires: None };
            nexus::file_info(&link, &key).map(|info| (link, info))
        });
        match found {
            Ok((link, info)) => match crate::downloads::adopt(game.steam.appid, &game.steam.name, &info, &path) {
                Ok(()) => {
                    let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_nxm_received(link.redacted().into()));
                }
                Err(e) => {
                    let msg = format!("{}: {e:#}", info.mod_name);
                    log::line(&msg);
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        set_progress(&ui, "");
                        set_msg(&ui, msg, true);
                    });
                }
            },
            Err(e) => {
                log::line(&format!("file downloaded by hand: {e:#}"));
                let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_file_received(path.to_string_lossy().as_ref().into()));
            }
        }
    });
}

/// The Nexus gives nothing to an app without the user's key, not even after the click on the page: asks for
/// it first. False: there is none yet.
pub fn ready(ui: &AppWindow) -> bool {
    if nexus::load_key().is_some() {
        return true;
    }
    ui.invoke_show_setup(1);
    false
}

pub fn one(ui: &AppWindow, game: Game, want: Want) {
    if !gamebanana::is(&want.domain) && !ready(ui) {
        return;
    }
    if want.with_needs {
        if !ui.get_nexus_premium() {
            return many(ui, game, vec![want]);
        }
        // The others install by themselves; this one may have several files to choose from.
        let weak = ui.as_weak();
        set_progress(ui, tr!("Looking for the files…", "Procurando os arquivos…"));
        std::thread::spawn(move || {
            let mut all = with_needs(&game, vec![want.clone()]);
            let failed = all.as_ref().err().map(|e| tr!("what the mods need: {e:#}", "o que os mods precisam: {e:#}"));
            let others = all.as_mut().map(|a| a.drain(..a.len() - 1).collect::<Vec<_>>()).unwrap_or_default();
            // First these, or the mod would arrive and ask for what is on its way.
            if !others.is_empty() {
                get(&weak, &game, others);
            }
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if let Some(e) = failed {
                    log::line(&e);
                    set_msg(&ui, e, true);
                }
                one(&ui, game, Want { with_needs: false, ..want });
            });
        });
        return;
    }
    set_progress(ui, tr!("Looking for the files of {}…", "Procurando os arquivos de {}…", want.name));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let page = nexus::mod_page(&want.domain, want.mod_id);
        // The Nexus' list of files needs a key. Without it, the page of the mod is as far as it goes.
        let found = match find(&want, nexus::load_key().as_deref()) {
            Ok(v) => v,
            Err(e) if gamebanana::is(&want.domain) => {
                let msg = format!("{}: {e:#}", want.name);
                log::line(&msg);
                let _ = weak.upgrade_in_event_loop(move |ui| set_msg(&ui, msg, true));
                return;
            }
            Err(e) => {
                log::line(&format!("files of {page}: {e:#}"));
                Vec::new()
            }
        };
        match found.as_slice() {
            [] => open_page(&weak, &page),
            [Version { from: From::Nexus { source, .. }, .. }] => versions_prompt::get(weak, game, source.clone()),
            list => {
                let list = serde_json::to_string(list).unwrap_or_default();
                let (appid, title) = (game.steam.appid as i32, tr!("Which file of {}?", "Qual arquivo de {}?", want.name));
                let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_versions_found(appid, title.into(), list.into()));
            }
        }
    });
}

/// Puts before the mods what they need, when that was asked for.
fn with_needs(game: &Game, mut wants: Vec<Want>) -> anyhow::Result<Vec<Want>> {
    let ids: Vec<u64> = wants.iter().filter(|w| w.with_needs).map(|w| w.mod_id).collect();
    if ids.is_empty() {
        return Ok(wants);
    }
    let needed = crate::deps::all_needed(game, &ids)?;
    // One that was chosen and is needed by another goes with its own.
    wants.sort_by_key(|w| !needed.iter().any(|(id, _)| *id == w.mod_id));
    let domain = game.nexus_domain();
    let new = needed.into_iter().filter(|(id, _)| !wants.iter().any(|w| w.mod_id == *id && !gamebanana::is(&w.domain)));
    let mut all: Vec<Want> = new.map(|(mod_id, name)| Want { domain: domain.clone(), mod_id, name, have: None, with_needs: false }).collect();
    all.append(&mut wants);
    Ok(all)
}

/// Several at once: updates, or what a mod needs. With Premium they are downloaded and installed;
/// otherwise their pages open, the next one when the one before arrives.
pub fn many(ui: &AppWindow, game: Game, wants: Vec<Want>) {
    if wants.iter().any(|w| !gamebanana::is(&w.domain)) && !ready(ui) {
        return;
    }
    set_progress(ui, tr!("Looking for the files…", "Procurando os arquivos…"));
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || get(&weak, &game, wants));
}

fn get(weak: &slint::Weak<AppWindow>, game: &Game, wants: Vec<Want>) {
    let key = nexus::load_key();
    let all_direct = is_premium();
    let (mut now, mut pages, mut unclear) = (Vec::new(), Vec::new(), Vec::new());
    let wants = with_needs(game, wants.clone()).unwrap_or_else(|e| {
        unclear.push(tr!("what the mods need: {e:#}", "o que os mods precisam: {e:#}"));
        wants
    });
    for w in wants {
        let direct = all_direct || gamebanana::is(&w.domain);
        let file_id = match find(&w, key.as_deref()) {
            Ok(list) => match list.as_slice() {
                [Version { from: From::Nexus { source, .. }, .. }] => source.file_id,
                _ if !direct => ANY_FILE,
                _ => {
                    unclear.push(tr!("{}: its page has several files; get it by itself to choose", "{}: a página dele tem vários arquivos; baixe ele sozinho para escolher", w.name));
                    continue;
                }
            },
            Err(e) => {
                unclear.push(format!("{}: {e:#}", w.name));
                continue;
            }
        };
        let to = if direct { &mut now } else { &mut pages };
        to.push(Item { domain: w.domain, mod_id: w.mod_id, file_id, name: w.name, optional: false });
    }
    if !pages.is_empty() {
        import_list::open_pages(weak, game.steam.appid, pages, std::mem::take(&mut unclear));
    }
    if !now.is_empty() || !unclear.is_empty() {
        let _lock = INSTALL_LOCK.lock();
        import_list::get_items(weak.clone(), game.clone(), now, unclear);
    }
}
