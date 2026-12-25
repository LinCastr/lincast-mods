//! Thunderstore packages (the r2modman site): find a package, resolve its dependencies,
//! download and install them. The loader itself (BepInExPack) is left to the loader
//! installer, so packs are skipped as dependencies.

use crate::games::{Game, Loader};
use crate::records::Record;
use crate::steam::SteamGame;
use anyhow::{Context, Result, anyhow, bail};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

/// Test builds can point to a server of their own.
pub fn site() -> String {
    std::env::var("LINMODS_THUNDERSTORE").ok().filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| "https://thunderstore.io".into())
}

/// A package as the user names it: `Namespace-Name`, `Namespace-Name-1.2.3`, a
/// thunderstore.io page or an r2modman `ror2mm://` link.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PackageRef {
    pub namespace: String,
    pub name: String,
    pub version: Option<String>,
}

/// One version of a package, from the API.
#[derive(Debug, Clone)]
pub struct Package {
    pub namespace: String,
    pub name: String,
    pub version: String,
    pub download_url: String,
    pub dependencies: Vec<String>,
}

impl Package {
    /// Folder name r2modman uses (`BepInEx/plugins/<Namespace-Name>`), which the mod list
    /// also reads.
    pub fn folder(&self) -> String {
        format!("{}-{}", self.namespace, self.name)
    }

    pub fn display_name(&self) -> String {
        self.name.replace('_', " ")
    }
}

fn plain(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn version_ok(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

impl PackageRef {
    pub fn parse(input: &str) -> Result<Self> {
        let s = input.trim();
        let bad = || anyhow!("{}", tr!("not a Thunderstore package: {s}", "não é um pacote da Thunderstore: {s}"));
        let parts: Vec<&str> = if let Some(rest) = s.strip_prefix("ror2mm://v1/install/") {
            // ror2mm://v1/install/thunderstore.io/<ns>/<name>/<version>/
            let p: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
            match p.as_slice() {
                [_host, ns, name, ver] => vec![ns, name, ver],
                _ => return Err(bad()),
            }
        } else if let Some(rest) = s.strip_prefix("https://thunderstore.io/").or_else(|| s.strip_prefix("thunderstore.io/")) {
            let p: Vec<&str> = rest.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').split('/').collect();
            match p.as_slice() {
                ["c", _, "p", ns, name] | ["package", ns, name] => vec![ns, name],
                ["c", _, "p", ns, name, "v", ver] => vec![ns, name, ver],
                _ => return Err(bad()),
            }
        } else {
            // Namespace-Name[-1.2.3]; names may not contain '-', so split from the left.
            let p: Vec<&str> = s.splitn(3, '-').collect();
            if p.len() < 2 {
                return Err(bad());
            }
            p
        };
        let (ns, name) = (parts[0], parts[1]);
        let version = parts.get(2).map(|v| v.to_string());
        if !plain(ns) || !plain(name) || version.as_deref().is_some_and(|v| !version_ok(v)) {
            return Err(bad());
        }
        Ok(PackageRef { namespace: ns.into(), name: name.into(), version })
    }

    /// With the version, when the name came with one: `parse` reads it back.
    pub fn versioned(&self) -> String {
        match &self.version {
            Some(v) => format!("{}-{v}", self.full_name()),
            None => self.full_name(),
        }
    }

    pub fn full_name(&self) -> String {
        format!("{}-{}", self.namespace, self.name)
    }
}

/// The loader packs (BepInExPack, BepInExPack_<Game>, MelonLoader) are installed by the
/// loader installer, not as mods.
pub fn is_loader_pack(r: &PackageRef) -> bool {
    r.name.starts_with("BepInExPack") || r.name.eq_ignore_ascii_case("MelonLoader") || r.full_name() == "BepInEx-BepInEx"
}

fn get(url: &str) -> Result<serde_json::Value> {
    match crate::fetch::agent().get(url).call() {
        Ok(r) => Ok(r.into_json()?),
        Err(ureq::Error::Status(404, _)) => bail!("{}", tr!("package not found on Thunderstore", "pacote não encontrado na Thunderstore")),
        Err(e) => Err(anyhow!(e).context(tr!("couldn't reach Thunderstore", "falha ao falar com a Thunderstore"))),
    }
}

fn package_from(v: &serde_json::Value) -> Result<Package> {
    let s = |k: &str| v[k].as_str().map(String::from).ok_or_else(|| anyhow!("Thunderstore: missing {k}"));
    Ok(Package {
        namespace: s("namespace")?,
        name: s("name")?,
        version: s("version_number")?,
        download_url: s("download_url")?,
        dependencies: v["dependencies"].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(String::from)).collect(),
    })
}

/// The requested version, or the latest one.
pub fn fetch(r: &PackageRef) -> Result<Package> {
    let (ns, name) = (&r.namespace, &r.name);
    match &r.version {
        Some(v) => package_from(&get(&format!("{}/api/experimental/package/{ns}/{name}/{v}/", site()))?),
        None => package_from(&get(&format!("{}/api/experimental/package/{ns}/{name}/", site()))?["latest"]),
    }
}

/// The package and every dependency, dependencies first, without loader packs. Each
/// dependency comes in its latest version (the version in the list is a minimum).
pub fn resolve(root: &PackageRef) -> Result<Vec<Package>> {
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    visit(root, &mut seen, &mut order, 0)?;
    Ok(order)
}

fn visit(r: &PackageRef, seen: &mut HashSet<String>, order: &mut Vec<Package>, depth: u32) -> Result<()> {
    if depth > 20 || !seen.insert(r.full_name().to_lowercase()) || is_loader_pack(r) {
        return Ok(());
    }
    let pkg = fetch(r).with_context(|| r.full_name())?;
    for d in &pkg.dependencies {
        if let Ok(mut dep) = PackageRef::parse(d) {
            dep.version = None;
            visit(&dep, seen, order, depth + 1)?;
        }
    }
    order.push(pkg);
    Ok(())
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::steam::home().join(".cache"))
        .join("lin-mods/thunderstore")
}

/// Downloads the package zip (cached: a version never changes).
pub fn download(p: &Package, mut progress: impl FnMut(u64, u64)) -> Result<PathBuf> {
    if !p.download_url.starts_with("https://thunderstore.io/") {
        bail!("Thunderstore: unexpected download address");
    }
    let dir = cache_dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}-{}.zip", p.folder(), p.version));
    if path.is_file() {
        return Ok(path);
    }
    crate::fetch::file(&p.download_url, &path, &Default::default(), &|| true, &mut progress)?;
    Ok(path)
}

/// Thunderstore's game list (the one r2modman uses), cached for a day: maps Steam AppIDs
/// to communities ("peak", "riskofrain2"...).
pub fn schema() -> Option<serde_json::Value> {
    let p = cache_dir().join("schema.json");
    let fresh = fs::metadata(&p)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 24 * 3600));
    if !fresh && let Ok(v) = get(&format!("{}/api/experimental/schema/dev/latest/", site())) {
        let _ = fs::create_dir_all(cache_dir());
        let _ = fs::write(&p, v.to_string());
        return Some(v);
    }
    serde_json::from_str(&fs::read_to_string(p).ok()?).ok()
}

/// Community from the cached game list only (never touches the network): for the UI.
pub fn community_cached(game: &SteamGame) -> Option<String> {
    let v = serde_json::from_str(&fs::read_to_string(cache_dir().join("schema.json")).ok()?).ok()?;
    community_in(&v, game)
}

pub fn package_page(community: &str, namespace: &str, name: &str) -> String {
    format!("https://thunderstore.io/c/{community}/p/{namespace}/{name}/")
}

pub fn latest(namespace: &str, name: &str) -> Result<String> {
    Ok(fetch(&PackageRef { namespace: namespace.into(), name: name.into(), version: None })?.version)
}

/// CHANGELOG.md of a version. `None`: it has none.
pub fn changelog(namespace: &str, name: &str, version: &str) -> Result<Option<String>> {
    match crate::fetch::agent().get(&format!("{}/api/experimental/package/{namespace}/{name}/{version}/changelog/", site())).call() {
        Ok(r) => Ok(r.into_json::<serde_json::Value>()?["markdown"].as_str().map(String::from)),
        Err(ureq::Error::Status(404, _)) => Ok(None),
        Err(e) => Err(anyhow::anyhow!("{e}")).context(tr!("couldn't reach Thunderstore", "falha ao falar com a Thunderstore")),
    }
}

/// Thunderstore community of a game, if it has one.
pub fn community_for(game: &SteamGame) -> Option<String> {
    community_in(&schema()?, game)
}

fn community_in(schema: &serde_json::Value, game: &SteamGame) -> Option<String> {
    let id = game.appid.to_string();
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let name = plain(&game.name);
    schema["games"].as_object()?.iter().find_map(|(key, g)| {
        // Games of other launchers go by name.
        let same_name = game.other.is_some() && g["meta"]["displayName"].as_str().is_some_and(|n| plain(n) == name);
        let on_steam = game.other.is_none() && g["distributions"]
            .as_array()?
            .iter()
            .any(|d| d["platform"] == "steam" && d["identifier"].as_str() == Some(id.as_str()));
        if !on_steam && !same_name {
            return None;
        }
        // The community is in the package index URL: .../c/<community>/api/...
        let from_index = g["r2modman"][0]["packageIndex"]
            .as_str()
            .and_then(|u| u.split("/c/").nth(1))
            .and_then(|r| r.split('/').next())
            .map(String::from);
        Some(from_index.unwrap_or_else(|| key.clone()))
    })
}

/// Does the package belong to this community? The site only serves the package page
/// under its own community.
pub fn in_community(community: &str, r: &PackageRef) -> bool {
    if !plain_slug(community) {
        return false;
    }
    let url = format!("https://thunderstore.io/c/{community}/p/{}/{}/", r.namespace, r.name);
    crate::fetch::agent().head(&url).call().is_ok()
}

fn plain_slug(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Which of the games a package from a link (which doesn't say the game) is for: the
/// first game, in the given order, whose community has the package.
pub fn game_for<'a>(r: &PackageRef, games: &'a [Game]) -> Option<&'a Game> {
    games
        .iter()
        .filter(|g| !matches!(g.loader, Loader::Smapi | Loader::Files))
        .find(|g| community_for(&g.steam).is_some_and(|c| in_community(&c, r)))
}

/// Is this package (any version) already in the game? Then a dependency is not reinstalled.
pub fn installed(game: &Game, p: &Package) -> bool {
    let unit = format!("BepInEx/plugins/{}", p.folder());
    game.dir().join(&unit).exists() || game.dir().join(crate::deploy::DISABLED).join(&unit).exists()
}

/// Installs the package with its dependencies. Returns the records, root package last.
pub fn install(game: &Game, r: &PackageRef, replace: bool, mut on_step: impl FnMut(&str)) -> Result<Vec<Record>> {
    if matches!(game.loader, Loader::Smapi | Loader::Files) {
        bail!("{}", tr!("Thunderstore packages are for BepInEx and MelonLoader games", "pacotes da Thunderstore são para jogos com BepInEx ou MelonLoader"));
    }
    let list = resolve(r)?;
    let mut done = Vec::new();
    for p in &list {
        let is_root = p.namespace.eq_ignore_ascii_case(&r.namespace) && p.name.eq_ignore_ascii_case(&r.name);
        if !is_root && installed(game, p) {
            continue;
        }
        on_step(&format!("{} {}", p.display_name(), p.version));
        done.push(put(game, p, replace)?);
    }
    Ok(done)
}

/// Downloads and installs one package, without its dependencies.
pub fn put(game: &Game, p: &Package, replace: bool) -> Result<Record> {
    let zip = download(p, |_, _| {})?;
    let source = crate::records::TsSource { namespace: p.namespace.clone(), name: p.name.clone(), version: p.version.clone() };
    crate::install::install_thunderstore(game, &zip, &p.folder(), &p.display_name(), Some(source), replace)
        .with_context(|| tr!("installing {}", "instalando {}", p.folder()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_package_names_and_links() {
        let want = |v: Option<&str>| PackageRef { namespace: "Owner".into(), name: "Cool_Mod".into(), version: v.map(String::from) };
        assert_eq!(PackageRef::parse("Owner-Cool_Mod").unwrap(), want(None));
        assert_eq!(PackageRef::parse("Owner-Cool_Mod-1.2.3").unwrap(), want(Some("1.2.3")));
        assert_eq!(PackageRef::parse("https://thunderstore.io/c/peak/p/Owner/Cool_Mod/").unwrap(), want(None));
        assert_eq!(PackageRef::parse("https://thunderstore.io/c/peak/p/Owner/Cool_Mod/v/1.2.3/").unwrap(), want(Some("1.2.3")));
        assert_eq!(PackageRef::parse("https://thunderstore.io/package/Owner/Cool_Mod/").unwrap(), want(None));
        assert_eq!(PackageRef::parse("ror2mm://v1/install/thunderstore.io/Owner/Cool_Mod/1.2.3/").unwrap(), want(Some("1.2.3")));
        for bad in ["Owner", "../x-y", "Owner-Cool_Mod-1.x", "Owner-Co/ol", "https://evil.example/c/p/p/A/B/", "Owner-Mod-1.2-3"] {
            assert!(PackageRef::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn finds_the_community_of_a_steam_game() {
        let schema = serde_json::json!({"games": {
            "peak": {"distributions": [{"platform": "steam", "identifier": "3527290"}],
                     "r2modman": [{"packageIndex": "https://thunderstore.io/c/peak/api/v1/package-listing-index/"}]},
            "other": {"meta": {"displayName": "Other: Game"}, "distributions": [{"platform": "epic-games-store", "identifier": "3527290"}]},
            "ror2": {"distributions": [{"platform": "steam", "identifier": "632360"}]}
        }});
        let steam = |appid| SteamGame { appid, name: "Other Game".into(), dir: PathBuf::new(), other: None };
        assert_eq!(community_in(&schema, &steam(3527290)).as_deref(), Some("peak"));
        assert_eq!(community_in(&schema, &steam(632360)).as_deref(), Some("ror2"));
        assert_eq!(community_in(&schema, &steam(1)), None);
        // From another launcher: by name.
        let epic = crate::launchers::Launcher { name: "Heroic", run: Vec::new(), prefix: None, exe: None };
        assert_eq!(community_in(&schema, &SteamGame { other: Some(epic), ..steam(1) }).as_deref(), Some("other"));
    }

    #[test]
    fn loader_packs_are_not_mods() {
        for p in ["BepInEx-BepInExPack-5.4.2100", "BepInEx-BepInExPack_PEAK", "LavaGang-MelonLoader-0.6.1"] {
            assert!(is_loader_pack(&PackageRef::parse(p).unwrap()), "{p}");
        }
        assert!(!is_loader_pack(&PackageRef::parse("Owner-Cool_Mod").unwrap()));
    }
}
