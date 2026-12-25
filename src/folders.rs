//! Games where each mod has a folder of its own, and the game keeps the list that says which one goes first:
//! The Witcher 3 (`mods.settings`, the lowest number wins) and Kingdom Come: Deliverance (`Mods/mod_order.txt`,
//! the last line wins). This brings those lists in line with the order of the app.

use crate::deploy::Deploy;
use crate::games::{Game, Loader};
use crate::records::{self, Records};
use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

/// Where Script Merger puts the scripts that it joined: they have to win.
const MERGED: &str = "mod0000_MergedFiles";
const PRIORITY: &str = "Priority";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Witcher,
    KingdomCome,
}

/// Kingdom Come II isn't here: its list has to name the mods of the Steam Workshop too, or they don't load.
fn kind(g: &Game) -> Option<Kind> {
    match g.def.filter(|_| g.loader == Loader::Files)?.nexus.as_deref()? {
        "witcher3" => Some(Kind::Witcher),
        "kingdomcomedeliverance" => Some(Kind::KingdomCome),
        _ => None,
    }
}

pub fn applies(g: &Game) -> bool {
    kind(g).is_some()
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The folders of the mods that are on, the one that wins first.
fn mine(recs: &Records) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in recs.mods.iter().rev().filter(|r| r.off.is_none()) {
        for f in &r.files {
            let mut parts = f.split('/');
            if let (Some(top), Some(folder), Some(_)) = (parts.next(), parts.next(), parts.next())
                && same(top, "mods")
                && !out.iter().any(|o| same(o, folder))
            {
                out.push(folder.into());
            }
        }
    }
    out
}

/// The folder of the mods, and the names of the folders in it.
fn there(g: &Game) -> Option<(PathBuf, Vec<String>)> {
    let dirs = |p: PathBuf| fs::read_dir(p).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>();
    let at = g.dir().join(dirs(g.dir().to_path_buf()).into_iter().find(|n| same(n, "mods"))?);
    let mut names = dirs(at.clone());
    names.sort_by_key(|n| n.to_lowercase());
    Some((at, names))
}

/// The caller holds the game's lock.
pub fn sync(g: &Game) -> Result<()> {
    match kind(g) {
        Some(Kind::Witcher) => witcher(g),
        Some(Kind::KingdomCome) => kingdom_come(g),
        None => Ok(()),
    }
}

fn closed(g: &Game) -> Result<()> {
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    Ok(())
}

fn witcher(g: &Game) -> Result<()> {
    let mut recs = records::load(g.steam.appid);
    let mut mine = mine(&recs);
    // With one mod there is nothing to say.
    if mine.len() < 2 {
        mine.clear();
    }
    if mine.is_empty() && recs.listed.is_empty() {
        return Ok(());
    }
    // The game makes the folder the first time it opens; the list is made then, by "Play".
    let Some(dir) = crate::plugins::user_dir(g).map(|u| u.join("Documents/The Witcher 3")).filter(|d| d.is_dir()) else { return Ok(()) };
    let at = dir.join("mods.settings");
    let old = match fs::read_to_string(&at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r.with_context(|| at.display().to_string())?,
    };
    let merged = there(g).and_then(|(_, names)| names.into_iter().find(|n| same(n, MERGED)));
    let new = priorities(&old, &recs.listed, &mine, merged.as_deref());
    if new != old {
        closed(g)?;
        if new.is_empty() {
            fs::remove_file(&at)?;
        } else {
            let tmp = at.with_extension("settings.lin-mods");
            fs::write(&tmp, new)?;
            fs::rename(&tmp, &at)?;
        }
    }
    if recs.listed != mine {
        recs.listed = mine;
        records::save(g.steam.appid, &recs)?;
    }
    Ok(())
}

/// A section of `mods.settings`. What comes before the first one has no name.
struct Section {
    name: Option<String>,
    lines: Vec<String>,
}

impl Section {
    fn at(&self, key: &str) -> Option<usize> {
        self.lines.iter().position(|l| l.split_once('=').is_some_and(|(k, _)| same(k.trim(), key)))
    }

    fn value(&self, key: &str) -> Option<&str> {
        self.lines[self.at(key)?].split_once('=').map(|(_, v)| v.trim())
    }

    fn set(&mut self, key: &str, value: &str) {
        let line = format!("{key}={value}");
        match self.at(key) {
            Some(i) => self.lines[i] = line,
            None => {
                // Above the empty lines that end the section.
                let end = self.lines.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
                self.lines.insert(end, line);
            }
        }
    }
}

/// The text of `mods.settings` with these mods in this order, and without what the app had said about `gone`.
/// What the game or another program wrote stays: a mod that the game turned off is still off.
fn priorities(old: &str, gone: &[String], mods: &[String], merged: Option<&str>) -> String {
    let mut all = vec![Section { name: None, lines: Vec::new() }];
    for l in old.lines() {
        match l.trim().strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            Some(n) => all.push(Section { name: Some(n.into()), lines: Vec::new() }),
            None => all.last_mut().unwrap().lines.push(l.into()),
        }
    }
    let is = |s: &Section, n: &str| s.name.as_deref().is_some_and(|x| same(x, n));
    all.retain_mut(|s| {
        if !gone.iter().any(|n| is(s, n)) || mods.iter().any(|n| is(s, n)) {
            return true;
        }
        if let Some(i) = s.at(PRIORITY) {
            s.lines.remove(i);
        }
        // Saying only that the mod is on says nothing.
        s.lines.iter().any(|l| !l.trim().is_empty() && l.replace(' ', "") != "Enabled=1")
    });
    let ours = |s: &Section| mods.iter().map(String::as_str).chain(merged).any(|n| is(s, n));
    let taken: BTreeSet<u32> = all.iter().filter(|s| !ours(s)).filter_map(|s| s.value(PRIORITY)?.parse().ok()).collect();
    let numbers = (2..).filter(|n| !taken.contains(n));
    let first = merged.filter(|_| !mods.is_empty()).map(|m| (m, 1));
    for (m, n) in first.into_iter().chain(mods.iter().map(String::as_str).zip(numbers)) {
        let mut found = false;
        for s in all.iter_mut().filter(|s| is(s, m)) {
            s.set(PRIORITY, &n.to_string());
            found = true;
        }
        if !found {
            all.push(Section { name: Some(m.into()), lines: vec!["Enabled=1".into(), format!("{PRIORITY}={n}"), String::new()] });
        }
    }
    let end = if old.is_empty() || old.contains("\r\n") { "\r\n" } else { "\n" };
    let lines = all.into_iter().flat_map(|s| s.name.map(|n| format!("[{n}]")).into_iter().chain(s.lines));
    lines.map(|l| l + end).collect()
}

/// The game loads the folders by name when there is no list. With one, it leaves out what isn't in it.
fn kingdom_come(g: &Game) -> Result<()> {
    let mut recs = records::load(g.steam.appid);
    let mut mine = mine(&recs);
    mine.reverse();
    let Some((dir, names)) = there(g) else { return Ok(()) };
    let at = dir.join("mod_order.txt");
    let old = match fs::read_to_string(&at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        r => Some(r.with_context(|| at.display().to_string())?),
    };
    let new = order_list(old.as_deref(), recs.order_file, &recs.listed, &mine, &names);
    let own = new.is_some() && (recs.order_file || old.is_none());
    let listed = if new.is_some() { mine } else { Vec::new() };
    if new == old && own == recs.order_file && listed == recs.listed {
        return Ok(());
    }
    let mut tx = Deploy::new(g.dir());
    let tmp = records::data_dir().join(format!("{}.order.tmp", g.steam.appid));
    if new != old {
        closed(g)?;
        match &new {
            Some(text) => {
                fs::write(&tmp, text)?;
                let copied = tx.copy(&tmp, &at);
                let _ = fs::remove_file(&tmp);
                copied?;
            }
            None => {
                tx.set_aside(&at)?;
            }
        }
    }
    (recs.order_file, recs.listed) = (own, listed);
    records::save(g.steam.appid, &recs)?;
    tx.commit();
    Ok(())
}

/// What `mod_order.txt` should say; `None`: there should be none. `own`: the app made the one there is.
/// `mine`: the app's mods, the one that wins last. `names`: every folder there is.
fn order_list(old: Option<&str>, own: bool, before: &[String], mine: &[String], names: &[String]) -> Option<String> {
    let has = |l: &[String], n: &str| l.iter().any(|x| same(x, n));
    let others: Vec<String> = match old.filter(|_| !own) {
        // Of the user or of another program: only the lines of the app's mods change.
        Some(t) => t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !has(before, l) && !has(mine, l)).collect(),
        None => {
            let mut by_name = mine.to_vec();
            by_name.sort_by_key(|n| n.to_lowercase());
            // Names with spaces or dots may not be read as they are: better the game's own order than a mod that doesn't load.
            let plain = |n: &String| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if by_name == mine || !names.iter().all(plain) {
                return None;
            }
            names.iter().filter(|n| !has(mine, n)).cloned().collect()
        }
    };
    let end = if old.is_some_and(|o| o.contains("\r\n")) { "\r\n" } else { "\n" };
    let mut text = others.iter().chain(mine).cloned().collect::<Vec<_>>().join(end);
    if old.is_some_and(|o| o.ends_with('\n')) && !text.is_empty() {
        text += end;
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_witchers_list_keeps_what_others_wrote() {
        // As version 5.02 writes it: one that it turned off.
        let old = "[modold]\r\nEnabled=false\r\n\r\n[modHers]\r\nEnabled=1\r\nPriority=2\r\nVK=x\r\n";
        let new = priorities(old, &[], &v(&["modTop", "modOld"]), None);
        assert_eq!(new, "[modold]\r\nEnabled=false\r\nPriority=4\r\n\r\n[modHers]\r\nEnabled=1\r\nPriority=2\r\nVK=x\r\n[modTop]\r\nEnabled=1\r\nPriority=3\r\n\r\n");
        // The same again changes nothing; without the mods, it is what it was.
        assert_eq!(priorities(&new, &v(&["modTop", "modOld"]), &v(&["modTop", "modOld"]), None), new);
        assert_eq!(priorities(&new, &v(&["modTop", "modOld"]), &[], None), old);
        // Nothing before: nothing after.
        let new = priorities("", &[], &v(&["modA", "modB"]), Some("mod0000_MergedFiles"));
        assert!(new.contains("[mod0000_MergedFiles]\r\nEnabled=1\r\nPriority=1\r\n") && new.contains("[modA]\r\nEnabled=1\r\nPriority=2\r\n") && new.contains("[modB]\r\nEnabled=1\r\nPriority=3\r\n"), "{new}");
        assert_eq!(priorities(&priorities("", &[], &v(&["modA", "modB"]), None), &v(&["modA", "modB"]), &[], None), "");
    }

    #[test]
    fn no_mod_of_kingdom_come_is_left_out() {
        let names = v(&["alpha", "beta", "byhand"]);
        // The game's own order does.
        assert_eq!(order_list(None, false, &[], &v(&["alpha", "beta"]), &names), None);
        assert_eq!(order_list(None, false, &[], &v(&["beta", "alpha"]), &names).unwrap(), "byhand\nbeta\nalpha");
        // Back to it: the app's list goes away.
        assert_eq!(order_list(Some("byhand\nbeta\nalpha"), true, &v(&["beta", "alpha"]), &v(&["alpha", "beta"]), &names), None);
        assert_eq!(order_list(None, false, &[], &v(&["beta", "alpha"]), &v(&["alpha", "beta", "by hand"])), None);
        // Someone else's list stays, and the app's mods go in it: without that they don't load.
        assert_eq!(order_list(Some("byhand\r\nnot_here\r\n"), false, &[], &v(&["alpha"]), &names).unwrap(), "byhand\r\nnot_here\r\nalpha\r\n");
        assert_eq!(order_list(Some("byhand\r\nnot_here\r\nalpha\r\n"), false, &v(&["alpha"]), &[], &names).unwrap(), "byhand\r\nnot_here\r\n");
    }
}
