//! The lists that Wabbajack's gallery shows: their authors keep them in repositories of their own,
//! and one file has the address of each.

use crate::fetch;
use crate::games::Game;
use crate::wabbajack;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// A list to choose from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub title: String,
    pub author: String,
    pub version: String,
    /// The game's name on the Nexus.
    pub domain: String,
    pub adult: bool,
    /// "2026-10-11…": for the order.
    pub updated: String,
    /// Address of the .wabbajack, its size and hash.
    pub file: String,
    pub size: u64,
    pub hash: String,
    /// Bytes of the archives it downloads, and of what it installs.
    pub archives: u64,
    pub installed: u64,
}

fn get(url: &str) -> Result<String> {
    Ok(fetch::agent().get(url).call().map_err(|e| anyhow!(e.to_string()))?.into_string()?)
}

fn repositories() -> String {
    // Tests answer in the site's place.
    let test = if cfg!(debug_assertions) { std::env::var("LINMODS_WABBAJACK").ok() } else { None };
    test.unwrap_or_else(|| "https://raw.githubusercontent.com/wabbajack-tools/mod-lists/master".into()) + "/repositories.json"
}

fn cache() -> PathBuf {
    crate::meta::cache_root().join("wabbajack-gallery.json")
}

/// Every list of the gallery, kept for a few hours.
fn all() -> Result<Vec<Entry>> {
    let fresh = std::fs::metadata(cache()).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(6 * 3600)));
    if fresh && let Some(v) = std::fs::read_to_string(cache()).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        return Ok(v);
    }
    let unreachable = || tr!("couldn't reach Wabbajack's gallery", "falha ao falar com a galeria do Wabbajack");
    let v: serde_json::Value = serde_json::from_str(&get(&repositories()).with_context(unreachable)?).with_context(unreachable)?;
    let mut left: Vec<String> = v.as_object().into_iter().flatten().filter_map(|(_, u)| u.as_str()).map(String::from).collect();
    left.sort();
    left.dedup();
    let (left, found) = (Mutex::new(left), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| {
                loop {
                    let Some(url) = left.lock().unwrap_or_else(|e| e.into_inner()).pop() else { return };
                    // One author's mistake doesn't take the others' lists away.
                    match get(&url).and_then(|t| parse(&t)) {
                        Ok(l) => found.lock().unwrap_or_else(|e| e.into_inner()).extend(l),
                        Err(e) => crate::log::line(&format!("gallery {url}: {e:#}")),
                    }
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap_or_else(|e| e.into_inner());
    if found.is_empty() {
        return Err(anyhow!("{}", unreachable()));
    }
    found.sort_by(|a, b| b.updated.cmp(&a.updated).then(a.title.cmp(&b.title)));
    found.dedup_by(|a, b| a.file == b.file);
    let _ = std::fs::create_dir_all(crate::meta::cache_root());
    let _ = std::fs::write(cache(), serde_json::to_string(&found)?);
    Ok(found)
}

fn parse(text: &str) -> Result<Vec<Entry>> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let on = |v: &serde_json::Value| v.as_bool() == Some(true);
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter(|m| !on(&m["force_down"]) && !on(&m["utility_list"]))
        .filter_map(|m| {
            let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().trim().to_string();
            let d = &m["download_metadata"];
            Some(Entry {
                title: Some(s(&m["title"])).filter(|t| !t.is_empty())?,
                author: s(&m["author"]),
                version: s(&m["version"]),
                domain: wabbajack::domain_of(m["game"].as_str()?),
                adult: on(&m["nsfw"]),
                updated: s(&m["dateUpdated"]),
                file: Some(s(&m["links"]["download"])).filter(|u| u.starts_with("https://") || cfg!(debug_assertions) && u.starts_with("http://127.0.0.1"))?,
                size: d["Size"].as_u64()?,
                hash: s(&d["Hash"]),
                archives: d["SizeOfArchives"].as_u64().unwrap_or(0),
                installed: d["SizeOfInstalledFiles"].as_u64().unwrap_or(0),
            })
        })
        .collect())
}

/// The lists for this game, the ones updated last first.
pub fn lists(g: &Game, adult: bool) -> Result<Vec<Entry>> {
    Ok(all()?.into_iter().filter(|e| g.matches_nexus(&e.domain) && (adult || !e.adult)).collect())
}

impl Entry {
    pub fn describe(&self) -> String {
        let mut t: Vec<String> = [&self.author, &self.version].into_iter().filter(|s| !s.is_empty()).cloned().collect();
        if self.archives > 0 {
            t.push(tr!("{} to download", "{} para baixar", wabbajack::size_text(self.archives)));
        }
        if self.installed > 0 {
            t.push(tr!("{} installed", "{} instalada", wabbajack::size_text(self.installed)));
        }
        t.join(" · ")
    }

    /// Downloads the list itself (not its mods). `step`: bytes so far.
    pub fn download(&self, step: &dyn Fn(u64)) -> Result<PathBuf> {
        wabbajack::fetch_list(&self.file, &self.title, self.size, &self.hash, step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_authors_write() {
        let l = parse(
            r#"[{"title":"Big","author":"Ann","game":"SkyrimSpecialEdition","version":"1.2","nsfw":true,"dateUpdated":"2026-01-02",
              "links":{"download":"https://x/big.wabbajack"},"download_metadata":{"Hash":"h","Size":5,"SizeOfArchives":2147483648,"SizeOfInstalledFiles":3221225472}},
             {"title":"Down","game":"Fallout4","force_down":true,"links":{"download":"https://x/a"},"download_metadata":{"Size":1}},
             {"title":"Tool","game":"Fallout4","utility_list":true,"links":{"download":"https://x/a"},"download_metadata":{"Size":1}},
             {"title":"Bare","game":"Fallout4","links":{"download":"https://x/b"},"download_metadata":{"Size":1}},
             {"title":"Nowhere","game":"Fallout4","links":{}}]"#,
        )
        .unwrap();
        assert_eq!(l.iter().map(|e| (e.title.as_str(), e.domain.as_str(), e.adult)).collect::<Vec<_>>(), [("Big", "skyrimspecialedition", true), ("Bare", "fallout4", false)]);
        assert_eq!(l[0].describe(), "Ann · 1.2 · 2.0 GB to download · 3.0 GB installed");
        assert_eq!(l[1].describe(), "");
    }
}
