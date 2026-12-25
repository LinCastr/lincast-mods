//! A window of the app's own for the download pages of the Nexus, for accounts without Premium. The user
//! clicks on the site's button, as in any browser, and the nxm:// link that comes out of it goes to the app.
//! It never clicks, fills in or reads anything on the page.
//!
//! It is another process (`lin-mods web <page>`): a page that breaks doesn't take the app with it. WebKitGTK
//! is loaded while running, so the app starts without it, and then pages open in the user's browser.

use anyhow::{Result, bail};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering::Relaxed};

const WEBKIT: &CStr = c"libwebkit2gtk-4.1.so.0";
const SITE: &str = "https://www.nexusmods.com/";

type P = *mut c_void;

/// A function of WebKitGTK, or of a library it brings. `None`: this system's copy doesn't have it.
fn symbol(name: &CStr) -> Option<P> {
    // The handle is kept for good: GTK can't be unloaded.
    let lib = unsafe { libc::dlopen(WEBKIT.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
    if lib.is_null() {
        return None;
    }
    let f = unsafe { libc::dlsym(lib, name.as_ptr()) };
    (!f.is_null()).then_some(f)
}

/// Calls a C function by its name, with the types given.
macro_rules! c {
    ($name:ident($($arg:expr => $t:ty),*) $(-> $ret:ty)?) => {{
        let name = CString::new(stringify!($name)).unwrap();
        let f = symbol(&name).unwrap_or_else(|| panic!("no {}", stringify!($name)));
        let f: unsafe extern "C" fn($($t),*) $(-> $ret)? = unsafe { std::mem::transmute(f) };
        unsafe { f($($arg),*) }
    }};
}

/// Where the sign-in of the site is kept.
fn data() -> PathBuf {
    crate::records::data_dir().join("web")
}

/// Is WebKitGTK here? Looks for the file only: loading it takes memory.
pub fn available() -> bool {
    let name = WEBKIT.to_str().unwrap_or_default();
    let dirs = ["/usr/lib", "/usr/lib64", "/lib64", "/usr/lib/x86_64-linux-gnu", "/run/current-system/sw/lib"];
    dirs.iter().any(|d| std::path::Path::new(d).join(name).exists())
}

/// Test builds can use a site of their own.
fn site() -> String {
    std::env::var("LINMODS_NEXUS_SITE").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| SITE.into())
}

/// Was the window used? Then there may be a sign-in to forget.
pub fn has_data() -> bool {
    data().exists()
}

/// Closes the window and forgets the sign-in.
pub fn forget() -> std::io::Result<()> {
    if let Some(mut c) = OPEN.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    match std::fs::remove_dir_all(data()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The window that is open.
static OPEN: Mutex<Option<Child>> = Mutex::new(None);

/// Loads these pages out of sight, for when their turn comes. Only in a window that is open.
pub fn ahead(pages: &[String]) {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let Some(input) = open.as_mut().and_then(|c| c.stdin.as_mut()) else { return };
    for rest in pages.iter().filter_map(|p| p.strip_prefix(SITE)) {
        let _ = writeln!(input, "+{}{rest}", site());
    }
}

/// Shows a page of the Nexus in the window. False: it can't, and the page has to open elsewhere.
pub fn show(page: &str, wayland: Option<&std::ffi::OsString>) -> bool {
    let Some(rest) = page.strip_prefix(SITE) else { return false };
    if !available() {
        return false;
    }
    let page = format!("{}{rest}", site());
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = open.as_mut()
        && c.try_wait().is_ok_and(|s| s.is_none())
        && c.stdin.as_mut().is_some_and(|i| writeln!(i, "{page}").is_ok()) {
        return true;
    }
    let Some(exe) = crate::update::program() else { return false };
    let mut cmd = Command::new(exe);
    cmd.args(["web", &page]).stdin(Stdio::piped());
    if let Some(w) = wayland {
        cmd.env("WAYLAND_DISPLAY", w);
    }
    match cmd.spawn() {
        Ok(c) => {
            if let Some(mut old) = open.replace(c) {
                let _ = old.wait();
            }
            true
        }
        Err(e) => {
            crate::log::line(&format!("the window for the site didn't open: {e}"));
            false
        }
    }
}

// From here on, the other process.

/// The view that shows, for what runs without it at hand. Only the main thread uses it.
static VIEW: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static BAR: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Holds the views, one on top.
static STACK: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static CONTEXT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
/// Pages that load before their turn, and their views (addresses: only the main thread uses them).
static NEXT: Mutex<Vec<(CString, usize)>> = Mutex::new(Vec::new());
/// The page of the API key is the one asked for.
static KEY_PAGE: AtomicBool = AtomicBool::new(false);
/// Counts the pages asked for: a window that was about to close stays when another page comes.
static PAGES: AtomicU32 = AtomicU32::new(0);

fn text(p: *const c_char) -> String {
    if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

/// What to do with an address that the page wants to go to.
#[derive(Debug, PartialEq)]
enum Go {
    Here,
    /// A download for the app.
    App,
    Nowhere,
}

fn go(uri: &str) -> Go {
    let scheme = uri.split(':').next().unwrap_or_default().to_ascii_lowercase();
    match scheme.as_str() {
        "http" | "https" | "about" | "blob" | "data" => Go::Here,
        "nxm" if crate::nexus::NxmLink::parse(uri).is_ok() => Go::App,
        _ => Go::Nowhere,
    }
}

/// WebKit asks before each page (0), and before each new window (1).
unsafe extern "C" fn on_decide(view: P, decision: P, kind: c_int, _: P) -> c_int {
    if kind > 1 {
        return 0;
    }
    let action = c!(webkit_navigation_policy_decision_get_navigation_action(decision => P) -> P);
    let request = c!(webkit_navigation_action_get_request(action => P) -> P);
    let uri = text(c!(webkit_uri_request_get_uri(request => P) -> *const c_char));
    let what = go(&uri);
    if what == Go::Here && kind == 0 {
        return 0;
    }
    c!(webkit_policy_decision_ignore(decision => P));
    // Nobody clicked on a page that doesn't show.
    if view != VIEW.load(Relaxed) {
        return 1;
    }
    if what == Go::App {
        let sent = crate::ipc::send(&uri);
        crate::log::line(&format!("download from the app's window{}", if sent { "" } else { ": the app isn't open" }));
        // The app opens the next page when there is one; otherwise this is over.
        let now = PAGES.load(Relaxed);
        c!(g_timeout_add(4000 => u32, close_if_idle => unsafe extern "C" fn(P) -> c_int, now as usize as P => P) -> u32);
    } else if kind == 1 && c!(webkit_navigation_action_is_user_gesture(action => P) -> c_int) != 0 && uri.starts_with("https://") {
        // Ads and links to other sites: in the user's browser.
        std::thread::spawn(move || Command::new("xdg-open").arg(uri).status());
    }
    1
}

unsafe extern "C" fn close_if_idle(pages: P) -> c_int {
    if PAGES.load(Relaxed) as usize == pages as usize {
        c!(gtk_widget_destroy(WINDOW.load(Relaxed) => P));
    }
    0
}

/// Goes to a page that the app asked for, and says above it what to do there.
fn visit(page: &CStr) {
    let key = page.to_bytes().ends_with(b"/settings/api-keys");
    KEY_PAGE.store(key, Relaxed);
    let hint = match key {
        true => tr!("At the bottom of the page, create your personal key and copy it to lin-mods' Settings", "No fim da página, crie sua chave pessoal e copie para as Configurações do lin-mods"),
        false => tr!("Click the download button: the mod goes to lin-mods", "Clique no botão de download: o mod vai para o lin-mods"),
    };
    if let Ok(hint) = CString::new(hint) {
        c!(gtk_header_bar_set_subtitle(BAR.load(Relaxed) => P, hint.as_ptr() => *const c_char));
    }
    c!(webkit_web_view_load_uri(VIEW.load(Relaxed) => P, page.as_ptr() => *const c_char));
}

/// What was copied goes away with the program it came from: after the page of the key, closing the window only
/// hides it, and the process ends with the app.
unsafe extern "C" fn on_close(window: P, _: P, _: P) -> c_int {
    if !KEY_PAGE.load(Relaxed) {
        return 0;
    }
    c!(gtk_widget_hide(window => P));
    c!(webkit_web_view_load_uri(VIEW.load(Relaxed) => P, c"about:blank".as_ptr() => *const c_char));
    1
}

/// A view of its own for a page, under the one that shows.
fn new_view() -> P {
    let null: P = std::ptr::null_mut();
    let view = c!(webkit_web_view_new_with_context(CONTEXT.load(Relaxed) => P) -> P);
    connect(view, c"decide-policy", on_decide as *const () as P, null);
    connect(view, c"notify::uri", on_uri as *const () as P, null);
    c!(gtk_container_add(STACK.load(Relaxed) => P, view => P));
    c!(gtk_widget_show(view => P));
    view
}

/// A page whose turn hasn't come.
unsafe extern "C" fn prepare(page: P) -> c_int {
    let page = unsafe { CString::from_raw(page as *mut c_char) };
    let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
    if !next.iter().any(|(p, _)| *p == page) {
        let view = new_view();
        c!(webkit_web_view_load_uri(view => P, page.as_ptr() => *const c_char));
        next.push((page, view as usize));
    }
    0
}

/// Another page, from the app.
unsafe extern "C" fn load(page: P) -> c_int {
    let page = unsafe { CString::from_raw(page as *mut c_char) };
    let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = next.iter().position(|(p, _)| *p == page) {
        let view = next.remove(at).1 as P;
        let old = VIEW.swap(view, Relaxed);
        c!(gtk_stack_set_visible_child(STACK.load(Relaxed) => P, view => P));
        c!(gtk_widget_destroy(old => P));
        unsafe { on_uri(view, std::ptr::null_mut(), std::ptr::null_mut()) };
        c!(gtk_widget_grab_focus(view => P));
    } else {
        // Of another list.
        for (_, view) in next.drain(..) {
            c!(gtk_widget_destroy(view as P => P));
        }
        visit(&page);
    }
    c!(gtk_window_present(WINDOW.load(Relaxed) => P));
    0
}

unsafe extern "C" fn quit(_: P) -> c_int {
    c!(gtk_main_quit());
    0
}

unsafe extern "C" fn on_destroy(_: P, _: P) {
    c!(gtk_main_quit());
}

/// The site of the page on top, so that the user sees where a password goes.
unsafe extern "C" fn on_uri(view: P, _: P, _: P) {
    if view != VIEW.load(Relaxed) {
        return;
    }
    let uri = text(c!(webkit_web_view_get_uri(view => P) -> *const c_char));
    let host = uri.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or_default();
    if let Ok(host) = CString::new(host) {
        c!(gtk_header_bar_set_title(BAR.load(Relaxed) => P, host.as_ptr() => *const c_char));
    }
}

unsafe extern "C" fn on_back(_: P, _: P) {
    c!(webkit_web_view_go_back(VIEW.load(Relaxed) => P));
}

fn connect(object: P, signal: &CStr, f: P, data: P) {
    c!(g_signal_connect_data(object => P, signal.as_ptr() => *const c_char, f => P, data => P, std::ptr::null_mut() => P, 0 => c_int) -> u64);
}

/// `lin-mods web <page>`: the window. More pages come through stdin, one per line; it closes with the app.
pub fn run(page: &str) -> Result<()> {
    if !page.starts_with(&site()) {
        bail!("{}", tr!("not a page of the Nexus", "não é uma página do Nexus"));
    }
    if symbol(c"webkit_web_view_new_with_context").is_none() {
        bail!("{}", tr!("WebKitGTK is not installed", "o WebKitGTK não está instalado"));
    }
    let null: P = std::ptr::null_mut();
    c!(g_set_prgname(c"lin-mods".as_ptr() => *const c_char));
    if c!(gtk_init_check(null => P, null => P) -> c_int) == 0 {
        bail!("{}", tr!("no display to open a window on", "não há tela para abrir uma janela"));
    }

    // Only this user reads the sign-in.
    let dir = data();
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let path = |p: PathBuf| CString::new(p.as_os_str().as_encoded_bytes());
    let (base, cache, cookies) = (path(dir.clone())?, path(dir.join("cache"))?, path(dir.join("cookies.sqlite"))?);
    let name = CString::new("webkit_website_data_manager_new")?;
    let new: unsafe extern "C" fn(*const c_char, ...) -> P = unsafe { std::mem::transmute(symbol(&name).unwrap_or(null)) };
    let manager = unsafe { new(c"base-data-directory".as_ptr(), base.as_ptr(), c"base-cache-directory".as_ptr(), cache.as_ptr(), std::ptr::null::<c_char>()) };
    let context = c!(webkit_web_context_new_with_website_data_manager(manager => P) -> P);
    let jar = c!(webkit_web_context_get_cookie_manager(context => P) -> P);
    c!(webkit_cookie_manager_set_persistent_storage(jar => P, cookies.as_ptr() => *const c_char, 1 => c_int));

    let settings = c!(gtk_settings_get_default() -> P);
    let set: unsafe extern "C" fn(P, *const c_char, ...) = unsafe { std::mem::transmute(symbol(c"g_object_set").unwrap_or(null)) };
    unsafe { set(settings, c"gtk-application-prefer-dark-theme".as_ptr(), 1 as c_int, std::ptr::null::<c_char>()) };

    let window = c!(gtk_window_new(0 => c_int) -> P);
    let bar = c!(gtk_header_bar_new() -> P);
    let title = CString::new("Nexus Mods - lin-mods")?;
    let stack = c!(gtk_stack_new() -> P);
    BAR.store(bar, Relaxed);
    STACK.store(stack, Relaxed);
    CONTEXT.store(context, Relaxed);
    let view = new_view();
    let back = c!(gtk_button_new_from_icon_name(c"go-previous-symbolic".as_ptr() => *const c_char, 1 => c_int) -> P);
    let back_name = CString::new(tr!("Back", "Voltar"))?;
    c!(gtk_widget_set_tooltip_text(back => P, back_name.as_ptr() => *const c_char));
    c!(gtk_header_bar_set_show_close_button(bar => P, 1 => c_int));
    c!(gtk_header_bar_pack_start(bar => P, back => P));
    c!(gtk_window_set_titlebar(window => P, bar => P));
    c!(gtk_window_set_title(window => P, title.as_ptr() => *const c_char));
    c!(gtk_window_set_default_size(window => P, 1180 => c_int, 800 => c_int));
    c!(gtk_container_add(window => P, stack => P));
    VIEW.store(view, Relaxed);
    WINDOW.store(window, Relaxed);
    connect(back, c"clicked", on_back as *const () as P, null);
    connect(window, c"delete-event", on_close as *const () as P, null);
    connect(window, c"destroy", on_destroy as *const () as P, null);

    visit(&CString::new(page)?);
    c!(gtk_widget_show_all(window => P));

    std::thread::spawn(|| {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Some(page) = line.strip_prefix('+') {
                if page.starts_with(&site()) && let Ok(page) = CString::new(page) {
                    c!(g_idle_add(prepare => unsafe extern "C" fn(P) -> c_int, page.into_raw() as P => P) -> u32);
                }
            } else if line.starts_with(&site()) && let Ok(page) = CString::new(line) {
                PAGES.fetch_add(1, Relaxed);
                c!(g_idle_add(load => unsafe extern "C" fn(P) -> c_int, page.into_raw() as P => P) -> u32);
            }
        }
        c!(g_idle_add(quit => unsafe extern "C" fn(P) -> c_int, std::ptr::null_mut() => P) -> u32);
    });
    c!(gtk_main());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_and_downloads_go_anywhere() {
        assert_eq!(go("https://www.nexusmods.com/witcher3/mods/1"), Go::Here);
        assert_eq!(go("about:blank"), Go::Here);
        assert_eq!(go("nxm://witcher3/mods/1/files/2?key=a&expires=3"), Go::App);
        for bad in ["nxm://../mods/x", "file:///etc/passwd", "steam://run/1", "javascript:alert(1)", ""] {
            assert_eq!(go(bad), Go::Nowhere, "{bad}");
        }
    }

    #[test]
    fn other_sites_open_in_the_browser() {
        assert!(!show("https://gamebanana.com/mods/1", None));
        assert!(!show("https://www.nexusmods.com.example.org/", None));
    }
}
