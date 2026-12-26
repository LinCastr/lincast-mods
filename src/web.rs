//! A window of the app's own for the pages of mods: the ones of the Nexus with a download to click on, for
//! accounts without Premium, and any page that the user wants to read. The user clicks on the site's button, as
//! in any browser, and the nxm:// link that comes out of it goes to the app.
//! It never clicks, fills in or reads anything on the page. Files that the site gives itself ("Manual
//! Download") are saved with the other downloads, and the app hears where.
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
/// Other sites with pages of mods. To read: files come from the Nexus only.
const OTHERS: &[&str] = &["https://thunderstore.io/", "https://gamebanana.com/"];
/// Before the address of a page that is only to be read.
const READ: char = '?';

/// Starts the message about a file that was downloaded: its path, a tab, and the page it came from.
pub const FILE: &str = "file\t";
/// The start of the names of the folders where those files arrive.
const FOLDER: &str = "manual-";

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

/// Shows a page of the Nexus with something to download. False: it can't, and the page has to open elsewhere.
pub fn show(page: &str, wayland: Option<&std::ffi::OsString>) -> bool {
    page.strip_prefix(SITE).is_some_and(|rest| ask(format!("{}{rest}", site()), wayland))
}

/// Shows the page of a mod, which stays open until the user closes it. False: as in `show`.
pub fn read(page: &str, wayland: Option<&std::ffi::OsString>) -> bool {
    let page = match page.strip_prefix(SITE) {
        Some(rest) => format!("{}{rest}", site()),
        None if OTHERS.iter().any(|s| page.starts_with(s)) => page.into(),
        None => return false,
    };
    ask(format!("{READ}{page}"), wayland)
}

/// Gives a page to the window that is open, or opens one.
fn ask(page: String, wayland: Option<&std::ffi::OsString>) -> bool {
    if !available() || page.contains(['\n', '\r']) {
        return false;
    }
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
/// The page that shows is only to be read: the window doesn't close after a download.
static READING: AtomicBool = AtomicBool::new(false);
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
        "ror2mm" if crate::thunderstore::PackageRef::parse(uri).is_ok() => Go::App,
        _ => Go::Nowhere,
    }
}

/// Is it an address of the Nexus? Ads can start downloads too: those of others are refused.
fn from_nexus(uri: &str) -> bool {
    if cfg!(debug_assertions) && std::env::var_os("LINMODS_NEXUS_SITE").is_some() && uri.starts_with(&site()) {
        return true;
    }
    uri.strip_prefix("https://").is_some_and(|r| {
        let host = r.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
        ["nexusmods.com", "nexus-cdn.com"].iter().any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
    })
}

/// The name of a file, from what the server suggests: never a path, nor something hidden.
fn file_name(suggested: &str) -> String {
    let name = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().trim_start_matches('.');
    if name.is_empty() { "download".into() } else { name.into() }
}

/// A file that is on its way.
struct Job {
    /// The address of WebKit's object: only the main thread uses it.
    download: usize,
    page: String,
    path: PathBuf,
    percent: u32,
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

fn jobs() -> std::sync::MutexGuard<'static, Vec<Job>> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the window says above the page.
fn say(text: String) {
    if let Ok(text) = CString::new(text) {
        c!(gtk_header_bar_set_subtitle(BAR.load(Relaxed) => P, text.as_ptr() => *const c_char));
    }
}

/// A download starts: only what comes out of the page that shows has a place to go.
unsafe extern "C" fn on_download(_: P, download: P, _: P) {
    let view = c!(webkit_download_get_web_view(download => P) -> P);
    if view.is_null() || view != VIEW.load(Relaxed) {
        c!(webkit_download_cancel(download => P));
        return;
    }
    let null: P = std::ptr::null_mut();
    connect(download, c"decide-destination", on_destination as *const () as P, null);
    connect(download, c"received-data", on_data as *const () as P, null);
    connect(download, c"failed", on_failed as *const () as P, null);
    connect(download, c"finished", on_finished as *const () as P, null);
    say(tr!("Starting the download…", "Iniciando o download…"));
}

/// The site answered: the file goes to a folder of its own, beside the other downloads.
unsafe extern "C" fn on_destination(download: P, suggested: *const c_char, _: P) -> c_int {
    let response = c!(webkit_download_get_response(download => P) -> P);
    let from = text(c!(webkit_uri_response_get_uri(response => P) -> *const c_char));
    if !from_nexus(&from) {
        let host = from.split("://").nth(1).and_then(|r| r.split(['/', '?']).next()).unwrap_or_default().to_string();
        crate::log::line(&format!("a file of {host} was refused in the app's window"));
        let page = text(c!(webkit_web_view_get_uri(VIEW.load(Relaxed) => P) -> *const c_char));
        say(match OTHERS.iter().any(|s| page.starts_with(s)) {
            true => tr!("Not downloaded: install this one from lin-mods' Browse tab", "Não baixado: instale este pela aba Navegar do lin-mods"),
            false => tr!("Not downloaded: the file is from {host}, not from the Nexus", "Não baixado: o arquivo é de {host}, não do Nexus"),
        });
        c!(webkit_download_cancel(download => P));
        return 1;
    }
    let view = c!(webkit_download_get_web_view(download => P) -> P);
    let page = if view.is_null() { String::new() } else { text(c!(webkit_web_view_get_uri(view => P) -> *const c_char)) };
    let folder = (0..).map(|n| crate::downloads::dir().join(format!("{FOLDER}{}-{n}", std::process::id()))).find(|d| !d.exists());
    let path = folder.unwrap_or_default().join(file_name(&text(suggested)));
    let made = path.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok());
    // WebKit took only a file:// address before 2.40.
    let old = c!(webkit_get_major_version() -> u32) == 2 && c!(webkit_get_minor_version() -> u32) < 40;
    let to = CString::new(path.as_os_str().as_encoded_bytes()).ok().filter(|_| made);
    let Some(to) = to else {
        say(tr!("The app can't write in {}", "O app não consegue gravar em {}", crate::downloads::dir().display()));
        c!(webkit_download_cancel(download => P));
        return 1;
    };
    if old {
        let uri = c!(g_filename_to_uri(to.as_ptr() => *const c_char, std::ptr::null() => *const c_char, std::ptr::null_mut() => P) -> *mut c_char);
        c!(webkit_download_set_destination(download => P, uri => *const c_char));
        c!(g_free(uri as P => P));
    } else {
        c!(webkit_download_set_destination(download => P, to.as_ptr() => *const c_char));
    }
    crate::log::line("manual download in the app's window");
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    say(tr!("Downloading {name}…", "Baixando {name}…"));
    jobs().push(Job { download: download as usize, page, path, percent: 0 });
    1
}

unsafe extern "C" fn on_data(download: P, _: u64, _: P) {
    let percent = (c!(webkit_download_get_estimated_progress(download => P) -> f64) * 100.0) as u32;
    let mut jobs = jobs();
    if let Some(j) = jobs.iter_mut().find(|j| j.download == download as usize && j.percent != percent) {
        j.percent = percent;
        let name = j.path.file_name().unwrap_or_default().to_string_lossy();
        say(tr!("Downloading {name}: {percent}%", "Baixando {name}: {percent}%"));
    }
}

/// Before `on_finished`, when it didn't work.
unsafe extern "C" fn on_failed(download: P, _: P, _: P) {
    let mut jobs = jobs();
    let Some(at) = jobs.iter().position(|j| j.download == download as usize) else { return };
    let j = jobs.remove(at);
    crate::log::line("the manual download failed");
    say(tr!("The download failed. Try again.", "O download falhou. Tente de novo."));
    let _ = std::fs::remove_file(&j.path);
    let _ = j.path.parent().map(std::fs::remove_dir);
    // The window was closed while it came: here is the place to say that it didn't.
    c!(gtk_window_present(WINDOW.load(Relaxed) => P));
}

unsafe extern "C" fn on_finished(download: P, _: P) {
    let mut jobs = jobs();
    let Some(at) = jobs.iter().position(|j| j.download == download as usize) else { return };
    let j = jobs.remove(at);
    let sent = crate::ipc::send(&format!("{FILE}{}\t{}", j.path.display(), j.page));
    say(match sent {
        true => tr!("Downloaded: lin-mods is installing it", "Baixado: o lin-mods está instalando"),
        false => tr!("Downloaded to {}", "Baixado em {}", j.path.display()),
    });
    close_soon();
}

/// WebKit asks before each page (0), before each new window (1), and when it knows what an address has (2).
unsafe extern "C" fn on_decide(view: P, decision: P, kind: c_int, _: P) -> c_int {
    if kind == 2 {
        // Something that doesn't show in a page is a file. Left alone, WebKit drops it without a word.
        if view != VIEW.load(Relaxed) || c!(webkit_response_policy_decision_is_mime_type_supported(decision => P) -> c_int) != 0 {
            return 0;
        }
        c!(webkit_policy_decision_download(decision => P));
        return 1;
    }
    if kind > 2 {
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
        close_soon();
    } else if kind == 1 && c!(webkit_navigation_action_is_user_gesture(action => P) -> c_int) != 0 && uri.starts_with("https://") {
        // Ads and links to other sites: in the user's browser.
        std::thread::spawn(move || Command::new("xdg-open").arg(uri).status());
    }
    1
}

/// The app opens the next page when there is one; otherwise this is over.
fn close_soon() {
    if READING.load(Relaxed) {
        return;
    }
    let now = PAGES.load(Relaxed);
    c!(g_timeout_add(4000 => u32, close_if_idle => unsafe extern "C" fn(P) -> c_int, now as usize as P => P) -> u32);
}

unsafe extern "C" fn close_if_idle(pages: P) -> c_int {
    if PAGES.load(Relaxed) as usize == pages as usize && jobs().is_empty() {
        c!(gtk_widget_destroy(WINDOW.load(Relaxed) => P));
    }
    0
}

/// Goes to a page that the app asked for, and says above it what to do there.
fn visit(page: &CStr) {
    let bytes = page.to_bytes();
    let read = bytes.first() == Some(&(READ as u8));
    let page = if read { CStr::from_bytes_with_nul(&page.to_bytes_with_nul()[1..]).unwrap_or(page) } else { page };
    READING.store(read, Relaxed);
    let key = bytes.ends_with(b"/settings/api-keys");
    KEY_PAGE.store(key, Relaxed);
    let hint = match key {
        // The site's name is above it.
        _ if read => String::new(),
        true => tr!("At the bottom of the page, create your personal key and copy it to lin-mods' Settings", "No fim da página, crie sua chave pessoal e copie para as Configurações do lin-mods"),
        false => tr!("Click the download button: the mod goes to lin-mods", "Clique no botão de download: o mod vai para o lin-mods"),
    };
    say(hint);
    c!(webkit_web_view_load_uri(VIEW.load(Relaxed) => P, page.as_ptr() => *const c_char));
}

/// What was copied goes away with the program it came from: after the page of the key, closing the window only
/// hides it, and the process ends with the app. A download that is on its way goes on too.
unsafe extern "C" fn on_close(window: P, _: P, _: P) -> c_int {
    let coming = !jobs().is_empty();
    if !KEY_PAGE.load(Relaxed) && !coming {
        return 0;
    }
    c!(gtk_widget_hide(window => P));
    if coming {
        return 1;
    }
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
        READING.store(false, Relaxed);
        let view = next.remove(at).1 as P;
        let old = VIEW.swap(view, Relaxed);
        c!(gtk_stack_set_visible_child(STACK.load(Relaxed) => P, view => P));
        c!(gtk_widget_destroy(old => P));
        unsafe { on_uri(view, std::ptr::null_mut(), std::ptr::null_mut()) };
        c!(gtk_widget_grab_focus(view => P));
    } else {
        // Of another list; or a page to read, and the list may go on afterwards.
        let read = page.to_bytes().first() == Some(&(READ as u8));
        let gone = if read { Vec::new() } else { std::mem::take(&mut *next) };
        for (_, view) in gone {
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
    if let (Ok(title), Ok(host)) = (CString::new(format!("{host} - lin-mods")), CString::new(host)) {
        c!(gtk_header_bar_set_title(BAR.load(Relaxed) => P, host.as_ptr() => *const c_char));
        c!(gtk_window_set_title(WINDOW.load(Relaxed) => P, title.as_ptr() => *const c_char));
    }
}

unsafe extern "C" fn on_back(_: P, _: P) {
    c!(webkit_web_view_go_back(VIEW.load(Relaxed) => P));
}

fn connect(object: P, signal: &CStr, f: P, data: P) {
    c!(g_signal_connect_data(object => P, signal.as_ptr() => *const c_char, f => P, data => P, std::ptr::null_mut() => P, 0 => c_int) -> u64);
}

/// Downloads that a window left halfway. The files that came whole stay.
fn clean() {
    let folders = std::fs::read_dir(crate::downloads::dir()).into_iter().flatten().flatten();
    for d in folders.filter(|d| d.file_name().to_string_lossy().starts_with(FOLDER)) {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "wkdownload")) {
            // WebKit holds the final name with an empty file.
            let _ = std::fs::remove_file(f.path().with_extension(""));
            let _ = std::fs::remove_file(f.path());
        }
        // Only an empty one goes.
        let _ = std::fs::remove_dir(d.path());
    }
}

/// Does this window open the page?
fn takes(page: &str) -> bool {
    match page.strip_prefix(READ) {
        Some(p) => p.starts_with(&site()) || OTHERS.iter().any(|s| p.starts_with(s)),
        None => page.starts_with(&site()),
    }
}

/// `lin-mods web <page>`: the window. More pages come through stdin, one per line; it closes with the app.
pub fn run(page: &str) -> Result<()> {
    if !takes(page) {
        bail!("{}", tr!("not a page of a site with mods", "não é uma página de um site de mods"));
    }
    if symbol(c"webkit_web_view_new_with_context").is_none() {
        bail!("{}", tr!("WebKitGTK is not installed", "o WebKitGTK não está instalado"));
    }
    clean();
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
    connect(context, c"download-started", on_download as *const () as P, null);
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
            } else if takes(&line) && let Ok(page) = CString::new(line) {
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
        assert_eq!(go("ror2mm://v1/install/thunderstore.io/Owner/Cool_Mod/1.2.3/"), Go::App);
        for bad in ["nxm://../mods/x", "ror2mm://v1/install/", "file:///etc/passwd", "steam://run/1", "javascript:alert(1)", ""] {
            assert_eq!(go(bad), Go::Nowhere, "{bad}");
        }
    }

    #[test]
    fn only_files_of_the_nexus_are_saved() {
        assert!(from_nexus("https://cf-files.nexusmods.com/cdn/3024/1472/a.zip?md5=x"));
        assert!(from_nexus("https://supporter-files.nexus-cdn.com/1/2/a.7z"));
        for bad in ["https://example.com/nexusmods.com/a.zip", "https://evilnexusmods.com/a.zip", "https://nexusmods.com.example.org/a", "http://cf-files.nexusmods.com/a.zip", "https://example.com?.nexusmods.com", "https://user@example.com#.nexus-cdn.com", ""] {
            assert!(!from_nexus(bad), "{bad}");
        }
        assert_eq!(file_name("Script Hook-1-2.zip"), "Script Hook-1-2.zip");
        assert_eq!(file_name("../../.bashrc"), "bashrc");
        assert_eq!(file_name("a\\b\tc.zip"), "bc.zip");
        assert_eq!(file_name(".."), "download");
    }

    #[test]
    fn other_sites_open_in_the_browser() {
        assert!(!show("https://gamebanana.com/mods/1", None));
        assert!(!show("https://www.nexusmods.com.example.org/", None));
        for bad in ["https://github.com/a/b", "https://gamebanana.com.example.org/mods/1", "http://thunderstore.io/", "file:///etc/passwd", "?https://gamebanana.com/mods/1"] {
            assert!(!read(bad, None), "{bad}");
        }
        assert!(takes("?https://gamebanana.com/mods/1") && takes("?https://www.nexusmods.com/a/mods/1") && takes("https://www.nexusmods.com/a/mods/1"));
        // Only the Nexus has pages to download from here.
        assert!(!takes("https://gamebanana.com/mods/1") && !takes("?https://example.com/") && !takes("??https://gamebanana.com/"));
    }
}
