//! Getting a mod from the Nexus by its ID, from the search, the update links and the missing
//! dependencies: finds which file it is and, for Premium accounts, downloads and installs it. The
//! others get the page of that file, where the site wants its own button clicked.

use super::{AppWindow, INSTALL_LOCK, import_list, set_msg, set_progress, versions_prompt};
use crate::collections::Item;
use crate::games::Game;
use crate::versions::{self, From, Version};
use crate::{log, nexus};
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

fn open_page(weak: &slint::Weak<AppWindow>, page: &str) {
    super::open(page);
    let _ = weak.upgrade_in_event_loop(|ui| {
        set_msg(&ui, tr!("On the page, click \"Mod Manager Download\": the mod comes back here and installs.", "Na página, clique em \"Mod Manager Download\": o mod volta para cá e instala."), false);
    });
}

pub fn one(ui: &AppWindow, game: Game, want: Want) {
    set_progress(ui, tr!("Looking for the files of {}…", "Procurando os arquivos de {}…", want.name));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let domain = &want.domain;
        let page = nexus::mod_page(domain, want.mod_id);
        // The list of files needs a key. Without it, the page of the mod is as far as it goes.
        let Some(key) = nexus::load_key() else { return open_page(&weak, &page) };
        let found = match nexus::files(domain, want.mod_id, &key) {
            Ok(v) => versions::to_get(&v, domain, want.mod_id, want.have),
            Err(e) => {
                log::line(&format!("files of {domain}/{}: {e:#}", want.mod_id));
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
        let Some(key) = nexus::load_key() else {
            for w in &wants {
                super::open(&nexus::mod_page(&w.domain, w.mod_id));
            }
            let _ = weak.upgrade_in_event_loop(|ui| {
                ui.set_busy(false);
                set_msg(&ui, tr!("On each page, click \"Mod Manager Download\": they come back here and install.", "Em cada página, clique em \"Mod Manager Download\": eles voltam para cá e instalam."), false);
            });
            return;
        };
        let (mut items, mut unclear) = (Vec::new(), Vec::new());
        for w in wants {
            match nexus::files(&w.domain, w.mod_id, &key).map(|v| versions::to_get(&v, &w.domain, w.mod_id, w.have)) {
                Ok(list) => match list.as_slice() {
                    [Version { from: From::Nexus { source, .. }, .. }] => {
                        items.push(Item { domain: w.domain, mod_id: w.mod_id, file_id: source.file_id, name: w.name, optional: false });
                    }
                    _ => unclear.push(tr!("{}: its page has several files; get it by itself to choose", "{}: a página dele tem vários arquivos; baixe ele sozinho para escolher", w.name)),
                },
                Err(e) => unclear.push(format!("{}: {e:#}", w.name)),
            }
        }
        if is_premium() {
            let _lock = INSTALL_LOCK.lock();
            return import_list::get_items(weak, game, items, unclear);
        }
        import_list::open_pages(&weak, items, unclear);
    });
}
