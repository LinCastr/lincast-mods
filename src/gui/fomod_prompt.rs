//! The installer dialog: one step at a time, with the options the mod's author wrote.

use super::replace_prompt::{self, Job};
use super::{AppWindow, FomodRow, State};
use crate::fomod::{Choices, Choose, Kind, Type};
use crate::install;
use slint::{ComponentHandle, Image, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;

struct Waiting {
    game: crate::games::Game,
    job: Job,
    choose: Choose,
}

struct Open {
    w: Waiting,
    choices: Choices,
    step: usize,
    seen: BTreeSet<usize>,
    /// Option whose picture and description are shown.
    shown: Option<(usize, usize)>,
}

/// Installers waiting for their turn: they come from install threads.
static QUEUE: Mutex<VecDeque<Waiting>> = Mutex::new(VecDeque::new());

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// From an install thread: the installer opens when the ones before it are done.
pub fn ask(weak: &slint::Weak<AppWindow>, game: &crate::games::Game, job: Job, choose: Choose) {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push_back(Waiting { game: game.clone(), job, choose });
    let _ = weak.upgrade_in_event_loop(|ui| {
        ui.set_progress(Default::default());
        open_next(&ui);
    });
}

fn open_next(ui: &AppWindow) {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        if o.is_some() {
            return;
        }
        let Some(w) = QUEUE.lock().unwrap_or_else(|e| e.into_inner()).pop_front() else { return };
        let mut open = Open { w, choices: Choices::new(), step: 0, seen: BTreeSet::new(), shown: None };
        let first = (0..open.w.choose.module.steps.len()).find(|s| open.visible(*s)).unwrap_or(0);
        open.enter(first);
        open.show(ui);
        *o = Some(open);
    });
}

impl Open {
    fn visible(&self, s: usize) -> bool {
        self.w.choose.module.is_visible(&self.choices, s, &|f| install::has_file(&self.w.game, f))
    }

    fn after(&self) -> Option<usize> {
        (self.step + 1..self.w.choose.module.steps.len()).find(|s| self.visible(*s))
    }

    fn before(&self) -> Option<usize> {
        (0..self.step).rev().find(|s| self.visible(*s))
    }

    fn enter(&mut self, s: usize) {
        self.step = s;
        if self.seen.insert(s) {
            let game = self.w.game.clone();
            self.w.choose.module.suggest(&mut self.choices, s, &|f| install::has_file(&game, f));
        }
        self.shown = self.choices.iter().find(|(cs, ..)| *cs == s).map(|(_, g, o)| (*g, *o));
    }

    fn show(&self, ui: &AppWindow) {
        let m = &self.w.choose.module;
        let step = &m.steps[self.step];
        let has = |f: &str| install::has_file(&self.w.game, f);
        let mut rows = Vec::new();
        for (g, group) in step.groups.iter().enumerate() {
            let hint = match group.kind {
                Kind::ExactlyOne => tr!("choose one", "escolha um"),
                Kind::AtMostOne => tr!("one or none", "um ou nenhum"),
                Kind::AtLeastOne => tr!("at least one", "pelo menos um"),
                Kind::All | Kind::Any => String::new(),
            };
            rows.push(FomodRow { header: true, text: group.name.clone().into(), hint: hint.into(), ..Default::default() });
            for (o, opt) in group.options.iter().enumerate() {
                let ty = m.type_of(&self.choices, (self.step, g, o), &has);
                let hint = match ty {
                    Type::Required => tr!("required", "obrigatório"),
                    Type::Recommended => tr!("recommended", "recomendado"),
                    Type::NotUsable => tr!("not available", "indisponível"),
                    Type::Optional | Type::CouldBeUsable => String::new(),
                };
                rows.push(FomodRow {
                    header: false,
                    text: opt.name.clone().into(),
                    hint: hint.into(),
                    selected: self.choices.contains(&(self.step, g, o)),
                    one: matches!(group.kind, Kind::ExactlyOne | Kind::AtMostOne),
                    enabled: ty != Type::NotUsable && ty != Type::Required && group.kind != Kind::All,
                    group: g as i32,
                    option: o as i32,
                });
            }
        }
        ui.set_fomod_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_fomod_title(if m.name.is_empty() { self.w.job.label() } else { m.name.clone() }.into());
        ui.set_fomod_step(step.name.clone().into());
        ui.set_fomod_first(self.before().is_none());
        ui.set_fomod_last(self.after().is_none());
        self.show_option(ui);
        ui.set_fomod_open(true);
    }

    fn show_option(&self, ui: &AppWindow) {
        let opt = self.shown.and_then(|(g, o)| self.w.choose.module.steps[self.step].groups.get(g)?.options.get(o));
        ui.set_fomod_text(opt.map(|o| o.description.clone()).unwrap_or_default().into());
        let picture = opt.and_then(|o| o.image.as_ref()).and_then(|p| {
            let base = &self.w.choose.base;
            let rel: PathBuf = p.replace('\\', "/").split('/').filter(|c| !c.is_empty() && *c != ".." && *c != ".").collect();
            Image::load_from_path(&base.join(crate::deploy::Names::new(base).fit(&rel))).ok()
        });
        ui.set_fomod_image(picture.unwrap_or_default());
    }
}

/// A row was clicked: shows it and changes the choice.
pub fn click(ui: &AppWindow, g: i32, o: i32) {
    with_open(|open| {
        let (g, o) = (g as usize, o as usize);
        open.shown = Some((g, o));
        let game = open.w.game.clone();
        open.w.choose.module.click(&mut open.choices, (open.step, g, o), &|f| install::has_file(&game, f));
        open.show(ui);
    });
}

pub fn back(ui: &AppWindow) {
    with_open(|open| {
        if let Some(s) = open.before() {
            open.enter(s);
            open.show(ui);
        }
    });
}

/// "Next", or "Install" in the last step.
pub fn next(ui: &AppWindow, state: &State) {
    let more = with_open(|open| {
        let s = open.after()?;
        open.enter(s);
        open.show(ui);
        Some(())
    });
    if more.flatten().is_some() {
        return;
    }
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else { return };
    ui.set_fomod_open(false);
    let appid = open.w.game.steam.appid;
    replace_prompt::run(ui, state, appid, vec![open.w.job.with_choices(open.choices)], false);
    open_next(ui);
}

pub fn cancel(ui: &AppWindow) {
    OPEN.with(|o| o.borrow_mut().take());
    ui.set_fomod_open(false);
    open_next(ui);
}

fn with_open<T>(f: impl FnOnce(&mut Open) -> T) -> Option<T> {
    OPEN.with(|o| o.borrow_mut().as_mut().map(f))
}

pub fn connect(ui: &AppWindow, state: &std::rc::Rc<RefCell<State>>) {
    let weak = ui.as_weak();
    ui.on_fomod_click(move |g, o| {
        if let Some(ui) = weak.upgrade() {
            click(&ui, g, o);
        }
    });
    let weak = ui.as_weak();
    ui.on_fomod_back(move || {
        if let Some(ui) = weak.upgrade() {
            back(&ui);
        }
    });
    let (weak, state) = (ui.as_weak(), state.clone());
    ui.on_fomod_next(move || {
        if let Some(ui) = weak.upgrade() {
            next(&ui, &state.borrow());
        }
    });
    let weak = ui.as_weak();
    ui.on_fomod_cancel(move || {
        if let Some(ui) = weak.upgrade() {
            cancel(&ui);
        }
    });
}
