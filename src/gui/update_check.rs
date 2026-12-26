//! Updates of the app itself: checked in the background, installed, used from the next start.

use super::{AppWindow, set_msg};
use crate::{config, log, records, update};
use slint::ComponentHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static RESTART: AtomicBool = AtomicBool::new(false);

pub fn connect(ui: &AppWindow) {
    ui.set_app_version(update::VERSION.into());
    ui.set_can_update(update::supported());
    ui.set_auto_update(!config::load().no_updates);
    ui.on_auto_update_changed(|on| {
        let mut cfg = config::load();
        cfg.no_updates = !on;
        config::save(&cfg);
    });
    let weak = ui.as_weak();
    ui.on_check_update(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_updating(true);
            check(ui.as_weak(), true);
        }
    });
    let weak = ui.as_weak();
    ui.on_restart_app(move || {
        RESTART.store(true, Ordering::Relaxed);
        if let Some(ui) = weak.upgrade() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    });
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        loop {
            let cfg = config::load();
            if !cfg.no_updates && records::now().saturating_sub(cfg.update_checked) > update::EVERY {
                if let Err(e) = crate::defs::update() {
                    log::line(&format!("list of games: {e:#}"));
                }
                if let Err(e) = crate::me3::update() {
                    log::line(&format!("me3: {e:#}"));
                }
                if update::supported() {
                    check(weak.clone(), false);
                } else {
                    let mut cfg = config::load();
                    cfg.update_checked = records::now();
                    config::save(&cfg);
                }
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

fn check(weak: slint::Weak<AppWindow>, asked: bool) {
    std::thread::spawn(move || {
        let r = update::run();
        let mut cfg = config::load();
        cfg.update_checked = records::now();
        config::save(&cfg);
        if let Err(e) = &r {
            log::line(&format!("update: {e:#}"));
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_updating(false);
            match r {
                Ok(Some(v)) => {
                    set_msg(&ui, tr!("lin-mods {v} was installed. It opens the next time you start the app.", "O lin-mods {v} foi instalado. Ele abre na próxima vez que você iniciar o app."), false);
                    ui.set_new_version(v.into());
                }
                Ok(None) if asked => set_msg(&ui, tr!("This is the latest version.", "Esta é a versão mais recente."), false),
                Err(e) if asked => set_msg(&ui, tr!("Not updated: {e:#}", "Não atualizado: {e:#}"), true),
                _ => {}
            }
        });
    });
}

/// After the window closed: starts the new version when the user asked for it.
pub fn restart_if_asked() {
    if RESTART.load(Ordering::Relaxed) {
        log::line(&format!("restart: {:#}", update::restart()));
    }
}
