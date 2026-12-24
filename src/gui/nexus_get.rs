//! Getting a mod from the Nexus or GameBanana by its ID, from the search, the update links and the
//! missing dependencies: finds which file it is, downloads and installs it. The Nexus only gives
//! files to the app for Premium accounts: the others get the page of that file, where the site wants its own button clicked.

use super::{AppWindow, INSTALL_LOCK, import_list, set_msg, set_progress, versions_prompt};
use crate::collections::{ANY_FILE, Item};
use crate::games::Game;
use crate::versions::{self, From, Version};
use crate::{gamebanana, log, nexus};
use slint::ComponentHandle;

/// A mod to get. `have`: the file of it that is installed.
#[derive(Debug, Clone)]
pub struct Want {
    pub domain: String,
    pub mod_id: u64,
    pub name: String,
    pub have: Option<u64>,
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
    let _ = weak.upgrade_in_event_loop(|ui| {
        set_msg(&ui, tr!("On the page, click \"Mod Manager Download\": the mod comes back here and installs.", "Na página, clique em \"Mod Manager Download\": o mod volta para cá e instala."), false);
    });
}

pub fn one(ui: &AppWindow, game: Game, want: Want) {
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

/// Several at once: updates, or what a mod needs. With Premium they are downloaded and installed;
/// otherwise their pages open, the next one when the one before arrives.
pub fn many(ui: &AppWindow, game: Game, wants: Vec<Want>) {
    set_progress(ui, tr!("Looking for the files…", "Procurando os arquivos…"));
    ui.set_busy(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let key = nexus::load_key();
        let all_direct = is_premium();
        let (mut now, mut pages, mut unclear) = (Vec::new(), Vec::new(), Vec::new());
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
        if key.is_none() && !pages.is_empty() && !super::own_window() {
            for i in &pages {
                super::open(&nexus::mod_page(&i.domain, i.mod_id));
            }
            let _ = weak.upgrade_in_event_loop(|ui| {
                ui.set_busy(false);
                set_msg(&ui, tr!("On each page, click \"Mod Manager Download\": they come back here and install.", "Em cada página, clique em \"Mod Manager Download\": eles voltam para cá e instalam."), false);
            });
        } else if !pages.is_empty() {
            import_list::open_pages(&weak, pages, std::mem::take(&mut unclear));
        }
        if !now.is_empty() || !unclear.is_empty() {
            let _lock = INSTALL_LOCK.lock();
            import_list::get_items(weak, game, now, unclear);
        }
    });
}
