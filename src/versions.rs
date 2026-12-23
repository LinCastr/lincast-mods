//! Every version of a mod that can be installed: what its page has, and the files kept from
//! earlier downloads.

use crate::downloads;
use crate::games::Game;
use crate::mods::Mod;
use crate::records::NexusSource;
use crate::thunderstore::PackageRef;
use crate::{browse, nexus, thunderstore};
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

#[cfg(test)]
mod tests {
    use super::*;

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
