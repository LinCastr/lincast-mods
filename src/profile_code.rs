//! Profile codes of r2modman and the Thunderstore app: a list of packages with their versions,
//! and the settings of the mods. A code gives a file kept by Thunderstore: a line "#r2modman"
//! and a base64 zip with export.r2x (YAML) and the settings. The mods of other sites, which
//! r2modman doesn't know, go in a file of our own in the same zip.

use crate::deploy::{Deploy, exists};
use crate::games::{Game, Loader};
use crate::collections::Item;
use crate::records;
use crate::thunderstore::{self, PackageRef};
use anyhow::{Context, Result, bail};
use base64::Engine;
use saphyr::{LoadableYamlNode, Yaml};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub package: PackageRef,
    pub enabled: bool,
}

#[derive(Debug, Default, Clone)]
pub struct Profile {
    pub name: String,
    pub community: Option<String>,
    pub mods: Vec<Entry>,
    /// Settings, relative to BepInEx/config.
    pub configs: Vec<(PathBuf, Vec<u8>)>,
    pub extra: Extra,
}

/// Our own part of the file.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Extra {
    pub game: String,
    pub name: String,
    pub nexus: Vec<Item>,
    /// Names of the mods whose site the app doesn't know.
    pub others: Vec<String>,
}

const EXTRA: &str = "linmods.json";
/// Settings files that are bigger than this aren't settings.
const BIG: u64 = 1 << 20;

/// Settings only: a profile must not bring programs that no package has.
fn is_program(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["dll", "exe", "so", "sh", "bat"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn api() -> String {
    thunderstore::site() + "/api/experimental/legacyprofile"
}

#[derive(Debug, Default)]
pub struct Report {
    pub installed: usize,
    /// Already there in the profile's version.
    pub same: usize,
    pub configs: usize,
    pub failed: Vec<String>,
}

/// A code is an UUID.
pub fn is_code(s: &str) -> bool {
    let s = s.trim();
    s.len() == 36 && s.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

pub fn fetch(code: &str) -> Result<Profile> {
    let code = code.trim();
    if !is_code(code) {
        bail!("{}", tr!("this is not a profile code", "isto não é um código de perfil"));
    }
    let url = format!("{}/get/{code}/", api());
    let resp = match crate::loaders::agent().get(&url).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => bail!("{}", tr!("Thunderstore doesn't know this code; codes expire", "a Thunderstore não conhece este código; códigos expiram")),
        Err(e) => return Err(anyhow::anyhow!(e.to_string()).context(tr!("couldn't reach Thunderstore", "falha ao falar com a Thunderstore"))),
    };
    let mut text = String::new();
    resp.into_reader().take(64 << 20).read_to_string(&mut text)?;
    parse(&text)
}

/// A profile saved in a file (.r2z): the zip of a code, as it is.
pub fn read_file(path: &Path) -> Result<Profile> {
    unzip(std::fs::read(path).with_context(|| path.display().to_string())?)
}

pub fn parse(text: &str) -> Result<Profile> {
    let data = text.trim().strip_prefix("#r2modman").with_context(|| tr!("unknown profile format", "formato de perfil desconhecido"))?;
    let data: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    unzip(base64::engine::general_purpose::STANDARD.decode(data)?)
}

fn unzip(data: Vec<u8>) -> Result<Profile> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data))?;
    let mut p = Profile::default();
    let mut found = false;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let Some(path) = f.enclosed_name().filter(|_| f.is_file()) else { continue };
        let mut bytes = Vec::new();
        f.by_ref().take(16 << 20).read_to_end(&mut bytes)?;
        if path == Path::new("export.r2x") {
            read_list(&String::from_utf8_lossy(&bytes), &mut p)?;
            found = true;
        } else if path == Path::new(EXTRA) || path == Path::new("lin-mods.json") {
            p.extra = serde_json::from_slice(&bytes)?;
            // It becomes part of an address.
            p.extra.nexus.retain(|i| !i.domain.is_empty() && i.domain.chars().all(|c| c.is_ascii_alphanumeric()));
            found = true;
        } else if let Ok(rel) = path.strip_prefix("BepInEx/config").or_else(|_| path.strip_prefix("config"))
            && !is_program(rel)
        {
            p.configs.push((rel.to_path_buf(), bytes));
        }
    }
    if !found {
        bail!("{}", tr!("the profile has no list of mods", "o perfil não tem a lista de mods"));
    }
    if p.name.is_empty() {
        p.name = p.extra.name.clone();
    }
    Ok(p)
}

/// The profile in use, to send to somebody: the mods that are on and, if asked, their settings.
pub fn export(game: &Game, settings: bool) -> Result<(Extra, Vec<u8>)> {
    let recs = records::load(game.steam.appid);
    let mut extra = Extra { game: game.nexus_domain(), name: crate::profiles::names(game).remove(0), ..Default::default() };
    let mut packages: Vec<PackageRef> = Vec::new();
    for m in crate::mods::list(game).into_iter().filter(|m| m.enabled) {
        let version = m.version.clone().filter(|v| v.split('.').count() == 3 && v.split('.').all(|n| n.parse::<u32>().is_ok()));
        match (&m.ts_key, &m.nexus, version) {
            (Some((namespace, name)), _, Some(v)) => packages.push(PackageRef { namespace: namespace.clone(), name: name.clone(), version: Some(v) }),
            (_, Some(n), _) => extra.nexus.push(Item { domain: n.domain.clone(), mod_id: n.mod_id, file_id: n.file_id, name: m.name, optional: false }),
            _ => extra.others.push(m.name),
        }
    }
    // A mod may have come in more than one file.
    for n in recs.mods.iter().filter(|r| r.off.is_none()).filter_map(|r| Some((r, r.nexus.as_ref()?))).filter(|_| game.loader == Loader::Files) {
        if !extra.nexus.iter().any(|i| i.domain == n.1.domain && i.file_id == n.1.file_id) {
            extra.nexus.push(Item { domain: n.1.domain.clone(), mod_id: n.1.mod_id, file_id: n.1.file_id, name: n.0.name.clone(), optional: false });
        }
    }
    if packages.is_empty() && extra.nexus.is_empty() {
        bail!("{}", tr!("no mod that is on came from the Nexus or Thunderstore", "nenhum mod ligado veio do Nexus ou da Thunderstore"));
    }
    // r2modman doesn't start the game without the loader's package, which the mods ask for.
    let pack = packages.iter().take(5).filter_map(|p| thunderstore::fetch(p).ok()).flat_map(|p| p.dependencies).filter_map(|d| PackageRef::parse(&d).ok()).find(thunderstore::is_loader_pack);
    if let Some(p) = pack {
        packages.insert(0, p);
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    if !packages.is_empty() {
        zip.start_file("export.r2x", opts)?;
        zip.write_all(list_text(&extra.name, thunderstore::community_cached(&game.steam), &packages).as_bytes())?;
    }
    zip.start_file(EXTRA, opts)?;
    zip.write_all(&serde_json::to_vec_pretty(&extra)?)?;
    if settings && game.loader == Loader::BepInEx {
        let root = game.dir().join("BepInEx/config");
        let mut files = Vec::new();
        crate::install::walk(&root, &mut files);
        for f in files.iter().filter(|f| !is_program(f) && std::fs::metadata(f).is_ok_and(|m| m.len() <= BIG)) {
            zip.start_file(format!("config/{}", f.strip_prefix(&root)?.to_string_lossy()), opts)?;
            zip.write_all(&std::fs::read(f)?)?;
        }
    }
    Ok((extra, zip.finish()?.into_inner()))
}

fn list_text(name: &str, community: Option<String>, packages: &[PackageRef]) -> String {
    // JSON strings are YAML strings.
    let text = |s: &str| serde_json::Value::from(s).to_string();
    let mut out = format!("profileName: {}\nmods:\n", text(name));
    for p in packages {
        let v = p.version.clone().unwrap_or_default();
        let mut n = v.split('.');
        let mut next = || n.next().unwrap_or("0").to_string();
        out += &format!("  - name: {}\n    version:\n      major: {}\n      minor: {}\n      patch: {}\n    enabled: true\n", text(&p.full_name()), next(), next(), next());
    }
    if let Some(c) = community {
        out += &format!("community: {}\n", text(&c));
    }
    out
}

/// Sends the file to Thunderstore, which gives a code for it.
pub fn upload(zip: &[u8]) -> Result<String> {
    let body = format!("#r2modman\n{}", base64::engine::general_purpose::STANDARD.encode(zip));
    let r = crate::loaders::agent().post(&format!("{}/create/", api())).set("Content-Type", "application/octet-stream").send_string(&body);
    let v: serde_json::Value = r.map_err(|e| anyhow::anyhow!(e.to_string()).context(tr!("Thunderstore didn't take the profile", "a Thunderstore não aceitou o perfil")))?.into_json()?;
    v["key"].as_str().filter(|k| is_code(k)).map(String::from).with_context(|| tr!("Thunderstore gave no code", "a Thunderstore não devolveu um código"))
}

fn read_list(yaml: &str, p: &mut Profile) -> Result<()> {
    let docs = Yaml::load_from_str(yaml)?;
    let root = docs.first().context("export.r2x")?;
    let text = |y: Option<&Yaml>| y.and_then(|y| y.as_str().map(String::from).or_else(|| y.as_integer().map(|n| n.to_string())));
    p.name = text(root.as_mapping_get("profileName")).unwrap_or_default();
    p.community = text(root.as_mapping_get("community"));
    for m in root.as_mapping_get("mods").and_then(|m| m.as_sequence()).into_iter().flatten() {
        let Some(name) = text(m.as_mapping_get("name")) else { continue };
        let v = |k: &str| text(m.as_mapping_get("version").and_then(|v| v.as_mapping_get(k)));
        let version = match (v("major"), v("minor"), v("patch")) {
            (Some(a), Some(b), Some(c)) => format!("-{a}.{b}.{c}"),
            _ => String::new(),
        };
        let enabled = m.as_mapping_get("enabled").and_then(|e| e.as_bool()).unwrap_or(true);
        p.mods.push(Entry { package: PackageRef::parse(&format!("{name}{version}"))?, enabled });
    }
    Ok(())
}

/// Starts a profile for the list, with nothing on and settings of its own.
pub fn start(game: &Game, p: &Profile) -> Result<()> {
    let name = crate::profiles::free_name(game, &p.name);
    crate::profiles::create(game, &name, true)?;
    if !p.configs.is_empty() && game.loader == Loader::BepInEx {
        crate::sets::set_own(game, crate::sets::What::Settings, true)?;
    }
    Ok(())
}

/// Installs the profile's packages in the profile's versions. The game's other mods stay.
/// `over`: its settings replace the ones that are there.
pub fn install(game: &Game, p: &Profile, over: bool, mut on_step: impl FnMut(&str)) -> Result<Report> {
    if !p.extra.game.is_empty() && !game.matches_nexus(&p.extra.game) {
        bail!("{}", tr!("this profile is for another game ({})", "este perfil é de outro jogo ({})", p.extra.game));
    }
    if !p.mods.is_empty() && !matches!(game.loader, Loader::BepInEx | Loader::MelonLoader) {
        bail!("{}", tr!("Thunderstore packages are for BepInEx and MelonLoader games", "pacotes da Thunderstore são para jogos com BepInEx ou MelonLoader"));
    }
    if let (Some(theirs), Some(ours)) = (&p.community, thunderstore::community_for(&game.steam))
        && *theirs != ours
    {
        bail!("{}", tr!("this profile is for another game ({theirs})", "este perfil é de outro jogo ({theirs})"));
    }
    let mut r = Report::default();
    let list: Vec<&Entry> = p.mods.iter().filter(|m| !thunderstore::is_loader_pack(&m.package)).collect();
    for (i, m) in list.iter().enumerate() {
        on_step(&format!("{} ({}/{})", m.package.name.replace('_', " "), i + 1, list.len()));
        match one(game, m) {
            Ok(true) => r.installed += 1,
            Ok(false) => r.same += 1,
            Err(e) => {
                crate::log::line(&format!("profile, {}: {e:#}", m.package.versioned()));
                r.failed.push(m.package.name.replace('_', " "));
            }
        }
    }
    if game.loader == Loader::BepInEx {
        r.configs = settings(game, p, over)?;
    }
    Ok(r)
}

fn one(game: &Game, m: &Entry) -> Result<bool> {
    let r = &m.package;
    let same = |s: &records::TsSource| s.namespace.eq_ignore_ascii_case(&r.namespace) && s.name.eq_ignore_ascii_case(&r.name) && r.version.as_ref().is_none_or(|v| *v == s.version);
    let has = |g: &Game| records::load(g.steam.appid).mods.iter().any(|x| x.thunderstore.as_ref().is_some_and(same));
    // It may be there but off, in this profile or in all of them.
    let key = (r.namespace.to_lowercase(), r.name.to_lowercase());
    let listed = crate::mods::list(game).into_iter().find(|x| x.ts_key.as_ref().is_some_and(|k| (k.0.to_lowercase(), k.1.to_lowercase()) == key));
    if has(game) {
        if let Some(x) = listed.filter(|x| m.enabled && !x.enabled) {
            crate::mods::set_enabled(game, &x.id, true)?;
        }
        return Ok(false);
    }
    let p = thunderstore::fetch(r)?;
    thunderstore::put(game, &p, false)?;
    if !m.enabled && game.loader == Loader::BepInEx {
        crate::mods::set_enabled(game, &p.folder(), false)?;
    }
    Ok(true)
}

fn settings(game: &Game, p: &Profile, over: bool) -> Result<usize> {
    if p.configs.is_empty() {
        return Ok(0);
    }
    let appid = game.steam.appid;
    let _lock = records::lock(appid)?;
    let mut recs = records::load(appid);
    let tmp = crate::install::TempDir::new()?;
    let mut tx = Deploy::new(game.dir());
    let mut n = 0;
    for (i, (rel, bytes)) in p.configs.iter().enumerate() {
        let rel = Path::new("BepInEx/config").join(rel);
        let dst = game.dir().join(&rel);
        if exists(&dst) && !over {
            continue;
        }
        let src = tmp.0.join(i.to_string());
        std::fs::write(&src, bytes)?;
        tx.copy(&src, &dst)?;
        // Goes away with "Restore to vanilla", like the settings the mods write.
        recs.generated.insert(rel.to_string_lossy().to_string());
        n += 1;
    }
    records::save(appid, &recs)?;
    tx.commit();
    Ok(n)
}

pub fn report_text(p: &Profile, r: &Report) -> String {
    let mut out = tr!("Profile \"{}\": {} mods installed", "Perfil \"{}\": {} mods instalados", p.name, r.installed);
    if r.same > 0 {
        out += &tr!(", {} already there", ", {} já estavam", r.same);
    }
    if r.configs > 0 {
        out += &tr!(", {} settings files", ", {} arquivos de configuração", r.configs);
    }
    if !r.failed.is_empty() {
        out += &tr!("; failed: {}", "; falharam: {}", r.failed.join(", "));
    }
    out + "."
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_an_exported_profile() {
        let list = "profileName: Friends\nmods:\n  - name: BepInEx-BepInExPack_PEAK\n    version:\n      major: 5\n      minor: 4\n      patch: 2403\n    enabled: true\n  - name: IntRabbit-Last_Chance\n    version:\n      major: 1\n      minor: 0\n      patch: 3\n    enabled: false\ncommunity: peak\n";
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, t) in [("export.r2x", list), ("config/a.cfg", "x=1"), ("BepInEx/config/sub/b.cfg", "y"), ("config/evil.dll", "MZ"), ("doorstop_config.ini", "z")] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(t.as_bytes()).unwrap();
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(z.finish().unwrap().into_inner());
        let p = parse(&format!("#r2modman\n{b64}")).unwrap();
        assert_eq!((p.name.as_str(), p.community.as_deref(), p.mods.len()), ("Friends", Some("peak"), 2));
        assert_eq!(p.mods[1].package.versioned(), "IntRabbit-Last_Chance-1.0.3");
        assert!(!p.mods[1].enabled);
        assert_eq!(p.configs.iter().map(|(p, _)| p.to_str().unwrap()).collect::<Vec<_>>(), ["a.cfg", "sub/b.cfg"]);
        assert!(parse("hello").is_err());
        assert!(is_code("018f1c2e-7b1a-7c3d-9e4f-0123456789ab") && !is_code("../../etc") && !is_code("018f1c2e-7b1a-7c3d-9e4f-0123456789a/"));
    }
}
