//! Nexus Mods: nxm:// links, API key and download.

use crate::records::NexusSource;
use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

const API: &str = "https://api.nexusmods.com/v1";

/// Test builds can point to a server of their own.
fn api() -> String {
    std::env::var("LINMODS_NEXUS_API").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| API.into())
}
const KEYRING_SERVICE: &str = "lin-mods";
const KEYRING_USER: &str = "nexus-api-key";
pub const API_KEYS_PAGE: &str = "https://www.nexusmods.com/settings/api-keys";

/// `nxm://<domain>/mods/<mod>/files/<file>?key=..&expires=..`. A free account can only
/// download with the one-time key in the link ("Mod Manager Download").
#[derive(Debug, Clone)]
pub struct NxmLink {
    pub domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub key: Option<String>,
    pub expires: Option<String>,
}

impl NxmLink {
    pub fn parse(url: &str) -> Result<Self> {
        let rest = url
            .strip_prefix("nxm://")
            .ok_or_else(|| anyhow!("{}", tr!("not an nxm:// link", "não é um link nxm://")))?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        let [domain, "mods", mod_id, "files", file_id] = parts.as_slice() else {
            bail!("{}", tr!("unknown nxm:// link format", "link nxm:// em formato desconhecido"));
        };
        let mut key = None;
        let mut expires = None;
        for kv in query.split('&') {
            match kv.split_once('=') {
                Some(("key", v)) => key = Some(v.to_string()),
                Some(("expires", v)) => expires = Some(v.to_string()),
                _ => {}
            }
        }
        // Everything here goes into API URLs: only plain URL-safe values, so a crafted
        // link can't add query parameters or walk the path ("..").
        let safe = |v: &str| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !safe(domain) || !domain.chars().any(|c| c.is_ascii_alphanumeric()) {
            bail!("{}", tr!("invalid game in the nxm:// link", "jogo inválido no link nxm://"));
        }
        if key.as_deref().is_some_and(|k| !safe(k)) || expires.as_deref().is_some_and(|e| !e.chars().all(|c| c.is_ascii_digit())) {
            bail!("{}", tr!("invalid key in the nxm:// link", "chave inválida no link nxm://"));
        }
        Ok(NxmLink {
            domain: domain.to_lowercase(),
            mod_id: mod_id.parse().context(tr!("invalid mod ID", "ID do mod inválido"))?,
            file_id: file_id.parse().context(tr!("invalid file ID", "ID do arquivo inválido"))?,
            key,
            expires,
        })
    }

    /// Is its one-time key past its time?
    pub fn expired(&self) -> bool {
        self.expires.as_ref().and_then(|e| e.parse::<u64>().ok()).is_some_and(|e| e < crate::records::now())
    }

    /// Version without the one-time key, for the log.
    pub fn redacted(&self) -> String {
        format!("nxm://{}/mods/{}/files/{}", self.domain, self.mod_id, self.file_id)
    }
}

// ---- API key ----------------------------------------------------------------

fn key_file() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::steam::home().join(".config"))
        .join("lin-mods/nexus-key")
}

fn entry() -> Option<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).ok()
}

/// The key saved under the app's old name moves to the new one.
pub fn adopt_old_key(old_service: &str) {
    if let Ok(e) = keyring::Entry::new(old_service, KEYRING_USER)
        && let Ok(key) = e.get_password()
        && save_key(&key).is_ok()
    {
        let _ = e.delete_credential();
    }
}

/// Saved key: first the system keyring, then the fallback file.
pub fn load_key() -> Option<String> {
    if let Some(k) = entry().and_then(|e| e.get_password().ok()) {
        return Some(k);
    }
    fs::read_to_string(key_file()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Saves to the keyring (Secret Service: KWallet, GNOME Keyring...). Without a working
/// keyring, falls back to a file only the user can read. Returns where it went.
pub fn save_key(key: &str) -> Result<String> {
    let key = key.trim();
    if let Some(e) = entry()
        && e.set_password(key).is_ok() && e.get_password().ok().as_deref() == Some(key) {
        let _ = fs::remove_file(key_file());
        return Ok(tr!("in the system keyring", "no chaveiro do sistema"));
    }
    use std::os::unix::fs::OpenOptionsExt;
    let p = key_file();
    fs::create_dir_all(p.parent().unwrap())?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&p)?;
    // `mode` only applies when the file is created; an older file keeps its permissions.
    use std::os::unix::fs::PermissionsExt;
    f.set_permissions(fs::Permissions::from_mode(0o600))?;
    f.write_all(key.as_bytes())?;
    Ok(tr!("in {} (system keyring unavailable)", "em {} (chaveiro do sistema indisponível)", p.display()))
}

pub fn clear_key() {
    if let Some(e) = entry() {
        let _ = e.delete_credential();
    }
    let _ = fs::remove_file(key_file());
}

// ---- API --------------------------------------------------------------------

fn get_json(path_and_query: &str, key: &str) -> Result<serde_json::Value> {
    get(&format!("{}{path_and_query}", api()), key)
}

fn get(url: &str, key: &str) -> Result<serde_json::Value> {
    match crate::fetch::agent()
        .get(url)
        .set("apikey", key)
        .set("Application-Name", "lin-mods")
        .set("Application-Version", env!("CARGO_PKG_VERSION"))
        .call()
    {
        Ok(r) => Ok(r.into_json()?),
        Err(ureq::Error::Status(401, _)) => bail!("{}", tr!("the Nexus rejected the API key", "chave da API recusada pelo Nexus")),
        Err(ureq::Error::Status(403, _)) => {
            bail!("{}", tr!("the Nexus refused the download (the website link only lasts a few minutes; click it again)", "o Nexus negou o download (o link do site vale poucos minutos; clique de novo)"))
        }
        Err(ureq::Error::Status(404, _)) => bail!("{}", tr!("mod or file not found on the Nexus", "mod ou arquivo não encontrado no Nexus")),
        Err(ureq::Error::Status(429, _)) => bail!("{}", tr!("Nexus request limit reached; try again later", "limite de pedidos do Nexus atingido; tente mais tarde")),
        Err(e) => Err(anyhow!(redact(&e.to_string())).context(tr!("couldn't reach the Nexus", "falha ao falar com o Nexus"))),
    }
}

/// ureq errors include the URL, and the download URLs carry the one-time key and signed
/// tokens: drop every query string before the message reaches the screen or the log.
pub fn redact(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len());
    let mut in_query = false;
    for c in msg.chars() {
        if c == '?' {
            in_query = true;
            out.push_str("?…");
        } else if in_query && (c.is_whitespace() || c == ')' || c == '"' || c == '\'' || c == ',' || c == ':') {
            in_query = false;
        }
        if !in_query {
            out.push(c);
        }
    }
    out
}

/// Validates the key: returns the user name and whether it is premium.
pub fn validate(key: &str) -> Result<(String, bool)> {
    let v = get_json("/users/validate.json", key)?;
    let name = v["name"].as_str().unwrap_or("?").to_string();
    let premium = v["is_premium"].as_bool().unwrap_or(false);
    Ok((name, premium))
}

/// One of the site's own queries, which need no key.
fn ask(query: &str, variables: serde_json::Value) -> Result<serde_json::Value> {
    let body = serde_json::json!({"query": query, "variables": variables});
    let r = crate::loaders::agent().post(&graphql()).timeout(std::time::Duration::from_secs(30)).send_json(body);
    let mut v: serde_json::Value = r.map_err(|e| anyhow!("{e}")).context(tr!("couldn't reach the Nexus", "falha ao falar com o Nexus"))?.into_json()?;
    if let Some(e) = v["errors"][0]["message"].as_str() {
        bail!("Nexus: {e}");
    }
    Ok(v["data"].take())
}

/// Asks the Nexus again about the mods whose information is old (`all`: about every one), by
/// `meta::info_key`: version, picture and, for a mod whose file is known, the files of its page. Many at once.
/// What the site hides is left out.
pub fn refresh_info(info: &mut std::collections::HashMap<String, crate::meta::NexusInfo>, mods: &[crate::mods::Mod], all: bool) -> Result<()> {
    use crate::meta::{self, NexusInfo, PageFile};
    // Domain and ID → the files that are installed of it.
    let mut old = std::collections::BTreeMap::<(String, u64), Vec<u64>>::new();
    for m in mods {
        let Some((d, id)) = m.nexus_key.clone() else { continue };
        let file = m.nexus.as_ref().map(|n| n.file_id);
        let known = info.get(&meta::info_key(&d, id)).is_some_and(|i| meta::is_fresh(i) && file.is_none_or(|f| i.has_file(f)));
        if all || !known {
            old.entry((d, id)).or_default().extend(file);
        }
    }
    let old: Vec<_> = old.into_iter().collect();
    for some in old.chunks(50) {
        let ids: Vec<_> = some.iter().map(|((d, id), _)| serde_json::json!({"gameDomain": d, "modId": id})).collect();
        let v = ask(
            "query($ids: [CompositeDomainWithIdInput!]!, $count: Int) { legacyModsByDomain(ids: $ids, count: $count) { nodes { modId gameId version pictureUrl thumbnailUrl game { domainName } } } }",
            serde_json::json!({"ids": ids, "count": some.len()}),
        )?;
        let mut files = String::new();
        let mut keys = Vec::new();
        for n in v["legacyModsByDomain"]["nodes"].as_array().into_iter().flatten() {
            let s = |k: &str| n[k].as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            let (Some(id), Some(domain)) = (n["modId"].as_u64(), n["game"]["domainName"].as_str()) else { continue };
            let Some(((d, _), have)) = some.iter().find(|((d, i), _)| *i == id && d.eq_ignore_ascii_case(domain)) else { continue };
            let key = meta::info_key(d, id);
            if let Some(game) = n["gameId"].as_u64().filter(|_| !have.is_empty()) {
                files += &format!(" m{}: modFiles(modId: {id}, gameId: {game}) {{ fileId groupId date version category }}", keys.len());
                keys.push(key.clone());
            }
            info.insert(key, NexusInfo { version: s("version"), picture: s("thumbnailUrl").or(s("pictureUrl")), fetched: crate::records::now(), files: Vec::new() });
        }
        if keys.is_empty() {
            continue;
        }
        // Without the files, the number on the page is what there is to go by.
        let v = ask(&format!("{{{files} }}"), serde_json::json!({})).inspect_err(|e| crate::log::line(&format!("files of the mods: {e:#}"))).unwrap_or_default();
        for (i, key) in keys.iter().enumerate() {
            let Some(info) = info.get_mut(key) else { continue };
            let list = v[format!("m{i}")].as_array().into_iter().flatten();
            info.files = list
                .filter_map(|f| {
                    let kind = f["category"].as_str().unwrap_or_default();
                    Some(PageFile {
                        id: f["fileId"].as_u64()?,
                        group: f["groupId"].as_u64().unwrap_or(0),
                        date: f["date"].as_u64().unwrap_or(0),
                        version: f["version"].as_str().unwrap_or_default().trim().into(),
                        old: matches!(kind, "" | "OLD_VERSION" | "ARCHIVED" | "REMOVED" | "DELETED"),
                        main: kind == "MAIN",
                    })
                })
                .collect();
        }
    }
    Ok(())
}

/// What the author wrote about each file that came after this one, in the same line of files.
pub fn changes(domain: &str, mod_id: u64, file_id: u64) -> Result<Vec<String>> {
    let ids = serde_json::json!([{"gameDomain": domain, "modId": mod_id}]);
    let v = ask("query($ids: [CompositeDomainWithIdInput!]!) { legacyModsByDomain(ids: $ids) { nodes { gameId } } }", serde_json::json!({"ids": ids}))?;
    let game = v["legacyModsByDomain"]["nodes"][0]["gameId"].as_u64().context("Nexus: no such mod")?;
    let v = ask(&format!("{{ modFiles(modId: {mod_id}, gameId: {game}) {{ fileId groupId date version category changelogText }} }}"), serde_json::json!({}))?;
    Ok(changes_of(&v["modFiles"], file_id))
}

fn changes_of(files: &serde_json::Value, file_id: u64) -> Vec<String> {
    let mut all: Vec<&serde_json::Value> = files.as_array().into_iter().flatten().collect();
    all.sort_by_key(|f| std::cmp::Reverse(f["date"].as_u64()));
    let Some(mine) = all.iter().find(|f| f["fileId"].as_u64() == Some(file_id)).copied() else { return Vec::new() };
    let group = |f: &serde_json::Value| f["groupId"].as_u64().filter(|g| *g != 0);
    let same = |f: &&&serde_json::Value| group(f).is_some() && group(f) == group(mine) || group(mine).is_none() && f["category"] == "MAIN";
    let mut out = Vec::new();
    for f in all.iter().take_while(|f| f["fileId"].as_u64() != Some(file_id)).filter(same) {
        let lines: Vec<&str> = f["changelogText"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).map(str::trim).filter(|l| !l.is_empty()).collect();
        if !lines.is_empty() {
            out.push(f["version"].as_str().unwrap_or("?").to_string());
            out.extend(lines.iter().map(|l| format!("• {l}")));
        }
    }
    out
}

pub fn mod_page(domain: &str, mod_id: u64) -> String {
    if crate::gamebanana::is(domain) {
        return crate::gamebanana::page(mod_id);
    }
    format!("https://www.nexusmods.com/{domain}/mods/{mod_id}?tab=files")
}

/// The mod that an address of the site is about, and the file when it says one.
pub fn page_of(url: &str) -> Option<(String, u64, Option<u64>)> {
    let rest = url.split_once("://")?.1.split_once('/')?.1;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.split('#').next()?;
    let parts: Vec<&str> = path.strip_prefix("games/").unwrap_or(path).split('/').collect();
    let [domain, "mods", id, ..] = parts.as_slice() else { return None };
    let file = query.split(['&', '#']).find_map(|kv| kv.strip_prefix("file_id=")?.parse().ok());
    // The same rules as in the links.
    let l = NxmLink::parse(&format!("nxm://{domain}/mods/{id}/files/{}", file.unwrap_or(0))).ok()?;
    Some((l.domain, l.mod_id, file))
}

/// Which file of a mod's page (`list`: as from `files`) a downloaded one is. `on_page`: the one its page was about.
pub fn which_file(list: &serde_json::Value, name: &str, size: u64, on_page: Option<u64>) -> Option<u64> {
    // Sites and browsers write spaces and signs in their own ways.
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let all = || list["files"].as_array().into_iter().flatten();
    let id = |f: &serde_json::Value| f["file_id"].as_u64();
    let same: Vec<u64> = all().filter(|f| f["file_name"].as_str().is_some_and(|n| plain(n) == plain(name))).filter_map(id).collect();
    on_page
        .filter(|p| same.contains(p))
        .or(same.last().copied())
        .or_else(|| on_page.filter(|p| all().any(|f| id(f) == Some(*p) && f["size_in_bytes"].as_u64() == Some(size))))
}

/// Is `remote` newer than `local`? Compares number by number ("1.10" > "1.9");
/// when that isn't possible, any difference counts.
pub fn is_newer(remote: &str, local: &str) -> bool {
    let norm = |s: &str| s.trim().trim_start_matches(['v', 'V']).to_string();
    let (r, l) = (norm(remote), norm(local));
    if r == l {
        return false;
    }
    let nums = |s: &str| -> Option<Vec<u64>> {
        let mut v: Vec<u64> = s.split(['.', '-', '_']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
        while v.len() > 1 && v.last() == Some(&0) {
            v.pop();
        }
        Some(v)
    };
    match (nums(&r), nums(&l)) {
        (Some(a), Some(b)) => a > b,
        _ => true,
    }
}

pub struct Downloaded {
    pub path: PathBuf,
    pub mod_name: String,
    pub source: NexusSource,
}

/// What the site says about the file of a link.
pub struct FileInfo {
    pub mod_name: String,
    /// Only the name, never a path from outside.
    pub file_name: String,
    pub size: Option<u64>,
    pub source: NexusSource,
}

pub fn file_info(link: &NxmLink, key: &str) -> Result<FileInfo> {
    let (d, m, f) = (&link.domain, link.mod_id, link.file_id);
    let mod_info = get_json(&format!("/games/{d}/mods/{m}.json"), key)?;
    let file = get_json(&format!("/games/{d}/mods/{m}/files/{f}.json"), key)?;
    let file_name = file["file_name"]
        .as_str()
        .and_then(|n| std::path::Path::new(n).file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{m}-{f}.zip"));
    Ok(FileInfo {
        mod_name: mod_info["name"].as_str().unwrap_or(&file_name).to_string(),
        file_name,
        size: file["size_in_bytes"].as_u64().filter(|n| *n > 0),
        source: NexusSource {
            domain: d.clone(),
            mod_id: m,
            file_id: f,
            version: file["version"].as_str().or(mod_info["version"].as_str()).map(String::from),
        },
    })
}

/// The files of a mod's page, as the site lists them.
pub fn files(domain: &str, mod_id: u64, key: &str) -> Result<serde_json::Value> {
    get_json(&format!("/games/{domain}/mods/{mod_id}/files.json"), key)
}

/// The address of the site's queries, which need no key.
pub fn graphql() -> String {
    let own = std::env::var("LINMODS_NEXUS_API").ok().filter(|_| cfg!(debug_assertions));
    own.map_or("https://api.nexusmods.com/v2/graphql".into(), |s| format!("{s}/graphql"))
}

/// Where to download a collection's archive from, given the path the site's list has. It has a
/// key: never log it.
pub fn collection_address(path: &str, key: &str) -> Result<String> {
    if !path.starts_with("/v2/collections/") || !path.chars().all(|c| c.is_ascii_alphanumeric() || "/_-".contains(c)) {
        bail!("{}", tr!("the Nexus returned no download link", "o Nexus não devolveu link de download"));
    }
    let base = api();
    let v = get(&format!("{}{path}", base.strip_suffix("/v1").unwrap_or(&base)), key)?;
    let first = v["download_links"].as_array().or(v.as_array()).and_then(|a| a.first());
    first.and_then(|l| l["URI"].as_str()).map(String::from).ok_or_else(|| anyhow!("{}", tr!("the Nexus returned no download link", "o Nexus não devolveu link de download")))
}

/// Address to download the link's file from. It has a key: never log it.
pub fn address(link: &NxmLink, key: &str) -> Result<String> {
    let mut q = String::new();
    if let (Some(k), Some(e)) = (&link.key, &link.expires) {
        q = format!("?key={k}&expires={e}");
    }
    let links = get_json(&format!("/games/{}/mods/{}/files/{}/download_link.json{q}", link.domain, link.mod_id, link.file_id), key)?;
    links
        .as_array()
        .and_then(|a| a.first())
        .and_then(|l| l["URI"].as_str())
        .map(String::from)
        .ok_or_else(|| anyhow!("{}", tr!("the Nexus returned no download link", "o Nexus não devolveu link de download")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_of_the_files_that_came_after() {
        let f = |id: u64, group: u64, date: u64, text: &[&str]| serde_json::json!({"fileId": id, "groupId": group, "date": date, "version": format!("{id}.0"), "category": "MAIN", "changelogText": text});
        let files = serde_json::json!([f(1, 7, 10, &["first"]), f(2, 7, 20, &["two", " "]), f(3, 9, 25, &["another file"]), f(4, 7, 30, &["four"]), f(5, 7, 40, &[])]);
        assert_eq!(changes_of(&files, 1), ["4.0", "• four", "2.0", "• two"]);
        assert!(changes_of(&files, 4).is_empty() && changes_of(&files, 99).is_empty());
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("1.10", "1.9"));
        assert!(is_newer("v2.0.1", "2.0"));
        assert!(!is_newer("1.0.0", "1.0"));
        assert!(!is_newer("1.2", "1.3"));
        assert!(is_newer("1.2b", "1.2a"));
    }

    #[test]
    fn parses_nxm_link() {
        let l = NxmLink::parse("nxm://SlimeRancher2/mods/191/files/1234?key=abc&expires=999&user_id=5").unwrap();
        assert_eq!(l.domain, "slimerancher2");
        assert_eq!((l.mod_id, l.file_id), (191, 1234));
        assert_eq!(l.key.as_deref(), Some("abc"));
        assert_eq!(l.expires.as_deref(), Some("999"));
        assert!(!l.redacted().contains("abc"));
        assert!(NxmLink::parse("nxm://x/collections/abc").is_err());
        assert!(NxmLink::parse("https://x").is_err());
        assert!(NxmLink::parse("nxm://../mods/1/files/2").is_err());
        assert!(NxmLink::parse("nxm://x/mods/1/files/2?key=a%26b&expires=1").is_err());
        assert!(NxmLink::parse("nxm://x/mods/1/files/2?key=abc&expires=1x").is_err());
        assert!(NxmLink::parse("nxm://stardewvalley/mods/1/files/2").is_ok());
    }

    #[test]
    fn knows_a_file_that_was_downloaded_by_hand() {
        let of = |u: &str| page_of(u);
        let rdr = |f| Some(("reddeadredemption2".to_string(), 1472, f));
        assert_eq!(of("https://www.nexusmods.com/reddeadredemption2/mods/1472?tab=files&file_id=16307&nmm=1"), rdr(Some(16307)));
        assert_eq!(of("https://www.nexusmods.com/games/reddeadredemption2/mods/1472?tab=files#top"), rdr(None));
        for bad in ["https://www.nexusmods.com/", "https://www.nexusmods.com/x/mods/../1", "https://www.nexusmods.com/x/mods/y", "about:blank", ""] {
            assert_eq!(of(bad), None, "{bad}");
        }
        let list = serde_json::json!({"files": [
            {"file_id": 1, "file_name": "Hook V2-10-1-0.zip", "size_in_bytes": 5},
            {"file_id": 2, "file_name": "Hook V2-10-1-1.zip", "size_in_bytes": 6},
            {"file_id": 3, "file_name": "Hook V2-10-1-1.zip", "size_in_bytes": 7},
        ]});
        assert_eq!(which_file(&list, "Hook_V2-10-1-0.zip", 5, None), Some(1));
        assert_eq!(which_file(&list, "Hook V2-10-1-0.zip", 5, Some(3)), Some(1), "the name says more than the page");
        assert_eq!(which_file(&list, "Hook V2-10-1-1.zip", 6, Some(2)), Some(2));
        assert_eq!(which_file(&list, "other.zip", 7, Some(3)), Some(3));
        assert_eq!(which_file(&list, "other.zip", 8, Some(3)), None);
    }

    #[test]
    fn errors_never_show_the_query() {
        let m = redact("https://api.nexusmods.com/v1/games/x/mods/1/files/2/download_link.json?key=SECRET&expires=9: Connection failed");
        assert!(!m.contains("SECRET") && m.ends_with(": Connection failed"), "{m}");
        assert_eq!(redact("no url here"), "no url here");
    }
}
