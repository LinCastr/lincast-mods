//! Every version of a mod that can be installed: what its page has, and the files kept from
//! earlier downloads.

use crate::downloads;
use crate::games::Game;
use crate::mods::Mod;
use crate::records::NexusSource;
use crate::thunderstore::PackageRef;
use crate::{browse, gamebanana, nexus, thunderstore};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum From {
    Package(PackageRef),
    /// A file of the mod's page. `whole`: it is the mod itself, not an extra.
    Nexus { source: NexusSource, whole: bool },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Version {
    pub number: String,
    /// Name of the file, when the page has more than one.
    pub name: String,
    /// Unix time, 0 when unknown.
    pub date: u64,
    pub from: From,
    pub installed: bool,
    /// Its file is still here.
    pub kept: Option<PathBuf>,
}

/// Newest first.
pub fn list(game: &Game, m: &Mod) -> Result<Vec<Version>> {
    if let Some((ns, name)) = &m.ts_key {
        let Some(community) = thunderstore::community_for(&game.steam) else {
            bail!("{}", tr!("this game is not on Thunderstore", "este jogo não está na Thunderstore"));
        };
        return Ok(browse::ts_versions(&community, ns, name)?
            .into_iter()
            .map(|(number, date)| Version {
                installed: m.version.as_deref() == Some(number.as_str()),
                name: String::new(),
                date,
                from: From::Package(PackageRef { namespace: ns.clone(), name: name.clone(), version: Some(number.clone()) }),
                kept: None,
                number,
            })
            .collect());
    }
    let Some((domain, id)) = &m.nexus_key else {
        bail!("{}", tr!("the app doesn't know which page this mod came from", "o app não sabe de que página este mod veio"));
    };
    let now = m.nexus.as_ref().map(|n| n.file_id);
    let mut all = match nexus::load_key() {
        _ if gamebanana::is(domain) => gamebanana::versions(*id, now)?,
        Some(key) => from_page(&nexus::files(domain, *id, &key)?, domain, *id),
        None => Vec::new(),
    };
    for (source, path) in downloads::kept(domain, *id) {
        let same = |v: &&mut Version| matches!(&v.from, From::Nexus { source: s, .. } if s.file_id == source.file_id);
        match all.iter_mut().find(same) {
            Some(v) => v.kept = Some(path),
            // The author took it off the page, or there is no key to look.
            None => all.push(Version {
                number: source.version.clone().unwrap_or_else(|| "?".into()),
                name: crate::install::clean_stem(&path),
                date: 0,
                from: From::Nexus { source, whole: true },
                installed: false,
                kept: Some(path),
            }),
        }
    }
    for v in &mut all {
        v.installed = matches!(&v.from, From::Nexus { source, .. } if Some(source.file_id) == now);
    }
    if all.is_empty() {
        bail!("{}", tr!("no version found: the Nexus key is missing (see Settings), and no file of this mod was kept", "nenhuma versão encontrada: falta a chave do Nexus (veja em Configurações), e nenhum arquivo deste mod foi guardado"));
    }
    Ok(all)
}

fn from_page(v: &serde_json::Value, domain: &str, mod_id: u64) -> Vec<Version> {
    let mut all: Vec<Version> = v["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let number = f["version"].as_str().or(f["mod_version"].as_str()).unwrap_or("?").to_string();
            let source = NexusSource { domain: domain.into(), mod_id, file_id: f["file_id"].as_u64()?, version: Some(number.clone()) };
            let whole = !matches!(f["category_name"].as_str(), Some("OPTIONAL" | "MISCELLANEOUS" | "UPDATE"));
            Some(Version {
                number,
                name: f["name"].as_str().unwrap_or_default().into(),
                date: f["uploaded_timestamp"].as_u64().unwrap_or(0),
                from: From::Nexus { source, whole },
                installed: false,
                kept: None,
            })
        })
        .collect();
    all.sort_by_key(|v| std::cmp::Reverse(v.date));
    all
}

/// Which file of the page to get: the one that took the place of the installed one, as the author
/// marked it, or the main file. More than one: only the user can tell.
pub fn to_get(page: &serde_json::Value, domain: &str, mod_id: u64, have: Option<u64>) -> Vec<Version> {
    let files = || page["files"].as_array().into_iter().flatten();
    let kind = |id: u64| files().find(|f| f["file_id"].as_u64() == Some(id)).and_then(|f| f["category_name"].as_str()).unwrap_or_default();
    let old = |k: &str| matches!(k, "" | "OLD_VERSION" | "ARCHIVED" | "REMOVED" | "DELETED");
    let updates: Vec<(u64, u64)> = page["file_updates"].as_array().into_iter().flatten().filter_map(|u| Some((u["old_file_id"].as_u64()?, u["new_file_id"].as_u64()?))).collect();
    let mut last = have;
    // As many steps as there are updates: a page can't make it go in circles.
    for _ in &updates {
        last = last.and_then(|id| updates.iter().find(|u| u.0 == id)).map(|u| u.1).or(last);
    }
    let id = |v: &Version| match &v.from {
        From::Nexus { source, .. } => source.file_id,
        From::Package(_) => 0,
    };
    let mut all = from_page(page, domain, mod_id);
    all.iter_mut().for_each(|v| v.installed = Some(id(v)) == have);
    if last != have && last.is_some_and(|l| !old(kind(l))) {
        all.retain(|v| Some(id(v)) == last);
        return all;
    }
    let main = all.iter().any(|v| kind(id(v)) == "MAIN");
    all.retain(|v| if main { kind(id(v)) == "MAIN" } else { !old(kind(id(v))) });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_to_get_is_the_one_that_followed() {
        let file = |id: u64, kind: &str| serde_json::json!({"file_id": id, "name": format!("f{id}"), "version": "1", "category_name": kind, "uploaded_timestamp": id});
        let get = |files: &[serde_json::Value], updates: &[(u64, u64)], have: Option<u64>| -> Vec<u64> {
            let updates: Vec<_> = updates.iter().map(|(a, b)| serde_json::json!({"old_file_id": a, "new_file_id": b})).collect();
            let page = serde_json::json!({"files": files, "file_updates": updates});
            to_get(&page, "g", 5, have).iter().map(|v| if let From::Nexus { source, .. } = &v.from { source.file_id } else { 0 }).collect()
        };
        let one = [file(1, "OLD_VERSION"), file(2, "MAIN"), file(3, "OPTIONAL")];
        assert_eq!(get(&one, &[], None), [2]);
        assert_eq!(get(&one, &[], Some(1)), [2], "nothing says what followed: the main file");
        let two = [file(1, "OLD_VERSION"), file(2, "OLD_VERSION"), file(3, "MAIN"), file(4, "MAIN"), file(5, "OPTIONAL")];
        assert_eq!(get(&two, &[(1, 2), (2, 3)], Some(1)), [3], "through the version in between");
        assert_eq!(get(&two, &[(1, 2), (2, 3)], None), [4, 3], "the user chooses");
        assert_eq!(get(&two, &[(1, 2), (2, 1)], Some(1)), [4, 3], "in circles");
        assert_eq!(get(&two, &[(1, 2)], Some(1)), [4, 3], "followed by one that is old too");
        assert_eq!(get(&[file(1, "OPTIONAL"), file(2, "ARCHIVED")], &[], None), [1]);
        assert!(get(&[], &[], None).is_empty());
    }

    #[test]
    fn extras_do_not_take_the_place_of_the_mod() {
        let page = serde_json::json!({"files": [
            {"file_id": 1, "name": "Mod", "version": "1.0", "category_name": "OLD_VERSION", "uploaded_timestamp": 10},
            {"file_id": 3, "name": "Patch", "version": "1.0", "category_name": "OPTIONAL", "uploaded_timestamp": 30},
            {"file_id": 2, "name": "Mod", "version": "2.0", "category_name": "MAIN", "uploaded_timestamp": 20},
            {"name": "broken"}
        ]});
        let got: Vec<(String, bool)> = from_page(&page, "g", 5)
            .into_iter()
            .map(|v| (format!("{} {}", v.name, v.number), matches!(v.from, From::Nexus { whole: true, .. })))
            .collect();
        assert_eq!(got, [("Patch 1.0".into(), false), ("Mod 2.0".into(), true), ("Mod 1.0".into(), true)]);
    }
}
