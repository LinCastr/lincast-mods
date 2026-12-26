//! Copies of the saves, made when the mods change: a mod can leave a save that doesn't open without it, or that
//! doesn't open at all. Kept in ~/.local/share/lin-mods/save-copies/<appid>/, out of the reach of "Restore to vanilla".

use crate::deploy::{Deploy, exists};
use crate::games::Game;
use crate::sets::{self, Place, What};
use crate::{mods, profiles, records};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How many copies of each kind stay.
const KEEP: usize = 5;
/// More than this is only copied when the user asks.
const AUTO_MAX: u64 = 1 << 30;

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Why {
    /// The mods changed.
    #[default]
    Mods,
    Asked,
    /// Another copy took their place.
    Restore,
}

/// What tells a set of saves from another without reading it.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Print {
    pub files: usize,
    pub bytes: u64,
    newest: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Copy {
    pub n: u64,
    pub at: u64,
    pub why: Why,
    /// How many mods were on.
    pub mods: usize,
    pub profile: String,
    pub print: Print,
    /// The places that it has (`Place::key`). Copies from before the list of save places don't say.
    #[serde(default)]
    pub places: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    /// The mods that were on the last time the app looked.
    seen: Option<Vec<String>>,
    #[serde(default)]
    copies: Vec<Copy>,
    #[serde(default)]
    last: u64,
}

/// One at a time.
static BUSY: Mutex<()> = Mutex::new(());

fn dir(g: &Game) -> PathBuf {
    records::data_dir().join("save-copies").join(g.steam.appid.to_string())
}

fn load(g: &Game) -> Index {
    fs::read(dir(g).join("index.json")).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

fn save(g: &Game, i: &Index) -> Result<()> {
    let d = dir(g);
    fs::create_dir_all(&d)?;
    let tmp = d.join("index.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(i)?)?;
    Ok(fs::rename(tmp, d.join("index.json"))?)
}

/// The places of the saves; with `kept`, the ones that are in a copy. A folder that is a link counts as what it
/// points to.
fn places(g: &Game, kept: Option<&Path>) -> Vec<Place> {
    sets::places(g, What::Saves, kept).into_iter().map(|p| Place { at: fs::canonicalize(&p.at).unwrap_or(p.at), ..p }).collect()
}

fn print(g: &Game) -> Print {
    let mut files = Vec::new();
    for p in places(g, None).iter().filter(|p| exists(&p.at)) {
        if p.at.is_file() { files.push(p.at.clone()) } else { crate::install::walk(&p.at, &mut files) }
    }
    let mut out = Print::default();
    for m in files.iter().filter_map(|f| f.metadata().ok()) {
        out.files += 1;
        out.bytes += m.len();
        out.newest = out.newest.max(m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()));
    }
    out
}

/// Newest first.
pub fn list(g: &Game) -> Vec<Copy> {
    let mut all = load(g).copies;
    all.retain(|c| dir(g).join(c.n.to_string()).is_dir());
    all.reverse();
    all
}

fn on(g: &Game) -> Vec<String> {
    let mut v: Vec<String> = mods::list(g).into_iter().filter(|m| m.enabled).map(|m| format!("{} {}", m.id, m.version.unwrap_or_default())).collect();
    v.sort();
    v
}

/// Copies the saves when the mods aren't the ones of the last time and the saves aren't the ones of the last copy.
/// Says whether it did.
pub fn after_change(g: &Game) -> Result<bool> {
    if !sets::known(g, What::Saves) || crate::proton::running(&g.steam) {
        return Ok(false);
    }
    let _busy = BUSY.lock();
    let mut index = load(g);
    let now = on(g);
    // Without mods from the start there is nothing to protect the saves from.
    if index.seen.as_ref() == Some(&now) || (index.seen.is_none() && now.is_empty()) {
        return Ok(false);
    }
    let print = print(g);
    let done = print.files > 0 && print.bytes <= AUTO_MAX && index.copies.last().is_none_or(|c| c.print != print);
    if done {
        copy(g, &mut index, Why::Mods, print, now.len())?;
    }
    index.seen = Some(now);
    save(g, &index)?;
    Ok(done)
}

/// Copies them now. `None`: the last copy is the same.
pub fn now(g: &Game, why: Why) -> Result<Option<Copy>> {
    let _busy = BUSY.lock();
    let mut index = load(g);
    let print = print(g);
    if print.files == 0 {
        bail!("{}", tr!("the app found no saves of this game", "o app não achou saves deste jogo"));
    }
    if index.copies.last().is_some_and(|c| c.print == print && dir(g).join(c.n.to_string()).is_dir()) {
        return Ok(None);
    }
    copy(g, &mut index, why, print, on(g).len())?;
    save(g, &index)?;
    Ok(index.copies.last().cloned())
}

fn copy(g: &Game, index: &mut Index, why: Why, before: Print, mods: usize) -> Result<()> {
    let n = index.last + 1;
    let part = dir(g).join(format!("{n}.part"));
    if exists(&part) {
        fs::remove_dir_all(&part)?;
    }
    let mut tx = Deploy::new(&part);
    let all = places(g, None);
    for p in all.iter().filter(|p| exists(&p.at)) {
        sets::copy_all(&mut tx, &p.at, &part.join(&p.name))?;
    }
    // The game, Steam or a change of profile was writing them.
    if print(g) != before {
        bail!("{}", tr!("the saves changed while they were copied; try again", "os saves mudaram durante a cópia; tente de novo"));
    }
    tx.commit();
    fs::rename(&part, dir(g).join(n.to_string()))?;
    index.last = n;
    index.copies.push(Copy { n, at: records::now(), why, mods, profile: profiles::names(g).swap_remove(0), print: before, places: all.into_iter().map(|p| p.key).collect::<BTreeSet<_>>().into_iter().collect() });
    // The ones the user asked for don't make room for the others.
    let asked = why == Why::Asked;
    let same: Vec<u64> = index.copies.iter().filter(|c| (c.why == Why::Asked) == asked).map(|c| c.n).collect();
    for old in &same[..same.len().saturating_sub(KEEP)] {
        let at = dir(g).join(old.to_string());
        if exists(&at) {
            fs::remove_dir_all(&at).with_context(|| at.display().to_string())?;
        }
        index.copies.retain(|c| c.n != *old);
    }
    Ok(())
}

/// Puts the saves of a copy in place of the ones there are, which are copied first.
pub fn restore(g: &Game, n: u64) -> Result<()> {
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    let from = dir(g).join(n.to_string());
    let Some(copy) = list(g).into_iter().find(|c| c.n == n) else {
        bail!("{}", tr!("there is no copy {n} of the saves", "não existe a cópia {n} dos saves"));
    };
    // What the copy knew nothing about stays as it is.
    let of_copy = |p: &Place| if copy.places.is_empty() { exists(&from.join(&p.name)) } else { copy.places.contains(&p.key) };
    if !places(g, Some(&from)).iter().any(|p| exists(&from.join(&p.name))) {
        bail!("{}", tr!("the app doesn't know any more where the saves of this copy go: they are in {}", "o app não sabe mais para onde vão os saves desta cópia: eles estão em {}", from.display()));
    }
    let now: Vec<Place> = places(g, None).into_iter().filter(|p| exists(&p.at) && of_copy(p)).collect();
    // Out of the way: making room for the copy of now could take the one that is wanted.
    let hold = dir(g).join("restoring");
    if exists(&hold) {
        fs::remove_dir_all(&hold)?;
    }
    fs::rename(&from, &hold)?;
    let result = (|| {
        if print(g).files > 0 {
            self::now(g, Why::Restore)?;
        }
        let _lock = records::lock(g.steam.appid)?;
        let mut tx = Deploy::new(g.dir());
        for p in now {
            tx.set_aside(&p.at)?;
        }
        for p in places(g, Some(&hold)).iter().filter(|p| exists(&hold.join(&p.name))) {
            sets::copy_all(&mut tx, &hold.join(&p.name), &p.at)?;
        }
        tx.commit();
        Ok(())
    })();
    if load(g).copies.iter().any(|c| c.n == n) {
        fs::rename(&hold, &from)?;
    } else {
        fs::remove_dir_all(&hold)?;
    }
    result
}

impl Copy {
    /// "12 mods on · 3.4 MB · profile Hard".
    pub fn text(&self) -> String {
        let mut t = vec![match self.mods {
            1 => tr!("1 mod on", "1 mod ligado"),
            n => tr!("{n} mods on", "{n} mods ligados"),
        }];
        t.push(format!("{:.1} MB", self.print.bytes as f64 / 1e6));
        t.push(self.profile.clone());
        match self.why {
            Why::Mods => {}
            Why::Asked => t.push(tr!("copied by you", "copiado por você")),
            Why::Restore => t.push(tr!("before another copy took their place", "antes de outra cópia entrar no lugar")),
        }
        t.join(" · ")
    }
}
