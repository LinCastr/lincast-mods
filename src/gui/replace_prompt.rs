//! Asking before an install replaces files of other mods, and "Restore to vanilla".

use super::{AppWindow, INSTALL_LOCK, State, browse_tab, game_items, install_package, select, set_msg, set_progress, unity_items};
use crate::games::{self, Game};
use crate::fomod::{Choices, Choose};
use crate::install::{self, Conflict, How};
use crate::records::NexusSource;
use crate::reloaded::Needs;
use crate::{log, mods};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::path::{Path, PathBuf};

/// An install waiting for the user's answer.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Job {
    Archive {
        path: PathBuf,
        name: Option<String>,
        nexus: Option<NexusSource>,
        choices: Option<Choices>,
        /// See `How::fresh`.
        #[serde(default)]
        fresh: bool,
        /// See `How::get`.
        #[serde(default)]
        get: bool,
    },
    /// Thunderstore package, as "Owner-Name-1.2.3".
    Package(String),
}

impl Job {
    pub fn archive(path: &Path) -> Job {
        Job::Archive { path: path.to_path_buf(), name: None, nexus: None, choices: None, fresh: false, get: false }
    }

    pub fn label(&self) -> String {
        match self {
            Job::Archive { name: Some(n), .. } => n.clone(),
            Job::Archive { path, .. } => install::clean_stem(path),
            Job::Package(p) => p.clone(),
        }
    }

    pub fn with_choices(mut self, c: Choices) -> Job {
        if let Job::Archive { choices, .. } = &mut self {
            *choices = Some(c);
        }
        self
    }
}

/// Asks to download what mods need before they can load.
pub fn on_needs(ui: &AppWindow, state: &mut State, appid: i32, name: &str, list: &str, jobs: &str) {
    ui.set_progress(Default::default());
    let mut jobs: Vec<Job> = serde_json::from_str(jobs).unwrap_or_default();
    for j in &mut jobs {
        if let Job::Archive { get, .. } = j {
            *get = true;
        }
    }
    if ui.get_confirm_open() {
        return set_msg(ui, tr!("Not installed: {name} needs other downloads. Install it again to choose.\n{list}", "Não instalado: {name} precisa de outros downloads. Instale de novo para escolher.\n{list}"), true);
    }
    let text = tr!(
        "It is a mod for Reloaded-II, which loads it when the game opens. Missing here:\n\n{list}\n\nThey come from the pages of their authors (GitHub and GameBanana). What these need is downloaded too.",
        "É um mod para o Reloaded-II, que carrega ele quando o jogo abre. Falta aqui:\n\n{list}\n\nVêm das páginas dos autores (GitHub e GameBanana). O que estes precisarem também é baixado."
    );
    browse_tab::confirm(ui, state, &tr!("Download what {name} needs?", "Baixar o que {name} precisa?"), &text, &tr!("Download", "Baixar"), browse_tab::Pending::GetNeeds(appid as u32, jobs));
}

/// An install that stopped to ask something. `Err`: it failed for real.
pub enum Stop {
    Conflict(Conflict),
    Choose(Box<Choose>),
    Needs(Needs),
}

pub fn stop(e: anyhow::Error) -> anyhow::Result<Stop> {
    match e.downcast::<Conflict>() {
        Ok(c) => Ok(Stop::Conflict(c)),
        Err(e) => match e.downcast::<Choose>() {
            Ok(c) => Ok(Stop::Choose(Box::new(c))),
            Err(e) => e.downcast::<Needs>().map(Stop::Needs),
        },
    }
}

/// From an install thread: opens the dialogs for the installs that stopped.
pub fn ask(weak: &slint::Weak<AppWindow>, game: &Game, found: Vec<(Job, Stop)>) {
    let (mut jobs, mut conflicts) = (Vec::new(), Vec::new());
    for (job, stop) in found {
        match stop {
            Stop::Choose(c) => super::fomod_prompt::ask(weak, game, job, *c),
            Stop::Needs(n) => {
                let (appid, name, list) = (game.steam.appid as i32, job.label(), short(&n.0));
                let jobs = serde_json::to_string(&[job]).unwrap_or_default();
                let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_needs_prompt(appid, name.into(), list.into(), jobs.into()));
            }
            Stop::Conflict(c) => {
                jobs.push(job);
                conflicts.push(c);
            }
        }
    }
    if jobs.is_empty() {
        return;
    }
    let files: Vec<(String, String)> = conflicts.into_iter().flat_map(|c| c.files).collect();
    let appid = game.steam.appid as i32;
    let (jobs, files) = (serde_json::to_string(&jobs).unwrap_or_default(), describe(&files));
    let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_replace_prompt(appid, files.into(), jobs.into()));
}

/// One line per file, with the mod it belongs to; a long list is cut.
fn describe(files: &[(String, String)]) -> String {
    short(&files.iter().map(|(f, owner)| format!("{f}  ({owner})")).collect::<Vec<_>>())
}

fn short(all: &[String]) -> String {
    const MAX: usize = 8;
    let mut lines: Vec<String> = all.iter().take(MAX).cloned().collect();
    if all.len() > MAX {
        lines.push(tr!("and {} more", "e mais {}", all.len() - MAX));
    }
    lines.join("\n")
}

pub fn on_prompt(ui: &AppWindow, state: &mut State, appid: i32, files: &str, jobs: &str) {
    ui.set_progress(Default::default());
    let jobs: Vec<Job> = serde_json::from_str(jobs).unwrap_or_default();
    // One question at a time: a second one must not take the place of the first.
    if ui.get_confirm_open() {
        return set_msg(ui, tr!("Not installed: it would replace files of other mods. Install it again to choose.\n{files}", "Não instalado: ele substituiria arquivos de outros mods. Instale de novo para escolher.\n{files}"), true);
    }
    let text = tr!(
        "These files belong to other mods:\n\n{files}\n\nThe current copies are kept and come back if you remove the new mod.",
        "Estes arquivos são de outros mods:\n\n{files}\n\nAs cópias atuais ficam guardadas e voltam se você remover o mod novo."
    );
    browse_tab::confirm(ui, state, &tr!("Replace files of other mods?", "Substituir arquivos de outros mods?"), &text, &tr!("Replace", "Substituir"), browse_tab::Pending::Replace(appid as u32, jobs));
}

/// Runs waiting installs again, now with the user's answers.
pub fn run(ui: &AppWindow, state: &State, appid: u32, jobs: Vec<Job>, replace: bool) {
    let Some(game) = state.games.iter().find(|g| g.steam.appid == appid).cloned() else { return };
    let mut archives = Vec::new();
    for j in jobs {
        match j {
            Job::Archive { path, name, nexus, choices, fresh, get } => archives.push((path, name, nexus, How { replace, choices, fresh, get })),
            Job::Package(p) => {
                if let Ok(r) = crate::thunderstore::PackageRef::parse(&p) {
                    install_package(ui, r, Some(game.clone()), Vec::new(), replace);
                }
            }
        }
    }
    if archives.is_empty() {
        return;
    }
    set_progress(ui, tr!("Installing…", "Instalando…"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        for (path, name, nexus, how) in archives {
            let label = name.clone().unwrap_or_else(|| install::clean_stem(&path));
            let (msg, err) = match install::install_archive(&game, &path, name.clone(), nexus.clone(), &how) {
                Ok(rec) => {
                    let mut all_there = None;
                    if let Some(n) = &nexus {
                        crate::downloads::installed(&path);
                        if crate::curated::waiting(&game, n.mod_id, n.file_id).is_none() {
                            super::ask_nexus_deps(&weak, &game, &rec.name, n);
                        }
                        all_there = crate::curated::arrived(&game, n);
                    }
                    match rec.warning {
                        None if all_there.is_some() => (all_there.unwrap_or_default(), false),
                        Some(w) => (tr!("{} installed, but {w}", "{} instalado, mas {w}", rec.name), true),
                        None => (tr!("Installed: {}", "Instalado: {}", rec.name), false),
                    }
                }
                Err(e) => match stop(e) {
                    Ok(s) => {
                        ask(&weak, &game, vec![(Job::Archive { path, name, nexus, choices: how.choices, fresh: how.fresh, get: how.get }, s)]);
                        continue;
                    }
                    Err(e) => (format!("{label}: {e:#}"), true),
                },
            };
            log::line(&msg);
            let appid = appid as i32;
            let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_nxm_finished(appid, msg.into(), err));
        }
    });
}

pub fn ask_restore(ui: &AppWindow, state: &mut State) {
    let Some(g) = state.game().cloned() else { return };
    let recs = crate::records::load(g.steam.appid);
    if recs.mods.is_empty() && recs.loader.is_none() {
        return set_msg(ui, tr!("The app hasn't installed anything in {}.", "O app não instalou nada em {}.", g.steam.name), false);
    }
    let mods = if recs.mods.len() == 1 { "1 mod".to_string() } else { format!("{} mods", recs.mods.len()) };
    let text = match &recs.loader {
        Some(_) => tr!(
            "To the trash: {mods} and {}, with their settings. Mods you installed by hand stay.",
            "Para a Lixeira: {mods} e o {}, com as configurações deles. Mods que você instalou à mão ficam.",
            g.loader.label()
        ),
        None => tr!(
            "To the trash: {mods}. Mods you installed by hand stay, and so does {}: the app has no record of installing it.",
            "Para a Lixeira: {mods}. Mods que você instalou à mão ficam, e o {} também: o app não tem registro de ter instalado ele.",
            g.loader.label()
        ),
    };
    let made = crate::generated::list(&g).len();
    let text = if made == 0 { text } else { text + &tr!(" The {made} files that the mods created while you played go too.", " Os {made} arquivos que os mods criaram enquanto você jogava também vão.") };
    browse_tab::confirm(ui, state, &tr!("Restore {} to vanilla?", "Voltar {} ao original?", g.steam.name), &text, &tr!("Move to trash", "Mover para a Lixeira"), browse_tab::Pending::Restore(g.steam.appid));
}

pub fn restore(ui: &AppWindow, state: &State, appid: u32) {
    let Some(game) = state.games.iter().find(|g| g.steam.appid == appid).cloned() else { return };
    set_progress(ui, tr!("Restoring {}…", "Restaurando {}…", game.steam.name));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let _lock = INSTALL_LOCK.lock();
        let (msg, err) = match mods::restore(&game) {
            Ok(r) => (crate::restored_text(&r), false),
            Err(e) => (tr!("Couldn't restore everything: {e:#}", "Não deu para restaurar tudo: {e:#}"), true),
        };
        log::line(&msg);
        let _ = weak.upgrade_in_event_loop(move |ui| ui.invoke_restore_finished(msg.into(), err));
    });
}

/// Without its loader the game may leave the list: open it again, or the first one.
pub fn on_restored(ui: &AppWindow, state: &mut State, msg: &str, err: bool) {
    set_msg(ui, msg, err);
    let open = state.game().map(|g| g.steam.appid);
    state.games = games::moddable_games();
    ui.set_games(ModelRc::new(VecModel::from(game_items(&state.games))));
    ui.set_unity_games(ModelRc::new(VecModel::from(unity_items())));
    let i = state.games.iter().position(|g| Some(g.steam.appid) == open).or((!state.games.is_empty()).then_some(0));
    match i {
        Some(i) => {
            ui.set_current(i as i32);
            select(ui, state, i);
        }
        None => {
            state.current = None;
            ui.set_page(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_conflict_lists_are_cut() {
        let f = |n: usize| (0..n).map(|i| (format!("Mods/{i}.dll"), "A".to_string())).collect::<Vec<_>>();
        assert_eq!(describe(&f(2)), "Mods/0.dll  (A)\nMods/1.dll  (A)");
        assert_eq!(describe(&f(8)).lines().count(), 8);
        assert_eq!(describe(&f(10)).lines().count(), 9);
    }
}
