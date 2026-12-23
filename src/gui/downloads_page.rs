//! The Downloads page: what is coming from the Nexus, and the files kept to install again.

use super::{AppWindow, DownloadItem, State, download_and_install, human_size, open, replace_prompt, set_msg};
use crate::downloads::{self, Item, State as Step};
use crate::{collections, nexus};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

fn row(i: &Item) -> DownloadItem {
    let part = if i.size > 0 { i.done as f32 / i.size as f32 } else { 0.0 };
    let so_far = match i.size {
        0 => human_size(i.done),
        s => tr!("{} of {}", "{} de {}", human_size(i.done), human_size(s)),
    };
    let note = match i.state {
        Step::Waiting => tr!("Waiting", "Na fila"),
        Step::Running => so_far,
        Step::Paused => tr!("Paused · {so_far}", "Pausado · {so_far}"),
        Step::Failed => i.error.clone(),
        Step::Done if i.installed => tr!("{} · installed", "{} · instalado", human_size(i.size)),
        Step::Done => tr!("{} · not installed", "{} · não instalado", human_size(i.size)),
    };
    let name = if i.name.is_empty() { format!("{} {}", i.source.domain, i.source.mod_id) } else { i.name.clone() };
    DownloadItem {
        id: i.id as i32,
        name: match &i.source.version {
            Some(v) => format!("{name} {v}"),
            None => name,
        }
        .into(),
        game: i.game.clone().into(),
        note: note.into(),
        part,
        state: match i.state {
            Step::Waiting | Step::Running => 0,
            Step::Paused => 1,
            Step::Failed => 2,
            Step::Done => 3,
        },
    }
}

pub fn refresh(ui: &AppWindow) {
    ui.set_downloading(downloads::active() as i32);
    if ui.get_page() != 3 {
        return;
    }
    let list = downloads::list();
    let bytes: u64 = list.iter().filter(|i| i.state == Step::Done).map(|i| i.size).sum();
    ui.set_downloads_size(if bytes > 0 { human_size(bytes) } else { String::new() }.into());
    ui.set_downloads(ModelRc::new(VecModel::from(list.iter().map(row).collect::<Vec<_>>())));
    let home = crate::steam::home().to_string_lossy().to_string();
    ui.set_downloads_dir(downloads::dir().to_string_lossy().replace(&home, "~").into());
    ui.set_keep_downloads(!crate::config::load().discard_downloads);
}

/// From a download thread. `shown`: the download whose progress also goes in the corner.
pub fn changed(weak: &slint::Weak<AppWindow>, shown: Option<u64>) {
    let _ = weak.upgrade_in_event_loop(move |ui| {
        if let Some(i) = shown.and_then(downloads::get).filter(|i| i.state == Step::Running) {
            super::set_progress(&ui, tr!("Downloading {}… {}", "Baixando {}… {}", if i.name.is_empty() { "Nexus" } else { &i.name }, match i.size {
                0 => human_size(i.done),
                s => format!("{}%", i.done * 100 / s),
            }));
        }
        refresh(&ui);
    });
}

fn start(ui: &AppWindow, state: &State, id: u64) {
    let Some(item) = downloads::get(id) else { return };
    let Some(game) = state.games.iter().find(|g| g.steam.appid == item.appid).cloned() else {
        return set_msg(ui, tr!("{} is not among the detected games.", "{} não está entre os jogos detectados.", item.game), true);
    };
    if item.state == Step::Done {
        let job = replace_prompt::Job::Archive { path: item.path, name: Some(item.name), nexus: Some(item.source), choices: None, fresh: false };
        return replace_prompt::run(ui, state, item.appid, vec![job], false);
    }
    let weak = ui.as_weak();
    if downloads::has_link(id) {
        downloads::resume(id);
        return download_and_install(weak, game, id, false);
    }
    // The link's one-time key is gone: only a premium account goes on without another click.
    std::thread::spawn(move || {
        let premium = nexus::load_key().is_some_and(|k| nexus::validate(&k).is_ok_and(|(_, p)| p));
        if premium {
            downloads::resume(id);
            return download_and_install(weak, game, id, false);
        }
        let s = item.source;
        open(&collections::page(&collections::Item { domain: s.domain, mod_id: s.mod_id, file_id: s.file_id, name: String::new(), optional: false }));
        let _ = weak.upgrade_in_event_loop(|ui| {
            set_msg(&ui, tr!("The site's link expired. Click the download button on the page that opened, and it continues here.", "O link do site venceu. Clique no botão de download da página que abriu, e ele continua aqui."), false);
        });
    });
}

pub fn connect(ui: &AppWindow, state: &Rc<RefCell<State>>) {
    ui.set_downloading(downloads::active() as i32);
    let on = |f: fn(&AppWindow, &State, u64)| {
        let (weak, state) = (ui.as_weak(), state.clone());
        move |id: i32| {
            if let Some(ui) = weak.upgrade() {
                f(&ui, &state.borrow(), id as u64);
                refresh(&ui);
            }
        }
    };
    ui.on_start_download(on(start));
    ui.on_pause_download(on(|_, _, id| downloads::pause(id)));
    ui.on_remove_download(on(|_, _, id| downloads::remove(id)));
    let weak = ui.as_weak();
    ui.on_show_downloads(move || {
        if let Some(ui) = weak.upgrade() {
            refresh(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_clean_downloads(move || {
        if let Some(ui) = weak.upgrade() {
            let freed = downloads::clean();
            set_msg(&ui, tr!("{} freed.", "{} liberados.", human_size(freed)), false);
            refresh(&ui);
        }
    });
    ui.on_keep_downloads_changed(|keep| {
        let mut c = crate::config::load();
        c.discard_downloads = !keep;
        crate::config::save(&c);
    });
    ui.on_open_downloads(|| {
        let d = downloads::dir();
        let _ = std::fs::create_dir_all(&d);
        open(&d.to_string_lossy());
    });
    let weak = ui.as_weak();
    ui.on_choose_downloads(move || {
        let weak = weak.clone();
        std::thread::spawn(move || {
            let title = tr!("Choose the folder for downloads", "Escolha a pasta dos downloads");
            let Some(d) = rfd::FileDialog::new().set_title(title).pick_folder() else { return };
            let r = downloads::set_dir(&d);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if let Err(e) = r {
                    set_msg(&ui, format!("{e:#}"), true);
                }
                refresh(&ui);
            });
        });
    });
}
