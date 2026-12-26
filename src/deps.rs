//! Missing dependencies. SMAPI mods declare them in manifest.json (`Dependencies`,
//! `ContentPackFor`) by UniqueID, and smapi.io says which Nexus mod each ID is. Other
//! Nexus mods list theirs on the Nexus ("requirements"). Thunderstore packages are
//! handled at install time (see thunderstore.rs).

use crate::games::{Game, Loader};
use crate::mods;
use anyhow::{Context, Result, anyhow};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Name and Nexus ID of a SMAPI UniqueID.
type IdInfo = (String, Option<u64>);

/// A dependency that is not installed.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Missing {
    /// SMAPI UniqueID (empty for Nexus requirements).
    pub unique_id: String,
    pub name: String,
    pub nexus_id: Option<u64>,
}

/// Every manifest.json under a SMAPI mod folder (packs have one per component).
fn manifests(dir: &Path, depth: u32, out: &mut Vec<serde_json::Value>) {
    let m = dir.join("manifest.json");
    if let Ok(text) = fs::read_to_string(&m)
        && let Some(v) = mods::lenient_json(&text)
    {
        out.push(v);
    }
    if depth == 0 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            manifests(&e.path(), depth - 1, out);
        }
    }
}

fn field<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    v.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
}

/// UniqueIDs a manifest needs: required `Dependencies` and `ContentPackFor`.
fn needs(man: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(id) = field(man, "ContentPackFor").and_then(|c| field(c, "UniqueID")).and_then(|v| v.as_str()) {
        out.push(id.trim().to_string());
    }
    for d in field(man, "Dependencies").and_then(|d| d.as_array()).into_iter().flatten() {
        let required = field(d, "IsRequired").and_then(|v| v.as_bool()).unwrap_or(true);
        if required && let Some(id) = field(d, "UniqueID").and_then(|v| v.as_str()) {
            out.push(id.trim().to_string());
        }
    }
    out
}

fn smapi_mod_dirs(game: &Game) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for root in [game.mods_dir(), game.disabled_dir()] {
        let Ok(rd) = fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                out.push((e.file_name().to_string_lossy().to_string(), e.path()));
            }
        }
    }
    out
}

/// SMAPI: a mod folder and one it needs.
pub fn smapi_links(game: &Game) -> Vec<(String, String)> {
    let mut owner: HashMap<String, String> = HashMap::new();
    let mut wants = Vec::new();
    for (id, dir) in smapi_mod_dirs(game) {
        let mut mans = Vec::new();
        manifests(&dir, 3, &mut mans);
        for m in &mans {
            if let Some(uid) = field(m, "UniqueID").and_then(|v| v.as_str()) {
                owner.insert(uid.trim().to_lowercase(), id.clone());
            }
            wants.extend(needs(m).into_iter().map(|n| (id.clone(), n.to_lowercase())));
        }
    }
    wants.into_iter().filter_map(|(id, n)| Some((id, owner.get(&n)?.clone()))).collect()
}

/// The mods that are installed and need another one that is: (mod, the one it needs).
pub fn links(g: &Game) -> Vec<(String, String)> {
    let mut out = match g.loader {
        Loader::Smapi => smapi_links(g),
        Loader::Files => crate::plugins::links(g).into_iter().chain(crate::reloaded::links(g)).collect(),
        _ => packages(g),
    };
    out.retain(|(a, b)| a != b);
    out
}

/// Thunderstore packages.
fn packages(g: &Game) -> Vec<(String, String)> {
    let list = mods::list(g);
    let by_name: HashMap<String, &String> = list.iter().filter_map(|m| m.ts_key.as_ref().map(|(ns, n)| (format!("{ns}-{n}").to_lowercase(), &m.id))).collect();
    let mut out = Vec::new();
    for m in &list {
        let Some(man) = mods::mod_path(g, &m.id).and_then(|p| mods::manifest(&p)) else { continue };
        for d in man["dependencies"].as_array().into_iter().flatten().filter_map(|d| d.as_str()) {
            // "Author-Name-1.0.0"
            if let Some(id) = d.rsplit_once('-').and_then(|(n, _)| by_name.get(&n.to_lowercase())) {
                out.push((m.id.clone(), id.to_string()));
            }
        }
    }
    out
}

/// What else changes when these mods go off or away.
#[derive(Debug, Default, PartialEq)]
pub struct Around {
    /// Mods that are on and need them, directly or not: they stop working.
    pub need_them: Vec<String>,
    /// Mods that only they needed.
    pub left_over: Vec<String>,
}

pub fn around(ids: &[String], links: &[(String, String)], on: impl Fn(&str) -> bool) -> Around {
    let mut going: Vec<&String> = ids.iter().collect();
    let mut i = 0;
    while i < going.len() {
        for (user, needs) in links {
            if needs == going[i] && on(user) && !going.contains(&user) {
                going.push(user);
            }
        }
        i += 1;
    }
    let need_them = going[ids.len()..].iter().map(|s| s.to_string()).collect();
    let mut left: Vec<&String> = Vec::new();
    let mut gone: Vec<&String> = ids.iter().collect();
    let mut i = 0;
    while i < gone.len() {
        for (user, needs) in links {
            if user == gone[i] && !going.contains(&needs) && !gone.contains(&needs) && links.iter().all(|(u, n)| n != needs || gone.contains(&u)) {
                gone.push(needs);
                left.push(needs);
            }
        }
        i += 1;
    }
    Around { need_them, left_over: left.into_iter().cloned().collect() }
}

/// SMAPI: mod folder → UniqueIDs it needs that no installed mod provides. A disabled
/// dependency counts as installed (turning it on is the fix, not downloading it).
pub fn smapi_missing_ids(game: &Game) -> HashMap<String, Vec<String>> {
    let dirs = smapi_mod_dirs(game);
    let mut have: HashSet<String> = HashSet::new();
    let mut wants: Vec<(String, Vec<String>)> = Vec::new();
    for (id, dir) in &dirs {
        let mut mans = Vec::new();
        manifests(dir, 3, &mut mans);
        let mut need = Vec::new();
        for m in &mans {
            if let Some(uid) = field(m, "UniqueID").and_then(|v| v.as_str()) {
                have.insert(uid.trim().to_lowercase());
            }
            need.extend(needs(m));
        }
        wants.push((id.clone(), need));
    }
    let mut out = HashMap::new();
    for (id, need) in wants {
        let mut missing: Vec<String> = need.into_iter().filter(|u| !have.contains(&u.to_lowercase())).collect();
        missing.sort();
        missing.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        if !missing.is_empty() {
            out.insert(id, missing);
        }
    }
    out
}

fn cache_file() -> PathBuf {
    crate::meta::icons_dir().with_file_name("smapi-ids.json")
}

/// Name and Nexus ID of SMAPI UniqueIDs, from smapi.io (cached on disk; IDs don't move).
pub fn resolve_smapi(ids: &[String]) -> HashMap<String, IdInfo> {
    let mut cache: HashMap<String, IdInfo> =
        fs::read_to_string(cache_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let unknown: Vec<&String> = ids.iter().filter(|i| !cache.contains_key(&i.to_lowercase())).collect();
    if !unknown.is_empty() && let Ok(found) = smapi_api(&unknown) {
        for (id, v) in found {
            cache.insert(id.to_lowercase(), v);
        }
        if let Some(dir) = cache_file().parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(cache_file(), serde_json::to_string(&cache).unwrap_or_default());
    }
    ids.iter().filter_map(|i| cache.get(&i.to_lowercase()).map(|v| (i.clone(), v.clone()))).collect()
}

fn smapi_api(ids: &[&String]) -> Result<Vec<(String, IdInfo)>> {
    let body = serde_json::json!({
        "mods": ids.iter().map(|i| serde_json::json!({"id": i})).collect::<Vec<_>>(),
        "includeExtendedMetadata": true,
        "apiVersion": "4.0.0",
        "platform": "Windows",
    });
    let v: serde_json::Value = ureq::AgentBuilder::new()
        .user_agent(concat!("lin-mods/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(std::time::Duration::from_secs(15))
        .build()
        .post("https://smapi.io/api/v4.6.0/mods")
        .send_json(body)
        .map_err(|e| anyhow!(e.to_string()))
        .context("smapi.io")?
        .into_json()?;
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_string();
            let meta = &m["metadata"];
            let name = meta["name"].as_str().map(String::from).unwrap_or_else(|| pretty_id(&id));
            Some((id, (name, meta["nexusID"].as_u64())))
        })
        .collect())
}

/// "Pathoschild.ContentPatcher" → "ContentPatcher", until smapi.io answers.
pub fn pretty_id(id: &str) -> String {
    id.rsplit('.').next().unwrap_or(id).to_string()
}

/// SMAPI: missing dependencies of every mod, with names and Nexus IDs when smapi.io knows
/// them (network: call off the UI thread).
pub fn smapi_missing(game: &Game) -> HashMap<String, Vec<Missing>> {
    if game.loader != Loader::Smapi {
        return HashMap::new();
    }
    let ids = smapi_missing_ids(game);
    let all: Vec<String> = ids.values().flatten().cloned().collect();
    let known = resolve_smapi(&all);
    ids.into_iter()
        .map(|(m, list)| {
            let list = list
                .into_iter()
                .map(|u| {
                    let (name, nexus_id) = known.get(&u).cloned().unwrap_or_else(|| (pretty_id(&u), None));
                    Missing { unique_id: u, name, nexus_id }
                })
                .collect();
            (m, list)
        })
        .collect()
}

/// Mods of the Nexus: ID and name.
pub type Needed = Vec<(u64, String)>;

/// The part of a query to the Nexus that `requirements` reads, in a mod.
pub const REQUIREMENTS: &str = "gameId modRequirements { nexusRequirements { nodes { modId modName externalRequirement gameId notes } } }";

/// Does the author say that the mod works without it? The Nexus has no field for that: pages of patches list a
/// hundred mods, "optional" only in the notes.
fn is_optional(notes: &str) -> bool {
    const SAYS: [&str; 22] = [
        "optional", "if you", "if using", "when using", "alternativ", "not required", "not needed", "not necessary", "not mandatory", "soft req", "no hard req", "recomm", "suggest", "compatib", "only for", "only if",
        "only needed", "only required", "supported", "either", "or this", "instead",
    ];
    let n = notes.trim().to_lowercase();
    // "Patch for this mod", and not "for patch 2.1" of the game.
    let patch = n.split("patch").skip(1).any(|after| !after.trim_start().starts_with(|c: char| c.is_ascii_digit()));
    patch || n.starts_with("or ") || SAYS.iter().any(|w| n.contains(w))
}

/// What a mod of the Nexus needs from the Nexus, as its page says: ID and name.
pub fn requirements(node: &serde_json::Value) -> Needed {
    let number = |v: &serde_json::Value| v.as_u64().or_else(|| v.as_str()?.parse().ok());
    let game = number(&node["gameId"]);
    let mut out = Needed::new();
    for n in node["modRequirements"]["nexusRequirements"]["nodes"].as_array().into_iter().flatten() {
        let Some(id) = number(&n["modId"]).filter(|id| *id > 0) else { continue };
        let name = n["modName"].as_str().unwrap_or("").trim().to_string();
        // The loader itself is installed differently (SMAPI has its own installer), and the app does the work of
        // Hades' Mod Importer.
        let is_loader = name.starts_with("SMAPI") || name.eq_ignore_ascii_case("BepInEx") || name.eq_ignore_ascii_case("MelonLoader") || name.starts_with("Mod Importer");
        let elsewhere = number(&n["gameId"]).zip(game).is_some_and(|(a, b)| a != b);
        let outside = n["externalRequirement"].as_bool().unwrap_or(false);
        if !(is_loader || elsewhere || outside || is_optional(n["notes"].as_str().unwrap_or("")) || out.iter().any(|(i, _)| *i == id)) {
            out.push((id, name));
        }
    }
    out
}

/// The mods of the Nexus among these.
pub fn from_nexus(installed: &[mods::Mod]) -> HashSet<u64> {
    installed.iter().filter_map(|m| m.nexus_key.as_ref().filter(|(d, _)| !crate::gamebanana::is(d)).map(|(_, id)| *id)).collect()
}

fn ask_requirements(domain: &str, ids: &[u64]) -> Result<HashMap<u64, Needed>> {
    let body = serde_json::json!({
        "query": format!("query($ids: [CompositeDomainWithIdInput!]!) {{ legacyModsByDomain(ids: $ids) {{ nodes {{ modId {REQUIREMENTS} }} }} }}"),
        "variables": {"ids": ids.iter().map(|id| serde_json::json!({"gameDomain": domain, "modId": id})).collect::<Vec<_>>()},
    });
    let v: serde_json::Value = ureq::AgentBuilder::new()
        .user_agent(concat!("lin-mods/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(30))
        .build()
        .post(&crate::nexus::graphql())
        .send_json(body)
        .map_err(|e| anyhow!(e.to_string()))
        .context("Nexus")?
        .into_json()?;
    let nodes = v["data"]["legacyModsByDomain"]["nodes"].as_array().with_context(|| format!("Nexus: {}", v["errors"][0]["message"].as_str().unwrap_or("?")))?;
    Ok(nodes.iter().filter_map(|n| Some((n["modId"].as_u64()?, requirements(n)))).collect())
}

/// What a mod of the Nexus needs and isn't installed.
pub fn nexus_missing(game: &Game, mod_id: u64) -> Result<Vec<Missing>> {
    let have = from_nexus(&mods::list(game));
    let mut all = ask_requirements(&game.nexus_domain(), &[mod_id])?;
    Ok(all.remove(&mod_id).unwrap_or_default().into_iter().filter(|(id, _)| !have.contains(id)).map(|(id, name)| Missing { unique_id: String::new(), name, nexus_id: Some(id) }).collect())
}

/// Everything that these mods need and isn't installed, also what the needed ones need: the first ones first.
pub fn all_needed(game: &Game, ids: &[u64]) -> Result<Needed> {
    let (domain, have) = (game.nexus_domain(), from_nexus(&mods::list(game)));
    in_order(ids, &have, |ids| ask_requirements(&domain, ids))
}

fn in_order(ids: &[u64], have: &HashSet<u64>, mut ask: impl FnMut(&[u64]) -> Result<HashMap<u64, Needed>>) -> Result<Needed> {
    // More than this is a page that lists something else.
    const MOST: usize = 60;
    let (mut known, mut next): (HashMap<u64, Needed>, Vec<u64>) = (HashMap::new(), ids.to_vec());
    while !next.is_empty() && known.len() < MOST {
        let got = ask(&next)?;
        for id in std::mem::take(&mut next) {
            known.insert(id, got.get(&id).cloned().unwrap_or_default());
        }
        for (id, _) in got.into_values().flatten() {
            if !known.contains_key(&id) && !have.contains(&id) && !next.contains(&id) {
                next.push(id);
            }
        }
    }
    fn visit(id: u64, name: Option<&str>, known: &HashMap<u64, Needed>, seen: &mut HashSet<u64>, out: &mut Needed) {
        if !seen.insert(id) {
            return;
        }
        for (need, n) in known.get(&id).into_iter().flatten() {
            visit(*need, Some(n), known, seen, out);
        }
        out.extend(name.map(|n| (id, n.to_string())));
    }
    let (mut seen, mut out) = (have.clone(), Vec::new());
    for id in ids {
        // One that is asked for can also be needed by another, and comes by itself.
        seen.remove(id);
        visit(*id, None, &known, &mut seen, &mut out);
    }
    out.retain(|(id, _)| !ids.contains(id));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_needs_what_goes() {
        let l = |a: &str, b: &str| (a.to_string(), b.to_string());
        let links = [l("Farm", "Patcher"), l("Portraits", "Patcher"), l("Farm", "Core"), l("Core", "Base"), l("Extra", "Farm"), l("Off", "Core")];
        let at = |ids: &[&str]| around(&ids.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &links, |id| id != "Off");
        assert_eq!(at(&["Core"]), Around { need_them: vec!["Farm".into(), "Extra".into()], left_over: vec!["Base".into()] });
        // "Off" still wants Core; Portraits still wants Patcher.
        assert_eq!(at(&["Farm"]), Around { need_them: vec!["Extra".into()], left_over: vec![] });
        assert_eq!(at(&["Farm", "Off"]).left_over, ["Core", "Base"]);
        assert_eq!(at(&["Alone"]), Around::default());
        // Two that need each other.
        let both = [l("A", "B"), l("B", "A")];
        assert_eq!(around(&["A".to_string()], &both, |_| true), Around { need_them: vec!["B".into()], left_over: vec![] });
    }

    #[test]
    fn tells_needed_from_optional() {
        for yes in ["Optional patch for this mod", "Patch for this lovely mod", "Not required for VR", "or Nemesis", "Necessary if you want the MCM", "Soft Req - for the rig", "Not mandatory but recommanded"] {
            assert!(is_optional(yes), "{yes}");
        }
        for no in ["", "Hard requirement", "100% required", "for v4.1+", "For patch 2.1 of the game", "Required for the mod to work"] {
            assert!(!is_optional(no), "{no}");
        }
        let node = serde_json::json!({"gameId": 1704, "modRequirements": {"nexusRequirements": {"nodes": [
            {"modId": "32444", "modName": "Address Library", "externalRequirement": false, "gameId": "1704", "notes": ""},
            {"modId": "32444", "modName": "Address Library", "externalRequirement": false, "gameId": "1704", "notes": "again"},
            {"modId": "0", "modName": "Visual C++", "externalRequirement": true, "gameId": "0", "notes": ""},
            {"modId": "5", "modName": "Of another game", "externalRequirement": false, "gameId": "110", "notes": null},
            {"modId": "6", "modName": "SMAPI - Stardew Modding API", "externalRequirement": false, "gameId": "1704", "notes": null},
            {"modId": "7", "modName": "Beavers", "externalRequirement": false, "gameId": "1704", "notes": "For Patch"}]}}});
        assert_eq!(requirements(&node), [(32444, "Address Library".to_string())]);
        assert!(requirements(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn what_is_needed_comes_first() {
        let web: HashMap<u64, Needed> = [(1, vec![2, 3]), (2, vec![3, 9]), (3, vec![4]), (4, vec![2]), (5, vec![1])].into_iter().map(|(id, n)| (id, n.into_iter().map(|i| (i, format!("m{i}"))).collect())).collect();
        let mut asked = 0;
        let mut at = |ids: &[u64], have: &[u64]| {
            let all = in_order(ids, &have.iter().copied().collect(), |ask| {
                asked += 1;
                Ok(ask.iter().filter_map(|i| Some((*i, web.get(i)?.clone()))).collect())
            });
            all.unwrap().into_iter().map(|(i, _)| i).collect::<Vec<_>>()
        };
        // 2, 3 and 4 need each other.
        assert_eq!(at(&[1], &[9]), [4, 3, 2]);
        assert!(at(&[1], &[2, 3]).is_empty());
        assert_eq!(at(&[5, 1], &[2, 4]), [3]);
        assert!(asked <= 6);
    }

    #[test]
    fn reads_what_a_manifest_needs() {
        let man = mods::lenient_json(
            r#"{ "UniqueID": "a.b", "ContentPackFor": { "UniqueID": "Pathoschild.ContentPatcher" },
                 "Dependencies": [ { "UniqueID": "spacechase0.SpaceCore" }, { "UniqueID": "x.optional", "IsRequired": false } ] }"#,
        )
        .unwrap();
        assert_eq!(needs(&man), ["Pathoschild.ContentPatcher", "spacechase0.SpaceCore"]);
        assert_eq!(pretty_id("Pathoschild.ContentPatcher"), "ContentPatcher");
    }
}
