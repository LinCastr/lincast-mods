//! Nexus collections: lists of mod files somebody put together. The list is public; what is
//! downloaded, and how, depends on the user's account.

use crate::games::Game;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub domain: String,
    pub slug: String,
    /// `None`: the latest one.
    pub revision: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub name: String,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Clone)]
pub struct Collection {
    pub name: String,
    pub revision: u64,
    pub items: Vec<Item>,
    /// Names of what isn't on the Nexus.
    pub elsewhere: Vec<String>,
    /// Where the site says its archive is.
    pub archive: String,
}

/// `nxm://<game>/collections/<slug>/revisions/<n>`, or the address of the collection's page.
pub fn parse(url: &str) -> Option<Link> {
    let url = url.trim();
    let path = match url.strip_prefix("nxm://") {
        Some(p) => p,
        None => {
            let p = url.strip_prefix("https://")?;
            let (host, p) = p.split_once('/')?;
            if !matches!(host, "www.nexusmods.com" | "next.nexusmods.com" | "nexusmods.com") {
                return None;
            }
            p.strip_prefix("games/").unwrap_or(p)
        }
    };
    let path = path.split(['?', '#']).next()?.trim_end_matches('/');
    let parts: Vec<&str> = path.split('/').collect();
    let [domain, "collections", slug, rest @ ..] = parts.as_slice() else { return None };
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
    if !plain(domain) || !plain(slug) {
        return None;
    }
    let revision = match rest {
        ["revisions", n, ..] => n.parse().ok(),
        _ => None,
    };
    Some(Link { domain: domain.to_lowercase(), slug: slug.to_string(), revision })
}

/// Number of the last published revision.
pub fn latest(domain: &str, slug: &str) -> Result<u64> {
    let v = ask(serde_json::json!({
        "query": "query($slug: String, $domain: String) { collectionRevision(slug: $slug, domainName: $domain, viewAdultContent: true) { revisionNumber } }",
        "variables": {"slug": slug, "domain": domain},
    }))?;
    v["data"]["collectionRevision"]["revisionNumber"].as_u64().with_context(|| tr!("collection not found on the Nexus", "coleção não encontrada no Nexus"))
}

fn ask(body: Value) -> Result<Value> {
    let r = crate::loaders::agent().post(&crate::nexus::graphql()).timeout(std::time::Duration::from_secs(60)).send_json(body);
    let r = r.map_err(|e| anyhow::anyhow!(e.to_string())).context(tr!("couldn't reach the Nexus", "falha ao falar com o Nexus"))?;
    Ok(r.into_json()?)
}

pub fn fetch(l: &Link) -> Result<Collection> {
    let body = serde_json::json!({
        "query": "query($slug: String, $rev: Int, $domain: String) { collectionRevision(slug: $slug, revision: $rev, domainName: $domain, viewAdultContent: true) { revisionNumber downloadLink collection { name } modFiles { fileId optional file { modId mod { name game { domainName } } } } externalResources { name } } }",
        "variables": {"slug": l.slug, "rev": l.revision, "domain": l.domain},
    });
    read(&ask(body)?, &l.domain)
}

fn read(v: &Value, domain: &str) -> Result<Collection> {
    let r = &v["data"]["collectionRevision"];
    if !r.is_object() {
        bail!("{}", tr!("collection not found on the Nexus", "coleção não encontrada no Nexus"));
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_string();
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
    let items = r["modFiles"].as_array().into_iter().flatten().filter_map(|f| {
        let m = &f["file"]["mod"];
        Some(Item {
            // A few files may be of the "site" game (tools); the address needs the right one.
            domain: Some(text(&m["game"]["domainName"])).filter(|d| plain(d)).unwrap_or_else(|| domain.to_string()),
            mod_id: f["file"]["modId"].as_u64()?,
            file_id: f["fileId"].as_u64()?,
            name: text(&m["name"]),
            optional: f["optional"].as_bool().unwrap_or(false),
        })
    });
    Ok(Collection {
        name: text(&r["collection"]["name"]),
        revision: r["revisionNumber"].as_u64().unwrap_or(0),
        items: items.collect(),
        elsewhere: r["externalResources"].as_array().into_iter().flatten().map(|e| text(&e["name"])).filter(|n| !n.is_empty()).collect(),
        archive: text(&r["downloadLink"]),
    })
}

/// The mods of the collection that the game doesn't have, without the optional ones.
pub fn missing(game: &Game, c: &Collection) -> Vec<Item> {
    let recs = crate::records::load(game.steam.appid);
    let mut mods: HashSet<(String, u64)> = crate::mods::list(game).into_iter().filter_map(|m| m.nexus_key).collect();
    let mut files: HashSet<(String, u64)> = recs.mods.into_iter().filter_map(|m| m.nexus.map(|n| (n.domain, n.file_id))).collect();
    // Of what a collection brought, the exact file is known.
    let brought: Vec<_> = recs.collections.iter().flat_map(|c| c.files.iter().filter(|f| c.got.contains(&f.2))).filter(|(d, m, _)| mods.contains(&(d.clone(), *m))).collect();
    files.extend(brought.iter().map(|(d, _, f)| (d.clone(), *f)));
    brought.iter().for_each(|(d, m, _)| {
        mods.remove(&(d.clone(), *m));
    });
    not_in(c, &files, &mods)
}

/// Ids of the installed mods that are in the collection.
pub fn installed(game: &Game, c: &Collection) -> Vec<String> {
    let of = |m: &crate::mods::Mod| m.nexus_key.as_ref().is_some_and(|(d, id)| c.items.iter().any(|i| i.mod_id == *id && i.domain == *d));
    crate::mods::list(game).into_iter().filter(of).map(|m| m.id).collect()
}

fn not_in(c: &Collection, files: &HashSet<(String, u64)>, mods: &HashSet<(String, u64)>) -> Vec<Item> {
    c.items
        .iter()
        .filter(|i| !i.optional && !files.contains(&(i.domain.clone(), i.file_id)))
        // Another version of the mod is there. With several files of one mod, only the file tells.
        .filter(|i| !mods.contains(&(i.domain.clone(), i.mod_id)) || c.items.iter().filter(|x| x.mod_id == i.mod_id).count() > 1)
        .cloned()
        .collect()
}

/// In the place of a file's ID: whichever the user picks on the page of the mod.
pub const ANY_FILE: u64 = 0;

/// Page with the download button of a file, for free accounts. It gives back an nxm:// link.
pub fn page(i: &Item) -> String {
    if crate::gamebanana::is(&i.domain) {
        return crate::gamebanana::page(i.mod_id);
    }
    // Several files, and only the user can tell which.
    if i.file_id == ANY_FILE {
        return crate::nexus::mod_page(&i.domain, i.mod_id);
    }
    format!("https://www.nexusmods.com/{}/mods/{}?tab=files&file_id={}&nmm=1", i.domain, i.mod_id, i.file_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_collection_links() {
        let l = |r| Some(Link { domain: "stardewvalley".into(), slug: "tckf0m".into(), revision: r });
        assert_eq!(parse("nxm://stardewvalley/collections/tckf0m/revisions/114"), l(Some(114)));
        assert_eq!(parse("https://next.nexusmods.com/stardewvalley/collections/tckf0m?tab=mods"), l(None));
        assert_eq!(parse("https://www.nexusmods.com/games/stardewvalley/collections/tckf0m/revisions/3/mods"), l(Some(3)));
        assert_eq!(parse("https://evil.com/stardewvalley/collections/tckf0m"), None);
        assert_eq!(parse("nxm://stardewvalley/mods/1/files/2"), None);
        assert_eq!(parse("nxm://x/collections/a\"b"), None);
    }

    #[test]
    fn lists_what_is_missing() {
        let file = |m: u64, f: u64, opt: bool| serde_json::json!({"fileId": f, "optional": opt, "file": {"modId": m, "mod": {"name": format!("m{m}"), "game": {"domainName": "stardewvalley"}}}});
        let v = serde_json::json!({"data": {"collectionRevision": {"revisionNumber": 2, "collection": {"name": "C"},
            "modFiles": [file(1, 10, false), file(2, 20, false), file(3, 30, false), file(3, 31, false), file(4, 40, true)],
            "externalResources": [{"name": "Tool"}, {"name": null}]}}});
        let c = read(&v, "stardewvalley").unwrap();
        assert_eq!((c.items.len(), c.elsewhere.as_slice()), (5, ["Tool".to_string()].as_slice()));
        let d = |n| ("stardewvalley".to_string(), n);
        let left = not_in(&c, &HashSet::from([d(30)]), &HashSet::from([d(1), d(3)]));
        assert_eq!(left.iter().map(|i| i.file_id).collect::<Vec<_>>(), [20, 31]);
        assert!(read(&serde_json::json!({"data": {"collectionRevision": null}}), "x").is_err());
    }
}
