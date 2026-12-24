//! Keyboard and controller. Every control can be reached with Tab; the arrows and the stick walk
//! the same way, and a few keys work anywhere. What each control does with a key is in
//! ui/app.slint (`Focus`).

use super::{AppWindow, Keys};
use slint::ComponentHandle;
use slint::platform::{Key, WindowEvent, WindowEventDispatchResult};
use slint::winit_030::{WinitWindowAccessor, winit};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Enter,
    Escape,
    /// The menu of what has the focus.
    Menu,
    Find,
    /// To the tab beside this one.
    Tab(i32),
}

/// Gives the key to the window. False: nothing wanted it.
fn send(ui: &AppWindow, key: impl Into<slint::SharedString>) -> bool {
    let text = key.into();
    let r = ui.window().dispatch_event_with_result(WindowEvent::KeyPressed { text: text.clone() });
    let _ = ui.window().dispatch_event_with_result(WindowEvent::KeyReleased { text });
    matches!(r, Ok(WindowEventDispatchResult::Accepted))
}

pub fn press(ui: &AppWindow, act: Act) {
    // What changed with the last key (which field has the cursor, a dialog that opened) counts for
    // this one; the window would only see it at its next event.
    slint::platform::update_timers_and_animations();
    act_on(ui, act);
    slint::platform::update_timers_and_animations();
}

fn act_on(ui: &AppWindow, act: Act) {
    let keys = ui.global::<Keys>();
    let walk = |arrow: Key, step: Key| {
        // In a field of one line, up and down leave it.
        if keys.get_typing() || !send(ui, arrow) {
            send(ui, step);
        }
    };
    match act {
        Act::Up => walk(Key::UpArrow, Key::Backtab),
        Act::Down => walk(Key::DownArrow, Key::Tab),
        Act::Left => walk(Key::LeftArrow, Key::Backtab),
        Act::Right => walk(Key::RightArrow, Key::Tab),
        Act::PageUp | Act::PageDown => {
            for _ in 0..10 {
                send(ui, if act == Act::PageUp { Key::Backtab } else { Key::Tab });
            }
        }
        Act::Enter => {
            let menu = keys.get_popup();
            if !send(ui, Key::Return) {
                ui.invoke_key_enter();
            }
            // A click closes the menu; the key has to do it.
            if menu {
                keys.set_popup(false);
                send(ui, Key::Escape);
            }
        }
        Act::Escape => {
            if keys.get_popup() {
                keys.set_popup(false);
                send(ui, Key::Escape);
            } else if !ui.invoke_key_escape() && keys.get_typing() {
                send(ui, Key::Tab);
            }
        }
        Act::Menu => {
            send(ui, Key::Menu);
        }
        Act::Find => keys.set_find(keys.get_find() + 1),
        Act::Tab(step) => ui.invoke_key_tab(step),
    }
}

/// The keys the app looks at before the window does. The others go their normal way.
pub fn of_keyboard(key: &WinitKey, mods: ModifiersState, typing: bool, menu: bool) -> Option<Act> {
    let (ctrl, shift) = (mods.control_key(), mods.shift_key());
    Some(match key.as_ref() {
        WinitKey::Named(k) => match k {
            NamedKey::PageUp if ctrl => Act::Tab(-1),
            NamedKey::PageDown if ctrl => Act::Tab(1),
            NamedKey::Tab if ctrl => Act::Tab(if shift { -1 } else { 1 }),
            NamedKey::F10 if shift => Act::Menu,
            _ if ctrl || mods.alt_key() || mods.super_key() => return None,
            NamedKey::ArrowUp => Act::Up,
            NamedKey::ArrowDown => Act::Down,
            NamedKey::ArrowLeft if !typing => Act::Left,
            NamedKey::ArrowRight if !typing => Act::Right,
            NamedKey::PageUp => Act::PageUp,
            NamedKey::PageDown => Act::PageDown,
            NamedKey::Enter => Act::Enter,
            NamedKey::Space if menu => Act::Enter,
            NamedKey::Escape => Act::Escape,
            NamedKey::ContextMenu => Act::Menu,
            _ => return None,
        },
        WinitKey::Character("f" | "F") if ctrl => Act::Find,
        _ => return None,
    })
}

// ---- Controller ---------------------------------------------------------------

const BTN_SOUTH: usize = 0x130;

/// The devices that are controllers, from the kernel's list: the ones with the button of the bottom.
fn controllers(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in list.split("\n\n") {
        let field = |f: &str| block.lines().find_map(|l| l.strip_prefix(f));
        let has = field("B: KEY=").is_some_and(|bits| {
            let word = bits.split_whitespace().rev().nth(BTN_SOUTH / 64).and_then(|w| u64::from_str_radix(w, 16).ok());
            word.is_some_and(|w| w >> (BTN_SOUTH % 64) & 1 == 1)
        });
        let event = field("H: Handlers=").and_then(|h| h.split_whitespace().find(|w| w.starts_with("event")));
        if has && let Some(e) = event {
            out.push(e.to_string());
        }
    }
    out
}

/// How a controller is now.
struct Pad {
    /// Lowest and highest value of the stick, sideways and up.
    range: [(i32, i32); 2],
    /// Direction being held, by the cross and by the stick.
    held: [Option<Act>; 2],
}

impl Pad {
    /// What an event of the kernel (type, code, value) asks for.
    fn event(&mut self, kind: u16, code: u16, value: i32) -> Option<Act> {
        match (kind, code) {
            (1, 0x220..=0x223) => {
                let to = [Act::Up, Act::Down, Act::Left, Act::Right][code as usize - 0x220];
                self.hold(0, (value != 0).then_some(to))
            }
            (1, _) if value != 1 => None,
            (1, 0x130) => Some(Act::Enter),
            (1, 0x131) => Some(Act::Escape),
            (1, 0x133 | 0x13b) => Some(Act::Menu),
            (1, 0x134) => Some(Act::Find),
            (1, 0x136) => Some(Act::Tab(-1)),
            (1, 0x137) => Some(Act::Tab(1)),
            (3, 0x10 | 0x11) => {
                let to = side(code == 0x11, value);
                self.hold(0, to)
            }
            (3, 0 | 1) => {
                let (low, high) = self.range[code as usize];
                let (middle, half) = ((low + high) / 2, ((high - low) / 2).max(1));
                let far = (value - middle) as f32 / half as f32;
                let to = side(code == 1, if far.abs() > 0.6 { far.signum() as i32 } else { 0 });
                // The other axis moves a little all the time: it doesn't let go of this one.
                let mine = |a: Act| matches!(a, Act::Up | Act::Down) == (code == 1);
                if to.is_none() && self.held[1].is_some_and(|h| !mine(h)) { None } else { self.hold(1, to) }
            }
            _ => None,
        }
    }

    fn hold(&mut self, by: usize, to: Option<Act>) -> Option<Act> {
        let new = self.held[by] != to;
        self.held[by] = to;
        to.filter(|_| new)
    }
}

fn side(vertical: bool, value: i32) -> Option<Act> {
    match (vertical, value.signum()) {
        (_, 0) => None,
        (true, -1) => Some(Act::Up),
        (true, _) => Some(Act::Down),
        (false, -1) => Some(Act::Left),
        (false, _) => Some(Act::Right),
    }
}

/// Reads the controller until it is gone.
fn read(path: &PathBuf, act: &dyn Fn(Act)) {
    let Ok(mut f) = File::open(path) else { return };
    let fd = f.as_raw_fd();
    let range = |axis: u8| {
        // struct input_absinfo: value, lowest, highest...
        let mut info = [0i32; 6];
        let request = (2u64 << 30) | (24 << 16) | (0x45 << 8) | (0x40 + axis as u64);
        // SAFETY: EVIOCGABS writes 24 bytes, the size of `info`, which outlives the call.
        let r = unsafe { libc::ioctl(fd, request as _, info.as_mut_ptr()) };
        if r >= 0 && info[2] > info[1] { (info[1], info[2]) } else { (-32768, 32767) }
    };
    let mut pad = Pad { range: [range(0), range(1)], held: [None; 2] };
    let mut wait = -1;
    loop {
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, as the count says.
        match unsafe { libc::poll(&mut p, 1, wait) } {
            0 => {
                // Still held: again.
                if let Some(a) = pad.held.iter().flatten().next() {
                    act(*a);
                }
                wait = 90;
                continue;
            }
            n if n < 0 => return,
            _ => {}
        }
        let mut b = [0; size_of::<libc::input_event>()];
        if f.read_exact(&mut b).is_err() {
            return;
        }
        let e = &b[b.len() - 8..];
        let (kind, code, value) = (u16::from_ne_bytes([e[0], e[1]]), u16::from_ne_bytes([e[2], e[3]]), i32::from_ne_bytes([e[4], e[5], e[6], e[7]]));
        let before = pad.held;
        if let Some(a) = pad.event(kind, code, value) {
            act(a);
        }
        if pad.held.iter().all(Option::is_none) {
            wait = -1;
        } else if pad.held != before || wait < 0 {
            wait = 400;
        }
    }
}

/// Looks for controllers while the app is open.
pub fn watch_controllers(ui: &AppWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let open: Arc<Mutex<HashSet<String>>> = Arc::default();
        let act = move |a: Act| {
            let _ = weak.upgrade_in_event_loop(move |ui| {
                // While a game is in front, the controller is the game's.
                if ui.window().with_winit_window(|w| w.has_focus()).unwrap_or(false) || fake().is_some() {
                    press(&ui, a);
                }
            });
        };
        if let Some(p) = fake() {
            return read(&p, &act);
        }
        loop {
            let list = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
            for name in controllers(&list) {
                if open.lock().unwrap_or_else(|e| e.into_inner()).insert(name.clone()) {
                    let (open, act) = (open.clone(), act.clone());
                    std::thread::spawn(move || {
                        read(&PathBuf::from("/dev/input").join(&name), &act);
                        open.lock().unwrap_or_else(|e| e.into_inner()).remove(&name);
                    });
                }
            }
            std::thread::sleep(Duration::from_secs(4));
        }
    });
}

/// For tests: events of a controller from this file.
fn fake() -> Option<PathBuf> {
    if cfg!(debug_assertions) { std::env::var_os("LINMODS_CONTROLLER").map(PathBuf::from) } else { None }
}

// ---- Size ---------------------------------------------------------------------

/// Is this Steam's game mode (Steam Deck, Big Picture under gamescope)?
fn game_mode() -> bool {
    ["GAMESCOPE_WAYLAND_DISPLAY", "SteamGamepadUI"].iter().any(|v| std::env::var_os(v).is_some())
}

/// How much bigger everything is, in percent. The screen of the Deck is small.
fn percent(chosen: u32) -> u32 {
    match chosen {
        0 if std::env::var_os("SteamDeck").is_some_and(|v| v == "1") => 125,
        0 => 100,
        n => n.clamp(75, 300),
    }
}

/// Applies the size chosen in Settings, on top of what the system says about the screen.
pub fn apply_size(ui: &AppWindow) {
    let w = ui.window();
    let Some(base) = w.with_winit_window(|w| w.scale_factor() as f32) else { return };
    let scale = base * percent(crate::config::load().size) as f32 / 100.0;
    if (scale - w.scale_factor()).abs() > 0.001 {
        let size = w.size().to_logical(scale);
        let _ = w.dispatch_event_with_result(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        let _ = w.dispatch_event_with_result(WindowEvent::Resized { size });
    }
}

/// Once the window is on the screen: its size and, in the game mode, all of the screen.
pub fn when_shown(ui: &AppWindow) {
    if ui.window().with_winit_window(|_| ()).is_none() {
        let weak = ui.as_weak();
        return slint::Timer::single_shot(Duration::from_millis(20), move || {
            if let Some(ui) = weak.upgrade() {
                when_shown(&ui);
            }
        });
    }
    if game_mode() {
        ui.window().set_fullscreen(true);
    }
    apply_size(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_controllers_among_the_devices() {
        let list = "I: Bus=0011\nN: Name=\"AT Keyboard\"\nH: Handlers=sysrq kbd event3 leds\nB: KEY=402000000 3803078f800d001 feffffdfffefffff fffffffffffffffe\n\n\
                    I: Bus=0003\nN: Name=\"Microsoft X-Box 360 pad\"\nH: Handlers=event20 js0\nB: EV=20000b\nB: KEY=7cdb000000000000 0 0 0 0\n\n\
                    I: Bus=0003\nN: Name=\"Mouse\"\nH: Handlers=mouse0 event5\nB: KEY=1f0000 0 0 0 0\n";
        assert_eq!(controllers(list), ["event20"]);
    }

    #[test]
    fn a_controller_walks_and_presses() {
        let mut p = Pad { range: [(-32768, 32767), (0, 255)], held: [None; 2] };
        assert_eq!((p.event(1, 0x130, 1), p.event(1, 0x130, 0), p.event(1, 0x137, 1)), (Some(Act::Enter), None, Some(Act::Tab(1))));
        // The cross, held and let go.
        assert_eq!((p.event(3, 0x11, 1), p.event(3, 0x11, 1), p.event(3, 0x11, 0)), (Some(Act::Down), None, None));
        // A stick from 0 to 255: the middle does nothing.
        assert_eq!((p.event(3, 1, 128), p.event(3, 1, 10), p.held[1]), (None, Some(Act::Up), Some(Act::Up)));
        assert_eq!((p.event(3, 0, 900), p.held[1]), (None, Some(Act::Up)));
        assert_eq!((p.event(3, 1, 130), p.held[1]), (None, None));
    }

    #[test]
    fn keys_that_fields_need_stay_with_them() {
        let k = |n| WinitKey::Named(n);
        let none = ModifiersState::empty();
        assert_eq!(of_keyboard(&k(NamedKey::ArrowLeft), none, true, false), None);
        assert_eq!(of_keyboard(&k(NamedKey::ArrowLeft), none, false, false), Some(Act::Left));
        assert_eq!(of_keyboard(&k(NamedKey::Tab), ModifiersState::CONTROL, false, false), Some(Act::Tab(1)));
        assert_eq!(of_keyboard(&k(NamedKey::Tab), none, false, false), None);
        assert_eq!(of_keyboard(&WinitKey::Character("f".into()), none, false, false), None);
    }
}
