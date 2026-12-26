//! Lists, enables and disables a game's mods.

use crate::deploy::{self, DISABLED, Deploy, KEPT, exists};
use crate::games::{Game, Loader};
use crate::records::{self, Records, is_inside, is_safe};
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::Path;

/// Where a mod came from, as far as the app can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Source {
    #[default]
    Unknown,
    Nexus,
    Thunderstore,
    GameBanana,
}

impl Source {
    /// Of a page: GameBanana's are in the same place as the Nexus'.
    pub fn of(domain: &str) -> Source {
        if crate::gamebanana::is(domain) { Source::GameBanana } else { Source::Nexus }
    }
}

#[derive(Debug, Clone)]
pub struct Mod {
    /// File or folder name inside the mods folder; identifies the mod.
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub author: Option<String>,
    pub enabled: bool,
    pub nexus: Option<records::NexusSource>,
    /// Mod on the Nexus (game domain, mod id): from the install record or, for SMAPI,
    /// from the manifest's UpdateKeys ("Nexus:1234").
    pub nexus_key: Option<(String, u64)>,
    smapi_nexus_id: Option<u64>,
    /// `icon.png` shipped inside the mod folder (Thunderstore packages have one).
    pub icon_src: Option<std::path::PathBuf>,
    pub source: Source,
    /// Thunderstore package (namespace, name): from the record or the r2modman folder name.
    pub ts_key: Option<(String, String)>,
}

#[cfg(test)]
impl Mod {
    /// A mod with only a name, for tests elsewhere.
    pub fn bare(name: &str) -> Mod {
        Mod {
            id: name.into(),
            name: name.into(),
            version: None,
            author: None,
            enabled: true,
            nexus: None,
            nexus_key: None,
            smapi_nexus_id: None,
            icon_src: None,
            source: Source::Unknown,
            ts_key: None,
        }
    }
}

/// "Nexus:1234" or "Nexus:1234@sub" among the UpdateKeys of a SMAPI manifest.
fn smapi_nexus_id(man: &serde_json::Value) -> Option<u64> {
    let keys = man.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case("UpdateKeys"))?.1.as_array()?;
    keys.iter().filter_map(|k| k.as_str()).find_map(|k| {
        let (site, rest) = k.split_once(':')?;
        if !site.trim().eq_ignore_ascii_case("nexus") {
            return None;
        }
        let digits: String = rest.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    })
}

/// "GrowableMoondewNectarMod" → "Growable Moondew Nectar Mod", "SR2_INF" → "SR2 INF".
/// Only for a DLL without a record (installed by hand): the mod's real name is nowhere.
fn humanize(stem: &str) -> String {
    // Names that must not be split ("BepInEx" would become "Bep In Ex").
    const KEEP: [&str; 3] = ["BepInEx", "MelonLoader", "IL2CPP"];
    let mut stem = stem.to_string();
    for (i, k) in KEEP.iter().enumerate() {
        stem = stem.replace(k, &format!(" \u{1}{i}\u{1} "));
    }
    let chars: Vec<char> = stem.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' || c == '-' {
            out.push(' ');
            continue;
        }
        if i > 0 && c.is_uppercase() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || (prev.is_uppercase() && next_lower) {
                out.push(' ');
            }
        }
        out.push(c);
    }
    let mut out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for (i, k) in KEEP.iter().enumerate() {
        out = out.replace(&format!("\u{1}{i}\u{1}"), k);
    }
    out
}

/// The mod's manifest.json (SMAPI or Thunderstore), if it has one.
pub fn manifest(path: &Path) -> Option<serde_json::Value> {
    if path.is_dir() { find_manifest(path, 2) } else { None }
}

/// Where the mod is now (enabled or disabled location).
pub fn mod_path(game: &Game, id: &str) -> Option<std::path::PathBuf> {
    if game.loader == Loader::Files {
        let recs = records::load(game.steam.appid);
        let r = &recs.mods[by_id(&recs, id)?];
        let root = r.off.as_ref().filter(|o| is_safe(o)).map_or(game.dir().to_path_buf(), |o| game.dir().join(o));
        return r.files.iter().filter(|f| is_safe(f)).map(|f| root.join(f)).find(|p| exists(p));
    }
    [game.mods_dir().join(id), game.disabled_dir().join(id)].into_iter().find(|p| p.exists())
}

/// Files that come with mods but are not mods.
fn is_junk(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with('.')
        || n.ends_with(".md")
        || n.ends_with(".txt")
        || n.ends_with(".url")
        || n.ends_with(".pdb")
        || n.ends_with(".xml")
        || n == "license"
}

/// SMAPI's manifest.json allows comments, trailing commas and a BOM;
/// serde_json doesn't, so clean it first.
pub fn lenient_json(src: &str) -> Option<serde_json::Value> {
    let src = src.trim_start_matches('\u{feff}');
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut in_str = false;
    while let Some(c) = chars.next() {
        if in_str {
            out.push(c);
            if c == '\\' {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = ' ';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
            }
            _ => out.push(c),
        }
    }
    // Comma before } or ].
    let mut clean = String::with_capacity(out.len());
    let bytes: Vec<char> = out.chars().collect();
    let (mut in_str, mut escaped) = (false, false);
    for (i, &c) in bytes.iter().enumerate() {
        // Track escapes properly: in "C:\\" the last quote does close the string.
        if in_str && escaped {
            escaped = false;
        } else if in_str && c == '\\' {
            escaped = true;
        } else if c == '"' {
            in_str = !in_str;
        }
        if c == ',' && !in_str {
            let next = bytes[i + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        clean.push(c);
    }
    serde_json::from_str(&clean).ok()
}

pub fn json_field(v: &serde_json::Value, key: &str) -> Option<String> {
    v.as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, v)| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// First manifest.json of the folder (itself or up to two levels down).
fn find_manifest(dir: &Path, depth: u32) -> Option<serde_json::Value> {
    let m = dir.join("manifest.json");
    if m.is_file() {
        return lenient_json(&fs::read_to_string(m).ok()?);
    }
    if depth == 0 {
        return None;
    }
    let mut subs: Vec<_> = fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).collect();
    subs.sort_by_key(|e| e.file_name());
    subs.iter().find_map(|e| find_manifest(&e.path(), depth - 1))
}

fn describe(loader: Loader, path: &Path, enabled: bool) -> Option<Mod> {
    let id = path.file_name()?.to_string_lossy().to_string();
    if is_junk(&id) {
        return None;
    }
    let mut m = Mod {
        name: id.clone(),
        id,
        version: None,
        author: None,
        enabled,
        nexus: None,
        nexus_key: None,
        smapi_nexus_id: None,
        icon_src: path.join("icon.png").is_file().then(|| path.join("icon.png")),
        source: Source::Unknown,
        ts_key: None,
    };
    match loader {
        Loader::MelonLoader => {
            if !path.is_file() || !m.id.to_lowercase().ends_with(".dll") {
                return None;
            }
            m.name = humanize(&m.id[..m.id.len() - 4]);
        }
        Loader::BepInEx => {
            if path.is_file() {
                if !m.id.to_lowercase().ends_with(".dll") {
                    return None;
                }
                m.name = humanize(&m.id[..m.id.len() - 4]);
            } else if let Some(man) = fs::read_to_string(path.join("manifest.json")).ok().and_then(|t| lenient_json(&t)) {
                // Thunderstore package (r2modman layout): folder "Author-Name" with a
                // manifest.json carrying the name and version_number.
                if let Some(n) = json_field(&man, "name") {
                    let n = n.trim_end_matches("_BepInEx").trim_end_matches("BepInEx");
                    m.name = humanize(if n.is_empty() { &m.id } else { n });
                }
                m.version = json_field(&man, "version_number");
                if let Some((author, pkg)) = m.id.split_once('-') {
                    m.author = Some(author.to_string());
                    if m.version.is_some() && !pkg.is_empty() && !pkg.contains('-') {
                        m.ts_key = Some((author.to_string(), pkg.to_string()));
                    }
                }
            } else {
                m.name = humanize(&m.id);
            }
        }
        Loader::Files => return None,
        Loader::Smapi => {
            if !path.is_dir() {
                return None;
            }
            if let Some(man) = find_manifest(path, 2) {
                // Package with several components ("Ridgeside Village/[CP] …"): the
                // folder name describes it better than the first component's.
                if path.join("manifest.json").is_file()
                    && let Some(n) = json_field(&man, "Name") {
                    m.name = n;
                }
                m.version = json_field(&man, "Version");
                m.author = json_field(&man, "Author");
                m.smapi_nexus_id = smapi_nexus_id(&man);
            }
        }
    }
    Some(m)
}

fn scan(loader: Loader, dir: &Path, enabled: bool, out: &mut Vec<Mod>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    out.extend(rd.flatten().filter_map(|e| describe(loader, &e.path(), enabled)));
}

/// In a game without a loader the mods' files are mixed with the game's: the record is what
/// tells them apart, and its name identifies the mod.
pub fn id_of(r: &records::Record) -> String {
    r.name.replace('/', "-")
}

fn by_id(recs: &Records, id: &str) -> Option<usize> {
    recs.mods.iter().position(|r| id_of(r) == id)
}

fn list_records(game: &Game) -> Vec<Mod> {
    let mut mods: Vec<Mod> = records::load(game.steam.appid)
        .mods
        .into_iter()
        .map(|r| Mod {
            id: id_of(&r),
            version: r.nexus.as_ref().and_then(|n| n.version.clone()),
            author: None,
            enabled: r.off.is_none(),
            nexus_key: r.nexus.as_ref().map(|n| (n.domain.clone(), n.mod_id)),
            smapi_nexus_id: None,
            icon_src: None,
            source: r.nexus.as_ref().map_or(Source::Unknown, |n| Source::of(&n.domain)),
            ts_key: None,
            nexus: r.nexus,
            name: r.name,
        })
        .collect();
    mods.sort_by_key(|a| a.name.to_lowercase());
    mods
}

pub fn list(game: &Game) -> Vec<Mod> {
    if game.loader == Loader::Files {
        return list_records(game);
    }
    let mut mods = Vec::new();
    scan(game.loader, &game.mods_dir(), true, &mut mods);
    scan(game.loader, &game.disabled_dir(), false, &mut mods);
    // DLLs have a file name ("ContinuousSprint"); the record keeps the mod's name.
    // SMAPI mods already have a name in manifest.json.
    let recs = records::load(game.steam.appid);
    for m in &mut mods {
        if let Some(i) = recs.owner(&format!("{}/{}", game.mods_rel(), m.id)) {
            let r = &recs.mods[i];
            m.nexus = r.nexus.clone();
            m.nexus_key = r.nexus.as_ref().map(|n| (n.domain.clone(), n.mod_id));
            if game.loader != Loader::Smapi {
                m.name = r.name.clone();
            }
            if m.version.is_none() {
                m.version = r.nexus.as_ref().and_then(|n| n.version.clone());
            }
            if let Some(t) = &r.thunderstore {
                m.ts_key = Some((t.namespace.clone(), t.name.clone()));
                m.version = m.version.take().or(Some(t.version.clone()));
            }
        }
    }
    let domain = game.nexus_domain();
    for m in &mut mods {
        if m.nexus_key.is_none() {
            m.nexus_key = m.smapi_nexus_id.map(|id| (domain.clone(), id));
        }
        m.source = if m.ts_key.is_some() {
            Source::Thunderstore
        } else if let Some((domain, _)) = &m.nexus_key {
            Source::of(domain)
        } else {
            Source::Unknown
        };
    }
    mods.sort_by_key(|a| a.name.to_lowercase());
    mods
}

pub fn set_enabled(game: &Game, id: &str, enable: bool) -> Result<Option<String>> {
    if id.contains('/') || id == ".." || id.is_empty() {
        bail!("{}", tr!("invalid mod name: {id}", "nome de mod inválido: {id}"));
    }
    let _lock = records::lock(game.steam.appid)?;
    if game.loader == Loader::Files {
        let mut recs = records::load(game.steam.appid);
        let i = by_id(&recs, id).with_context(|| tr!("mod not found: {id}", "mod não encontrado: {id}"))?;
        if recs.mods[i].off.is_none() != enable {
            let before = crate::plugins::present(game);
            let mut tx = Deploy::new(game.dir());
            switch(game.dir(), &mut recs, &mut tx, i, enable)?;
            if enable {
                crate::order::arrange(game, &mut recs, &mut tx, i)?;
                crate::folders::turn_on(game, &recs.mods[i].files);
            }
            records::save(game.steam.appid, &recs)?;
            tx.commit();
            prune_all(game.dir(), &recs.mods[i]);
            crate::bethesda::tidy(game);
            if !enable {
                crate::plugins::tidy(game);
            } else if let Err(e) = crate::plugins::turn_on_new(game, &before) {
                return Ok(Some(tr!("the mod is on, but its plugins are off: {e:#}", "o mod está ligado, mas os plugins dele não: {e:#}")));
            }
        }
        return Ok(None);
    }
    let mut tx = Deploy::new(game.dir());
    move_unit(game, &mut tx, id, enable)?;
    tx.commit();
    Ok(None)
}

/// Turns a mod on or off by moving its folder or DLL in or out of the loader's sight.
pub fn move_unit(game: &Game, tx: &mut Deploy, id: &str, enable: bool) -> Result<()> {
    let (from, to) = if enable {
        (game.disabled_dir(), game.mods_dir())
    } else {
        (game.mods_dir(), game.disabled_dir())
    };
    let (src, dst) = (from.join(id), to.join(id));
    if !src.exists() {
        if dst.exists() {
            return Ok(());
        }
        bail!("{}", tr!("mod not found: {id}", "mod não encontrado: {id}"));
    }
    if dst.exists() {
        bail!("{}", tr!("there is already a mod named {id} in {}", "já existe um mod com o nome {id} em {}", to.display()));
    }
    tx.move_to(&src, &dst)?;
    // A Thunderstore package may also have BepInEx/{patchers,core,monomod}/<id>: a
    // disabled mod must not leave its patcher running.
    if game.loader == Loader::BepInEx {
        let (dir, off) = (game.dir(), game.dir().join(DISABLED));
        for sub in ["patchers", "core", "monomod"] {
            let rel = Path::new("BepInEx").join(sub).join(id);
            let (src, dst) = if enable { (off.join(&rel), dir.join(&rel)) } else { (dir.join(&rel), off.join(&rel)) };
            if src.is_dir() && !dst.exists() {
                tx.move_to(&src, &dst)?;
            }
        }
    }
    Ok(())
}

/// Turns a recorded mod on or off file by file. Off: its files go to a folder of their own and
/// what they had replaced comes back. On: it goes over whatever is there, which is kept.
pub fn switch(dir: &Path, recs: &mut Records, tx: &mut Deploy, i: usize, on: bool) -> Result<()> {
    let files: Vec<String> = recs.mods[i].files.iter().filter(|f| is_safe(f)).cloned().collect();
    if on {
        let Some(off) = recs.mods[i].off.clone().filter(|o| is_safe(o)) else { return Ok(()) };
        for f in files.iter().filter(|f| exists(&dir.join(&off).join(f))) {
            if exists(&dir.join(f)) {
                let kept = recs.keep_path(f);
                tx.move_to(&dir.join(f), &dir.join(&kept))?;
                match recs.owner(f) {
                    Some(j) => recs.mods[j].replaced.insert(f.clone(), kept),
                    None => recs.originals.insert(f.clone(), kept),
                };
            }
            tx.move_to(&dir.join(&off).join(f), &dir.join(f))?;
        }
        recs.mods[i].off = None;
        return Ok(());
    }
    recs.kept += 1;
    let off = format!("{DISABLED}/{:06}", recs.kept);
    for f in &files {
        // Turned off by itself: what is there now is another mod's.
        if recs.mods[i].hidden.contains_key(f) {
            continue;
        }
        let to = dir.join(&off).join(f);
        if let Some(kept) = recs.mods[i].replaced.remove(f) {
            // Another mod's copy is in use; ours is the kept one.
            if is_safe(&kept) && exists(&dir.join(&kept)) {
                tx.move_to(&dir.join(kept), &to)?;
            }
            continue;
        }
        if exists(&dir.join(f)) {
            tx.move_to(&dir.join(f), &to)?;
        }
        if let Some(kept) = recs.take_kept(f)
            && exists(&dir.join(&kept))
        {
            tx.move_to(&dir.join(kept), &dir.join(f))?;
        }
    }
    recs.mods[i].off = Some(off);
    Ok(())
}

/// Folders a mod's files leave empty when they move.
fn prune_all(dir: &Path, r: &records::Record) {
    for f in r.files.iter().filter(|f| is_safe(f)) {
        prune(dir, &dir.join(f));
    }
    for sub in [KEPT, DISABLED] {
        remove_empty(&dir.join(sub));
    }
}

/// Folders left empty by a mod that `switch` or `move_unit` moved.
pub fn prune_unit(game: &Game, recs: &Records, record: Option<usize>, id: &str) {
    match record {
        Some(i) => prune_all(game.dir(), &recs.mods[i]),
        None => prune(game.dir(), &game.disabled_dir().join(id)),
    }
}

pub fn remove_empty(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            remove_empty(&e.path());
        }
    }
    let _ = fs::remove_dir(dir);
}

/// Two mods with the same files: one's copies are in use, the other's are kept aside.
#[derive(Debug, Clone, PartialEq)]
pub struct Contest {
    pub winner: String,
    pub loser: String,
    pub files: Vec<String>,
}

pub fn contests(game: &Game) -> Vec<Contest> {
    let recs = records::load(game.steam.appid);
    let mut out: Vec<Contest> = Vec::new();
    for l in &recs.mods {
        for f in l.replaced.keys().filter(|f| !crate::me3::is_joined(game, f)) {
            let Some(w) = recs.owner(f).map(|i| &recs.mods[i].name) else { continue };
            match out.iter_mut().find(|c| c.winner == *w && c.loser == l.name) {
                Some(c) => c.files.push(f.clone()),
                None => out.push(Contest { winner: w.clone(), loser: l.name.clone(), files: vec![f.clone()] }),
            }
        }
    }
    out
}

/// Uses `name`'s copies of the files it shares with `over`. Returns how many changed.
pub fn prefer(game: &Game, name: &str, over: &str) -> Result<usize> {
    let appid = game.steam.appid;
    let _lock = records::lock(appid)?;
    let mut recs = records::load(appid);
    let dir = game.dir();
    let mut tx = Deploy::new(dir);
    let mut n = 0;
    for i in 0..recs.mods.len() {
        if !recs.mods[i].name.eq_ignore_ascii_case(name) {
            continue;
        }
        for (f, kept) in recs.mods[i].replaced.clone() {
            let Some(j) = recs.owner(&f).filter(|j| recs.mods[*j].name.eq_ignore_ascii_case(over)) else { continue };
            if !is_safe(&f) || !is_safe(&kept) || !exists(&dir.join(&kept)) {
                continue;
            }
            if !exists(&dir.join(&f)) {
                bail!("{}", tr!("enable {name} and {over} first", "ligue {name} e {over} antes"));
            }
            let theirs = recs.keep_path(&f);
            tx.move_to(&dir.join(&f), &dir.join(&theirs))?;
            tx.move_to(&dir.join(&kept), &dir.join(&f))?;
            recs.mods[i].replaced.remove(&f);
            recs.mods[j].replaced.insert(f, theirs);
            n += 1;
        }
    }
    if n == 0 {
        bail!("{}", tr!("{over} has no file in the place of {name}'s", "{over} não tem nenhum arquivo no lugar dos de {name}"));
    }
    // It goes after the other in the list too, or the choice would be lost when it is turned on again.
    let at = |n: &str| recs.mods.iter().position(|r| r.name.eq_ignore_ascii_case(n));
    if crate::order::applies(game)
        && let (Some(i), Some(j)) = (at(name), at(over))
        && i < j
    {
        let rec = recs.mods.remove(i);
        recs.mods.insert(j, rec);
        crate::order::arrange(game, &mut recs, &mut tx, j)?;
    }
    records::save(appid, &recs)?;
    tx.commit();
    remove_empty(&dir.join(KEPT));
    Ok(n)
}

/// Sends the mod to the trash (recoverable), with everything it installed that no
/// other mod uses. A mod without a record (installed by hand): only its own unit.
/// The mods that are on, one per line with version and page, to paste somewhere.
pub fn as_text(g: &Game) -> String {
    let community = crate::thunderstore::community_for(&g.steam);
    let line = |m: Mod| {
        let page = match (&m.ts_key, &m.nexus_key, &community) {
            (Some((ns, n)), _, Some(c)) => crate::thunderstore::package_page(c, ns, n),
            (_, Some((d, id)), _) => crate::nexus::mod_page(d, *id).trim_end_matches("?tab=files").to_string(),
            _ => String::new(),
        };
        [m.name, m.version.unwrap_or_default(), page].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    };
    let lines: Vec<String> = list(g).into_iter().filter(|m| m.enabled).map(line).collect();
    let on = if lines.len() == 1 { tr!("1 mod", "1 mod") } else { tr!("{} mods", "{} mods", lines.len()) };
    format!("{} ({}, {on})\n{}\n", g.steam.name, crate::profiles::names(g)[0], lines.join("\n"))
}

pub fn uninstall(game: &Game, id: &str) -> Result<String> {
    if id.contains('/') || id == ".." || id.is_empty() {
        bail!("{}", tr!("invalid mod name: {id}", "nome de mod inválido: {id}"));
    }
    let appid = game.steam.appid;
    let _lock = records::lock(appid)?;
    let unit = format!("{}/{id}", game.mods_rel());
    let mut recs = records::load(appid);
    let found = if game.loader == Loader::Files {
        Some(by_id(&recs, id).with_context(|| tr!("mod not found: {id}", "mod não encontrado: {id}"))?)
    } else {
        recs.owner(&unit)
    };
    let removed = match found {
        Some(i) => {
            let r = remove_record(game, &mut recs, i);
            // Saved even when something failed: the record then has only what is left.
            records::save(appid, &recs)?;
            crate::plugins::tidy(game);
            crate::bethesda::tidy(game);
            r
        }
        None => {
            remove_path(game.dir(), &mut recs, &unit, &[])?;
            Ok(id.to_string())
        }
    };
    crate::profiles::forget_removed(game);
    removed
}

pub fn trash(p: &Path) -> Result<()> {
    trash::delete(p).with_context(|| tr!("sending {} to the trash", "mandando {} para a Lixeira", p.display()))
}

/// Sends a mod's files to the trash, except those another mod also installed, and brings
/// back the files it had replaced.
fn remove_record(game: &Game, recs: &mut Records, i: usize) -> Result<String> {
    let dir = game.dir();
    if game.loader == Loader::Files {
        return remove_files(dir, recs, i);
    }
    let mut rec = recs.mods.remove(i);
    while let Some(f) = rec.files.first().cloned() {
        let shared = recs.mods.iter().any(|r| r.files.contains(&f) && !r.replaced.contains_key(&f));
        let result = if !is_safe(&f) || rec.hidden.contains_key(&f) || (shared && !rec.replaced.contains_key(&f)) {
            Ok(())
        } else if let Some(kept) = rec.replaced.get(&f) {
            // Another mod's copy is in use; ours is the kept one.
            let kept = dir.join(kept);
            if is_safe(&rec.replaced[&f]) && exists(&kept) { trash(&kept) } else { Ok(()) }
        } else {
            // Files other mods replaced inside this folder are theirs: they stay.
            let theirs: Vec<&str> = rec.replaced.keys().filter(|k| is_inside(k, &f) && is_safe(k)).map(String::as_str).collect();
            remove_path(dir, recs, &f, &theirs)
        };
        if let Err(e) = result {
            recs.mods.insert(i.min(recs.mods.len()), rec);
            return Err(e);
        }
        rec.files.remove(0);
        let gone: Vec<String> = rec.replaced.keys().filter(|k| **k == f || is_inside(k, &f)).cloned().collect();
        for k in gone {
            if let Some(kept) = rec.replaced.remove(&k).filter(|k| is_safe(k)) {
                let kept = dir.join(kept);
                if exists(&kept) {
                    trash(&kept)?;
                }
                prune(dir, &kept);
            }
        }
    }
    for kept in rec.hidden.values().filter(|k| is_safe(k) && exists(&dir.join(k))) {
        trash(&dir.join(kept))?;
        prune(dir, &dir.join(kept));
    }
    Ok(rec.name)
}

/// A mod of a game without a loader can have thousands of files: they go to the trash as one
/// folder with the mod's name.
fn remove_files(dir: &Path, recs: &mut Records, i: usize) -> Result<String> {
    let before = recs.mods[i].clone();
    if before.off.is_none() {
        let mut tx = Deploy::new(dir);
        switch(dir, recs, &mut tx, i, false)?;
        tx.commit();
        prune_all(dir, &before);
    }
    if let Some(off) = recs.mods[i].off.clone().filter(|o| is_safe(o)) {
        for (f, kept) in std::mem::take(&mut recs.mods[i].hidden).iter().filter(|(f, k)| is_safe(f) && is_safe(k) && exists(&dir.join(k))) {
            move_file(&dir.join(kept), &dir.join(&off).join(f))?;
            prune(dir, &dir.join(kept));
        }
    }
    if let Some(off) = recs.mods[i].off.clone().filter(|o| is_safe(o) && exists(&dir.join(o))) {
        let named = dir.join(DISABLED).join(id_of(&before));
        let from = dir.join(&off);
        let to = if exists(&named) || fs::rename(&from, &named).is_err() { from.clone() } else { named };
        if let Err(e) = trash(&to) {
            let _ = fs::rename(&to, &from);
            return Err(e);
        }
        remove_empty(&dir.join(DISABLED));
    }
    Ok(recs.mods.remove(i).name)
}

/// Sends one path to the trash, enabled or disabled, leaving the files listed in `theirs`,
/// and puts back the copy it had replaced.
fn remove_path(dir: &Path, recs: &mut Records, rel: &str, theirs: &[&str]) -> Result<()> {
    let off = dir.join(DISABLED);
    let mut place = None;
    for root in [dir, off.as_path()] {
        let p = root.join(rel);
        if !exists(&p) {
            continue;
        }
        let hold = dir.join(KEPT).join("hold");
        for t in theirs.iter().filter(|t| exists(&root.join(t))) {
            move_file(&root.join(t), &hold.join(t))?;
        }
        let trashed = trash(&p);
        for t in theirs.iter().filter(|t| exists(&hold.join(t))) {
            move_file(&hold.join(t), &root.join(t))?;
            prune(dir, &hold.join(t));
        }
        trashed?;
        place.get_or_insert(root);
        prune(dir, &p);
    }
    if let Some(kept) = recs.take_kept(rel) {
        let kept = dir.join(kept);
        if exists(&kept) {
            move_file(&kept, &place.unwrap_or(dir).join(rel))?;
        }
        prune(dir, &kept);
    }
    Ok(())
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(p) = to.parent() {
        fs::create_dir_all(p)?;
    }
    deploy::rename(from, to).with_context(|| tr!("moving {} to {}", "movendo {} para {}", from.display(), to.display()))
}

/// Removes the folders left empty above `p` (e.g. UserLibs/<mod>/), but not the loader's own:
/// the game folder's first level, and BepInEx's.
pub fn prune(dir: &Path, p: &Path) {
    let mut cur = p.parent();
    while let Some(d) = cur {
        let Ok(rel) = d.strip_prefix(dir) else { return };
        let ours = rel.starts_with(DISABLED) || rel.starts_with(KEPT) || rel.starts_with(crate::reloaded::DIR);
        let depth = rel.components().count();
        if depth == 0 || (!ours && (depth == 1 || (depth == 2 && rel.starts_with("BepInEx")))) || fs::remove_dir(d).is_err() {
            return;
        }
        cur = d.parent();
    }
}

/// What "Restore to vanilla" did.
pub struct Restored {
    pub mods: usize,
    /// The loader's archive, when the app had installed it.
    pub loader: Option<String>,
    /// Files that mods had created while the game ran.
    pub generated: usize,
    /// Still in the game folder: mods installed by hand, and a loader the app has no record of.
    pub left: Vec<String>,
}

/// Sends everything the app installed in the game to the trash and puts back the game's files.
pub fn restore(game: &Game) -> Result<Restored> {
    let appid = game.steam.appid;
    let _lock = records::lock(appid)?;
    let mut recs = records::load(appid);
    let dir = game.dir();
    crate::sets::restore(game, &mut recs)?;
    recs.hunt = None;
    let mods = recs.mods.len();
    recs.generated.retain(|f| is_safe(f) && dir.join(f).is_file());
    let result = (|| {
        while let Some(last) = recs.mods.len().checked_sub(1) {
            remove_record(game, &mut recs, last)?;
        }
        remove_loader(dir, &mut recs)
    })();
    records::save(appid, &recs)?;
    crate::plugins::tidy(game);
    crate::bethesda::tidy(game);
    let link = dir.join(crate::deploy::USER);
    if link.is_symlink() && records::load(appid).mods.is_empty() {
        std::fs::remove_file(link)?;
    }
    crate::profiles::forget_removed(game);
    recs = records::load(appid);
    let loader = result?;
    if (loader.is_some() || game.loader == Loader::Files)
        && let Err(e) = crate::proton::unfix(game)
    {
        crate::log::line(&format!("restoring {}: {e:#}", game.steam.name));
    }
    let mut left: Vec<String> = list(game).into_iter().map(|m| m.name).collect();
    if let Some(l) = crate::games::detect_loader(dir) {
        left.push(l.label().to_string());
    }
    // With mods of the user's still there, these may be their settings.
    let mut generated = 0;
    if left.is_empty() {
        for f in std::mem::take(&mut recs.generated).iter().filter(|f| is_safe(f) && dir.join(f).is_file()) {
            trash(&dir.join(f))?;
            prune(dir, &dir.join(f));
            generated += 1;
        }
        records::save(appid, &recs)?;
    }
    Ok(Restored { mods, loader, generated, left })
}

/// Folders where mods live; a file in them that no record knows was put there by hand.
const MOD_DIRS: [&str; 6] = ["Mods", "Plugins", "UserLibs", "BepInEx/plugins", "BepInEx/patchers", "BepInEx/monomod"];

fn remove_loader(dir: &Path, recs: &mut Records) -> Result<Option<String>> {
    let Some(l) = recs.loader.clone() else { return Ok(None) };
    let by_hand = |d: &str| {
        MOD_DIRS.iter().filter(|m| **m == d || is_inside(m, d)).any(|m| {
            let mut files = Vec::new();
            crate::install::walk(&dir.join(m), &mut files);
            files.iter().any(|f| f.strip_prefix(dir).is_ok_and(|r| !l.files.iter().any(|x| Path::new(x) == r)))
        })
    };
    // Whole folders first: they also hold what the loader generated.
    for d in l.dirs.iter().filter(|d| is_safe(d) && !by_hand(d)) {
        if exists(&dir.join(d)) {
            trash(&dir.join(d))?;
        }
    }
    for f in l.files.iter().filter(|f| is_safe(f)) {
        remove_path(dir, recs, f, &[])?;
    }
    recs.loader = None;
    Ok(Some(l.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_dll_names() {
        assert_eq!(humanize("GrowableMoondewNectarMod"), "Growable Moondew Nectar Mod");
        assert_eq!(humanize("SR2_INF"), "SR2 INF");
        assert_eq!(humanize("RichPresenceMod"), "Rich Presence Mod");
        assert_eq!(humanize("UIInfoSuite"), "UI Info Suite");
        assert_eq!(humanize("BepInExConfigManager"), "BepInEx Config Manager");
    }

    #[test]
    fn manifest_with_comment_and_trailing_comma() {
        let v = lenient_json(
            "\u{feff}{\n // comentário\n \"Name\": \"Mod // não é comentário\",\n \"Version\": \"1.0\", /* x */\n}",
        )
        .unwrap();
        assert_eq!(json_field(&v, "name").as_deref(), Some("Mod // não é comentário"));
        assert_eq!(json_field(&v, "Version").as_deref(), Some("1.0"));
    }

    #[test]
    fn backslash_at_the_end_of_a_string() {
        let v = lenient_json(r#"{ "Path": "C:\\", "Name": "A, B", "Version": "2.0", }"#).unwrap();
        assert_eq!(json_field(&v, "Path").as_deref(), Some("C:\\"));
        assert_eq!(json_field(&v, "Version").as_deref(), Some("2.0"));
    }
}
