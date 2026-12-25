//! The list of downloads from the Nexus: a queue that can be paused, and the files kept after
//! installing, so a mod can be put back or taken to an older version without downloading again.
//! The one-time keys of the links stay in memory only.

use crate::fetch::{self, Expected, Stopped};
use crate::nexus::{self, Downloaded, NxmLink};
use crate::records::{self, NexusSource};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Downloads at the same time.
const AT_ONCE: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Waiting,
    Running,
    Paused,
    Failed,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub appid: u32,
    pub game: String,
    pub name: String,
    /// Where it is, or will be. Empty until the site says the file's name.
    #[serde(default)]
    pub path: PathBuf,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub done: u64,
    pub state: State,
    #[serde(default)]
    pub error: String,
    pub source: NexusSource,
    #[serde(default)]
    pub installed: bool,
}

struct List {
    items: Vec<Item>,
    links: HashMap<u64, NxmLink>,
    /// Files (of a mod's page) that the user chose to take the place of the installed version.
    fresh: HashSet<(u64, u64)>,
}

static LIST: Mutex<Option<List>> = Mutex::new(None);

fn file() -> PathBuf {
    records::data_dir().join("downloads.json")
}

/// The list, read from disk the first time. What was running when the app closed is paused.
fn with<T>(f: impl FnOnce(&mut List) -> T) -> T {
    let mut guard: MutexGuard<Option<List>> = LIST.lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.get_or_insert_with(|| {
        let mut items: Vec<Item> = fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        items.retain(|i| i.state != State::Done || i.path.is_file());
        for i in items.iter_mut().filter(|i| matches!(i.state, State::Running | State::Waiting)) {
            i.state = State::Paused;
        }
        List { items, links: HashMap::new(), fresh: HashSet::new() }
    });
    f(list)
}

fn save(l: &List) {
    let write = || -> Result<()> {
        fs::create_dir_all(records::data_dir())?;
        let tmp = file().with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&l.items)?)?;
        Ok(fs::rename(&tmp, file())?)
    };
    if let Err(e) = write() {
        crate::log::line(&format!("list of downloads: {e:#}"));
    }
}

fn change(id: u64, f: impl FnOnce(&mut Item)) {
    with(|l| {
        if let Some(i) = l.items.iter_mut().find(|i| i.id == id) {
            f(i);
        }
        save(l);
    });
}

/// Newest first.
pub fn list() -> Vec<Item> {
    with(|l| l.items.iter().rev().cloned().collect())
}

pub fn get(id: u64) -> Option<Item> {
    with(|l| l.items.iter().find(|i| i.id == id).cloned())
}

fn state(id: u64) -> Option<State> {
    with(|l| l.items.iter().find(|i| i.id == id).map(|i| i.state))
}

pub fn active() -> usize {
    with(|l| l.items.iter().filter(|i| matches!(i.state, State::Running | State::Waiting)).count())
}

/// Where new downloads go: the folder chosen in Settings, or the app's own.
pub fn dir() -> PathBuf {
    match crate::config::load().downloads {
        Some(d) if d.is_absolute() => d,
        _ => records::data_dir().join("downloads"),
    }
}

/// Puts a link in the queue. The same file again (a new link for a paused one, or one that is
/// already here) goes back to the item it had.
pub fn add(appid: u32, game: &str, link: NxmLink) -> u64 {
    with(|l| {
        let same = l.items.iter().position(|i| i.appid == appid && i.source.mod_id == link.mod_id && i.source.file_id == link.file_id && i.source.domain == link.domain);
        let id = match same {
            Some(n) => {
                let i = &mut l.items[n];
                if !matches!(i.state, State::Running | State::Waiting) {
                    i.state = State::Waiting;
                    i.error.clear();
                }
                i.id
            }
            None => {
                let id = l.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
                l.items.push(Item {
                    id,
                    appid,
                    game: game.into(),
                    name: String::new(),
                    path: PathBuf::new(),
                    size: 0,
                    done: 0,
                    state: State::Waiting,
                    error: String::new(),
                    source: NexusSource { domain: link.domain.clone(), mod_id: link.mod_id, file_id: link.file_id, version: None },
                    installed: false,
                });
                id
            }
        };
        l.links.insert(id, link);
        save(l);
        id
    })
}

/// Takes in a file that the user downloaded on the site's page: it goes to the place it would have had. It is
/// installed as the others are, when its link is added.
pub fn adopt(appid: u32, game: &str, info: &nexus::FileInfo, from: &Path) -> Result<()> {
    let size = fs::metadata(from)?.len();
    if info.size.is_some_and(|s| s != size) {
        bail!("{}", tr!("the file didn't come whole; download it again", "o arquivo não veio inteiro; baixe de novo"));
    }
    let path = dir().join(info.source.file_id.to_string()).join(&info.file_name);
    fs::create_dir_all(path.parent().context("folder")?)?;
    fs::rename(from, &path)?;
    let _ = from.parent().map(fs::remove_dir);
    with(|l| {
        l.items.retain(|i| !(i.appid == appid && i.source.mod_id == info.source.mod_id && i.source.file_id == info.source.file_id && i.source.domain == info.source.domain));
        let id = l.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        l.items.push(Item {
            id,
            appid,
            game: game.into(),
            name: info.mod_name.clone(),
            path,
            size,
            done: size,
            state: State::Paused,
            error: String::new(),
            source: info.source.clone(),
            installed: false,
        });
        save(l);
    });
    Ok(())
}

/// Is there a link that still works for it? (They last a few minutes, and not over a restart.)
pub fn has_link(id: u64) -> bool {
    with(|l| l.links.get(&id).is_some_and(|l| l.key.is_some() && !l.expired()))
}

/// Back to the queue. The caller runs `run` for it.
pub fn resume(id: u64) {
    change(id, |i| {
        i.state = State::Waiting;
        i.error.clear();
    });
}

pub fn pause(id: u64) {
    change(id, |i| {
        if matches!(i.state, State::Running | State::Waiting) {
            i.state = State::Paused;
        }
    });
}

/// Takes it out of the list, with its file.
pub fn remove(id: u64) {
    with(|l| {
        if let Some(n) = l.items.iter().position(|i| i.id == id) {
            let i = l.items.remove(n);
            l.links.remove(&id);
            delete_file(&i.path);
        }
        save(l);
    });
}

fn delete_file(p: &Path) {
    if p.as_os_str().is_empty() {
        return;
    }
    let _ = fs::remove_file(p);
    let _ = fs::remove_file(fetch::part(p));
    // Each file has a folder of its own; only an empty one goes.
    if let Some(d) = p.parent() {
        let _ = fs::remove_dir(d);
    }
}

/// The file of a download was installed. It stays, unless the user doesn't want them kept.
pub fn installed(path: &Path) {
    let keep = !crate::config::load().discard_downloads;
    with(|l| {
        if let Some(i) = l.items.iter_mut().find(|i| i.path == path) {
            i.installed = true;
        }
        if !keep && let Some(n) = l.items.iter().position(|i| i.path == path) {
            delete_file(&l.items.remove(n).path);
        }
        save(l);
    });
}

/// Deletes the files that were installed already. Returns how many bytes that freed.
pub fn clean() -> u64 {
    with(|l| {
        let mut freed = 0;
        l.items.retain(|i| {
            let gone = i.state == State::Done && i.installed;
            if gone {
                freed += fs::metadata(&i.path).map(|m| m.len()).unwrap_or(0);
                delete_file(&i.path);
            }
            !gone
        });
        save(l);
        freed
    })
}

/// The next install of this file takes the place of the installed version, instead of adding to it.
pub fn want_fresh(s: &NexusSource) {
    with(|l| l.fresh.insert((s.mod_id, s.file_id)));
}

pub fn take_fresh(s: &NexusSource) -> bool {
    with(|l| l.fresh.remove(&(s.mod_id, s.file_id)))
}

/// Files of a mod that are still here.
pub fn kept(domain: &str, mod_id: u64) -> Vec<(NexusSource, PathBuf)> {
    let of_mod = |i: &Item| i.state == State::Done && i.source.mod_id == mod_id && i.source.domain.eq_ignore_ascii_case(domain) && i.path.is_file();
    list().into_iter().filter(of_mod).map(|i| (i.source, i.path)).collect()
}

/// Waits for a place in the queue and downloads. `changed` is called when there is something
/// new to show. Pausing or removing it meanwhile ends with `Stopped`.
pub fn run(id: u64, changed: &dyn Fn()) -> Result<Downloaded> {
    loop {
        let go = with(|l| {
            let running = l.items.iter().filter(|i| i.state == State::Running).count();
            match l.items.iter_mut().find(|i| i.id == id) {
                Some(i) if i.state == State::Waiting && running < AT_ONCE => {
                    i.state = State::Running;
                    Some(true)
                }
                Some(i) if i.state == State::Waiting => Some(false),
                _ => None,
            }
        });
        match go {
            Some(true) => break,
            Some(false) => std::thread::sleep(Duration::from_millis(200)),
            None => return Err(Stopped.into()),
        }
    }
    changed();
    let r = download(id, changed);
    if let Err(e) = &r
        && !e.is::<Stopped>()
    {
        let text = format!("{e:#}");
        change(id, |i| {
            i.state = State::Failed;
            i.error = text;
        });
    }
    changed();
    r
}

fn download(id: u64, changed: &dyn Fn()) -> Result<Downloaded> {
    let item = get(id).ok_or(Stopped)?;
    let result = |i: &Item| Downloaded { path: i.path.clone(), mod_name: i.name.clone(), source: i.source.clone() };
    if !item.name.is_empty() && item.path.is_file() {
        change(id, |i| i.state = State::Done);
        return Ok(result(&item));
    }
    if crate::gamebanana::is(&item.source.domain) {
        let s = &item.source;
        let d = crate::gamebanana::download(s.mod_id, s.file_id)?;
        let source = NexusSource { version: d.version, ..s.clone() };
        // Both sites number their files from 1.
        let path = dir().join(format!("gamebanana-{}", s.file_id)).join(&d.file_name);
        let want = Expected { size: d.size, md5: d.md5, ..Default::default() };
        return bring(id, Found { name: d.mod_name, path, source, want, url: &|| Ok(d.url.clone()) }, changed);
    }
    let key = nexus::load_key().ok_or_else(|| anyhow!("{}", tr!("the Nexus API key is missing: see Settings", "falta a chave da API do Nexus: veja em Configurações")))?;
    let s = &item.source;
    let link = with(|l| l.links.get(&id).cloned()).filter(|l| !l.expired());
    let link = link.unwrap_or(NxmLink { domain: s.domain.clone(), mod_id: s.mod_id, file_id: s.file_id, key: None, expires: None });
    let info = nexus::file_info(&link, &key)?;
    let path = dir().join(link.file_id.to_string()).join(&info.file_name);
    let want = Expected { size: info.size, ..Default::default() };
    bring(id, Found { name: info.mod_name, path, source: info.source, want, url: &|| nexus::address(&link, &key) }, changed)
}

/// What the site says about an item of the queue.
struct Found<'a> {
    name: String,
    path: PathBuf,
    source: NexusSource,
    want: Expected,
    /// Asked at the last moment: the Nexus' addresses don't last.
    url: &'a dyn Fn() -> Result<String>,
}

fn bring(id: u64, f: Found, changed: &dyn Fn()) -> Result<Downloaded> {
    let item = get(id).ok_or(Stopped)?;
    if item.path != f.path && !item.path.as_os_str().is_empty() {
        delete_file(&item.path);
    }
    change(id, |i| {
        i.name = f.name.clone();
        i.path = f.path.clone();
        i.size = f.want.size.unwrap_or(0);
        i.source = f.source.clone();
    });
    changed();
    let url = (f.url)()?;
    let mut last = u64::MAX;
    let mut progress = |done: u64, total: u64| {
        let step = (done * 100).checked_div(total).unwrap_or(done >> 20);
        if step != last {
            last = step;
            with(|l| {
                if let Some(i) = l.items.iter_mut().find(|i| i.id == id) {
                    (i.done, i.size) = (done, total);
                }
            });
            changed();
        }
    };
    fetch::file(&url, &f.path, &f.want, &|| state(id) == Some(State::Running), &mut progress)?;
    change(id, |i| {
        i.state = State::Done;
        i.done = i.size;
    });
    get(id).map(|i| Downloaded { path: i.path, mod_name: i.name, source: i.source }).context("download")
}

/// Changes the folder of the next downloads. The files that are there stay where they are.
pub fn set_dir(d: &Path) -> Result<()> {
    let probe = d.join(".lin-mods");
    if !d.is_absolute() || fs::write(&probe, "").is_err() {
        bail!("{}", tr!("the app can't write in {}", "o app não consegue gravar em {}", d.display()));
    }
    let _ = fs::remove_file(probe);
    let mut c = crate::config::load();
    c.downloads = Some(d.to_path_buf());
    crate::config::save(&c);
    Ok(())
}
