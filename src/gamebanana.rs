//! GameBanana (gamebanana.com): search, files and versions. Its API needs no account. In the
//! records its mods are pages of a "gamebanana" domain, so the queue, the kept files, the
//! versions and the profiles are the same as for the Nexus.

use crate::browse::{Listing, Sort};
use crate::games::Game;
use crate::mods::Source;
use crate::records::NexusSource;
use crate::versions::{From, Version};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

pub const DOMAIN: &str = "gamebanana";

pub fn is(domain: &str) -> bool {
    domain.eq_ignore_ascii_case(DOMAIN)
}

pub fn page(mod_id: u64) -> String {
    format!("https://gamebanana.com/mods/{mod_id}")
}

/// The number in ".../mods/123", or just "123".
pub fn parse_id(s: &str) -> Option<u64> {
    let s = s.split_once("gamebanana.com/mods/").map_or(s, |(_, r)| r);
    s.split(['/', '?', '#']).next()?.parse().ok()
}

fn get(path: &str, query: &[(&str, &str)]) -> Result<Value> {
    // Tests answer in the site's place.
    let test = if cfg!(debug_assertions) { std::env::var("LINMODS_GAMEBANANA").ok() } else { None };
    let base = test.unwrap_or_else(|| "https://gamebanana.com/apiv11".into());
    let mut req = ureq::AgentBuilder::new()
        .user_agent(concat!("lin-mods/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .build()
        .get(&format!("{base}/{path}"));
    for (k, v) in query {
        req = req.query(k, v);
    }
    match req.call() {
        Ok(r) => Ok(r.into_json()?),
        Err(ureq::Error::Status(404, _)) => bail!("{}", tr!("this page is no longer on GameBanana", "esta página não está mais no GameBanana")),
        Err(e) => Err(anyhow!(e.to_string())).context(tr!("couldn't reach GameBanana", "falha ao falar com o GameBanana")),
    }
}

// ---- The game's number ----------------------------------------------------------

fn ids_file() -> PathBuf {
    crate::meta::cache_root().join("gamebanana.json")
}

fn ids() -> HashMap<String, u64> {
    std::fs::read_to_string(ids_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// What is already known, without asking the site. `Some(0)`: the game isn't there.
fn known(g: &Game) -> Option<u64> {
    g.def.and_then(|d| d.gamebanana).or_else(|| ids().get(&g.steam.name).copied())
}

pub fn there(g: &Game) -> bool {
    known(g).is_some_and(|id| id != 0)
}

/// The game's number on the site, asked once by its name.
pub fn game_id(g: &Game) -> Result<Option<u64>> {
    if let Some(id) = known(g) {
        return Ok(Some(id).filter(|id| *id != 0));
    }
    let v = get("Util/Game/NameMatch", &[("_sName", &g.steam.name)])?;
    let mut id = v["_aRecords"][0]["_idRow"].as_u64().unwrap_or(0);
    // Many games have a page and no mods.
    if id != 0 && listing(id, "", Sort::Popular, true, true)?.is_empty() {
        id = 0;
    }
    let mut all = ids();
    all.insert(g.steam.name.clone(), id);
    let _ = std::fs::create_dir_all(crate::meta::cache_root());
    let _ = std::fs::write(ids_file(), serde_json::to_string(&all)?);
    Ok(Some(id).filter(|id| *id != 0))
}

// ---- Search ---------------------------------------------------------------------

pub fn search(g: &Game, query: &str, sort: Sort, adult: bool, deprecated: bool) -> Result<Vec<Listing>> {
    let id = game_id(g)?.with_context(|| tr!("this game is not on GameBanana", "este jogo não está no GameBanana"))?;
    listing(id, query, sort, adult, deprecated)
}

fn listing(game: u64, query: &str, sort: Sort, adult: bool, deprecated: bool) -> Result<Vec<Listing>> {
    let (game, q) = (game.to_string(), query.trim());
    let v = if q.chars().count() >= 2 {
        let order = if sort == Sort::Updated { "udate" } else { "best_match" };
        get("Util/Search/Results", &[("_sModelName", "Mod"), ("_sOrder", order), ("_idGameRow", &game), ("_sSearchString", q), ("_nPage", "1")])?
    } else {
        let order = match sort {
            Sort::Popular => "Generic_MostDownloaded",
            Sort::Updated => "Generic_LatestModified",
            Sort::Name => "Generic_Alphabetically",
        };
        get("Mod/Index", &[("_nPerpage", "50"), ("_nPage", "1"), ("_aFilters[Generic_Game]", &game), ("_sSort", order)])?
    };
    let mut list = parse(&v, adult, deprecated);
    if sort == Sort::Name {
        list.sort_by_key(|l| l.name.to_lowercase());
    }
    Ok(list)
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().trim().to_string()
}

fn picture(v: &Value) -> Option<String> {
    let i = &v["_aPreviewMedia"]["_aImages"][0];
    let file = i["_sFile220"].as_str().or(i["_sFile100"].as_str()).or(i["_sFile"].as_str())?;
    Some(format!("{}/{file}", i["_sBaseUrl"].as_str()?))
}

fn parse(v: &Value, adult: bool, deprecated: bool) -> Vec<Listing> {
    let shown = |m: &&Value| {
        let rated = m["_bHasContentRatings"].as_bool() == Some(true) || m["_sInitialVisibility"].as_str().is_some_and(|v| v != "show");
        m["_bHasFiles"].as_bool() != Some(false) && (deprecated || m["_bIsObsolete"].as_bool() != Some(true)) && (adult || !rated)
    };
    v["_aRecords"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(shown)
        .filter_map(|m| {
            let id = m["_idRow"].as_u64()?;
            Some(Listing {
                source: Some(Source::GameBanana),
                id: id.to_string(),
                name: text(m, "_sName"),
                author: text(&m["_aSubmitter"], "_sName"),
                version: text(m, "_sVersion"),
                icon_url: picture(m),
                page: page(id),
                ..Default::default()
            })
        })
        .collect()
}

// ---- Files ----------------------------------------------------------------------

/// A mod as its page is now.
pub struct Page {
    pub id: u64,
    pub name: String,
    pub version: String,
    pub picture: Option<String>,
    /// Hidden or deleted by the site or the author.
    pub gone: bool,
    files: Value,
}

/// Several pages in one request.
pub fn pages(mods: &[u64]) -> Result<Vec<Page>> {
    let mut all = Vec::new();
    for some in mods.chunks(50) {
        let ids: Vec<String> = some.iter().map(u64::to_string).collect();
        let v = get("Mod/Multi", &[("_csvRowIds", &ids.join(",")), ("_csvProperties", "_idRow,_sName,_sVersion,_aFiles,_bIsTrashed,_bIsWithheld,_aPreviewMedia")])?;
        all.extend(v.as_array().into_iter().flatten().filter_map(|m| {
            Some(Page {
                id: m["_idRow"].as_u64()?,
                name: text(m, "_sName"),
                version: text(m, "_sVersion"),
                picture: picture(m),
                gone: m["_bIsTrashed"].as_bool() == Some(true) || m["_bIsWithheld"].as_bool() == Some(true),
                files: m["_aFiles"].clone(),
            })
        }));
    }
    Ok(all)
}

fn one(mod_id: u64) -> Result<Page> {
    let found = pages(&[mod_id])?.into_iter().find(|p| p.id == mod_id && !p.gone);
    found.with_context(|| tr!("this page is no longer on GameBanana", "esta página não está mais no GameBanana"))
}

impl Page {
    /// The files that can be mods: pages also have notes and data for other managers.
    fn archives(&self) -> impl Iterator<Item = &Value> {
        let is_archive = |f: &&Value| {
            let name = f["_sFile"].as_str().unwrap_or_default().to_lowercase();
            [".zip", ".7z", ".rar"].iter().any(|e| name.ends_with(e))
        };
        self.files.as_array().into_iter().flatten().filter(is_archive)
    }

    fn current(&self) -> impl Iterator<Item = &Value> {
        self.archives().filter(|f| f["_bIsArchived"].as_bool() != Some(true))
    }

    /// The version of the page belongs to its current files; the old ones only have their own.
    fn version_of(&self, f: &Value) -> Option<String> {
        let own = text(f, "_sVersion");
        let old = f["_bIsArchived"].as_bool() == Some(true);
        [if old { String::new() } else { self.version.clone() }, own].into_iter().find(|v| !v.is_empty())
    }

    /// What to show when the page has something newer than this file.
    pub fn newer(&self, version: Option<&str>, file_id: Option<u64>) -> Option<String> {
        if self.gone {
            return None;
        }
        let newer = !self.version.is_empty() && version.is_some_and(|v| crate::nexus::is_newer(&self.version, v));
        let replaced = file_id.is_some_and(|id| self.current().next().is_some() && !self.current().any(|f| f["_idRow"].as_u64() == Some(id)));
        if newer {
            return Some(self.version.clone());
        }
        replaced.then(|| tr!("new file", "arquivo novo"))
    }

    fn versions(&self, have: Option<u64>) -> Vec<Version> {
        let still_there = have.is_some_and(|id| self.current().any(|f| f["_idRow"].as_u64() == Some(id)));
        let mut all: Vec<Version> = self
            .archives()
            .filter_map(|f| {
                let file_id = f["_idRow"].as_u64()?;
                let version = self.version_of(f);
                // Next to an installed file that is still offered, the others are its extras.
                let whole = !still_there || have == Some(file_id) || f["_bIsArchived"].as_bool() == Some(true);
                let name = [text(f, "_sDescription"), text(f, "_sFile")].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
                Some(Version {
                    number: version.clone().unwrap_or_else(|| text(f, "_sFile")),
                    name,
                    date: f["_tsDateAdded"].as_u64().unwrap_or(0),
                    from: From::Nexus { source: NexusSource { domain: DOMAIN.into(), mod_id: self.id, file_id, version }, whole },
                    installed: have == Some(file_id),
                    kept: None,
                })
            })
            .collect();
        all.sort_by_key(|v| std::cmp::Reverse(v.date));
        all
    }
}

/// Every version on the page, newest first.
pub fn versions(mod_id: u64, have: Option<u64>) -> Result<Vec<Version>> {
    Ok(one(mod_id)?.versions(have))
}

/// The files to choose from when getting the mod: the ones the author still offers.
pub fn to_get(mod_id: u64, have: Option<u64>) -> Result<Vec<Version>> {
    let p = one(mod_id)?;
    let current: Vec<u64> = p.current().filter_map(|f| f["_idRow"].as_u64()).collect();
    let mut all = p.versions(have);
    all.retain(|v| matches!(&v.from, From::Nexus { source, .. } if current.contains(&source.file_id)));
    if all.is_empty() {
        bail!("{}", tr!("its page has no file to install", "a página dele não tem arquivo para instalar"));
    }
    Ok(all)
}

pub struct Download {
    pub mod_name: String,
    pub file_name: String,
    pub size: Option<u64>,
    pub md5: Option<String>,
    pub url: String,
    pub version: Option<String>,
}

pub fn download(mod_id: u64, file_id: u64) -> Result<Download> {
    let p = one(mod_id)?;
    let f = p.archives().find(|f| f["_idRow"].as_u64() == Some(file_id));
    let f = f.with_context(|| tr!("this file is no longer on GameBanana", "este arquivo não está mais no GameBanana"))?;
    if f["_sAvState"] == "done" && f["_sAvResult"].as_str().is_some_and(|r| r != "clean") {
        bail!("{}", tr!("GameBanana's antivirus found a problem in this file", "o antivírus do GameBanana encontrou um problema neste arquivo"));
    }
    let file_name = text(f, "_sFile");
    if !crate::install::is_plain_name(&file_name) {
        bail!("GameBanana: {file_name:?}");
    }
    Ok(Download {
        mod_name: p.name.clone(),
        version: p.version_of(f),
        size: f["_nFilesize"].as_u64(),
        md5: f["_sMd5Checksum"].as_str().filter(|m| m.len() == 32).map(String::from),
        url: f["_sDownloadUrl"].as_str().context("GameBanana")?.to_string(),
        file_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_of(version: &str, files: &[(u64, &str, bool)]) -> Page {
        let files: Vec<Value> = files.iter().map(|(id, name, old)| serde_json::json!({"_idRow": id, "_sFile": name, "_bIsArchived": old, "_tsDateAdded": id, "_sVersion": format!("f{id}")})).collect();
        Page { id: 5, name: "M".into(), version: version.into(), picture: None, gone: false, files: files.into() }
    }

    #[test]
    fn knows_when_a_page_has_something_newer() {
        let p = page_of("1.1", &[(1, "a.zip", true), (2, "b.7z", false), (3, "release.json", false)]);
        assert_eq!(p.newer(Some("1.0"), Some(1)).as_deref(), Some("1.1"));
        assert_eq!(p.newer(Some("1.1"), Some(2)), None);
        assert!(p.newer(Some("1.1"), Some(1)).is_some(), "the author replaced the file and kept the number");
        assert_eq!(p.newer(None, None), None);
        assert_eq!(page_of("", &[(2, "b.7z", false)]).newer(Some("f2"), Some(2)), None);
        assert_eq!(page_of("2", &[]).newer(Some("2"), Some(1)), None, "a page without files offers nothing");
    }

    #[test]
    fn versions_are_the_archives_of_the_page() {
        let p = page_of("1.1", &[(1, "a.zip", true), (2, "b.7z", false), (3, "release.json", false), (4, "hd.rar", false)]);
        let list = |have| -> Vec<(String, bool, bool)> { p.versions(have).into_iter().map(|v| (v.number, v.installed, matches!(v.from, From::Nexus { whole: true, .. }))).collect() };
        assert_eq!(list(Some(2)), [("1.1".into(), false, false), ("1.1".into(), true, true), ("f1".into(), false, true)]);
        assert!(list(Some(1)).iter().all(|v| v.2), "the installed one was replaced: any other takes its place");
    }

    #[test]
    fn reads_the_search() {
        let v = serde_json::json!({"_aRecords": [
            {"_idRow": 7, "_sName": "Hat", "_aSubmitter": {"_sName": "Ann"}, "_sVersion": "2", "_bHasFiles": true, "_sInitialVisibility": "show",
             "_aPreviewMedia": {"_aImages": [{"_sBaseUrl": "https://i", "_sFile": "a.jpg", "_sFile220": "220-a.jpg"}]}},
            {"_idRow": 8, "_sName": "Old", "_bIsObsolete": true},
            {"_idRow": 9, "_sName": "Rated", "_bHasContentRatings": true}]});
        let l = parse(&v, false, false);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].id.as_str(), l[0].author.as_str(), l[0].icon_url.as_deref()), ("7", "Ann", Some("https://i/220-a.jpg")));
        let names = |adult, deprecated| parse(&v, adult, deprecated).into_iter().map(|l| l.name).collect::<Vec<_>>();
        assert_eq!(names(true, false), ["Hat", "Rated"]);
        assert_eq!(names(false, true), ["Hat", "Old"]);
        assert_eq!(parse_id("https://gamebanana.com/mods/123?x"), Some(123));
        assert_eq!(parse_id("123"), Some(123));
        assert_eq!(parse_id("https://gamebanana.com/tools/1"), None);
    }
}
