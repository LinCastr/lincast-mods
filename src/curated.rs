//! What the author of a Nexus collection decided, besides the list of mods: options of the
//! installers, which mod wins, patches, files of their own and plugins. It is in
//! collection.json, in the archive of the collection.

use crate::collections::{Collection, Item};
use crate::deploy::{Deploy, Names};
use crate::fomod::{Choices, Choose};
use crate::games::{Game, Loader};
use crate::install::How;
use crate::records::{self, NexusSource, Record, is_safe};
use crate::downloads;
use crate::nexus::Downloaded;
use crate::{fomod, install, nexus, plugins};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// A collection in a game, in its record.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Installed {
    pub domain: String,
    pub slug: String,
    pub name: String,
    pub revision: u64,
    /// The files it brought: site, mod and file.
    pub files: BTreeSet<(String, u64, u64)>,
    /// Which of them are here.
    #[serde(default)]
    pub got: BTreeSet<u64>,
    /// Not finished yet: some mods haven't arrived.
    #[serde(default)]
    pub pending: bool,
}

impl Installed {
    /// `missing`: what is still to be downloaded.
    pub fn new(domain: &str, slug: &str, c: &Collection, missing: &[Item]) -> Self {
        let wanted = c.items.iter().filter(|i| !i.optional);
        Installed {
            domain: domain.into(),
            slug: slug.into(),
            name: c.name.clone(),
            revision: c.revision,
            files: wanted.clone().map(|i| (i.domain.clone(), i.mod_id, i.file_id)).collect(),
            got: wanted.filter(|i| !missing.contains(i)).map(|i| i.file_id).collect(),
            pending: true,
        }
    }
}

/// Chosen options of an installer: step, group, and the options by name and position.
type Chosen = Vec<(String, String, Vec<(String, usize)>)>;

#[derive(Debug, Clone, Default)]
struct Entry {
    name: String,
    domain: String,
    mod_id: u64,
    file_id: u64,
    /// In the archive of the collection, under "bundled".
    bundled: Option<String>,
    chosen: Chosen,
    /// File of the mod → CRC32 of the one that the patch is for.
    patches: BTreeMap<String, u32>,
    phase: u64,
    /// What the rules call it by.
    ids: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Manifest {
    dir: PathBuf,
    mods: Vec<Entry>,
    /// The first of each pair is replaced by the second.
    under: Vec<(usize, usize)>,
    plugins: Vec<(String, bool)>,
    /// Plugin → the ones it comes after.
    after: Vec<(String, Vec<String>)>,
}

fn folder(appid: u32, slug: &str, revision: u64) -> PathBuf {
    records::data_dir().join("collections").join(appid.to_string()).join(format!("{slug}-{revision}"))
}

/// Downloads the archive of the collection, once, and reads it.
pub fn fetch(game: &Game, c: &Collection, slug: &str, key: &str) -> Result<Manifest> {
    let dir = folder(game.steam.appid, slug, c.revision);
    if !dir.join("collection.json").is_file() {
        let url = nexus::collection_address(&c.archive, key)?;
        let tmp = install::TempDir::new()?;
        // The name only tells the program that extracts it what it is.
        let file = tmp.0.join(if url.split('?').next().unwrap_or("").ends_with(".zip") { "collection.zip" } else { "collection.7z" });
        crate::fetch::file(&url, &file, &Default::default(), &|| true, &mut |_, _| {}).map_err(|e| anyhow::anyhow!(nexus::redact(&format!("{e:#}"))))?;
        let out = tmp.0.join("out");
        fs::create_dir_all(&out)?;
        install::extract(&file, &out)?;
        read(&out)?;
        fs::create_dir_all(dir.parent().context("folder")?)?;
        let _ = fs::remove_dir_all(&dir);
        crate::deploy::rename(&out, &dir)?;
    }
    read(&dir)
}

/// The manifest of a collection whose archive is already here.
pub fn load(game: &Game, c: &Installed) -> Result<Manifest> {
    read(&folder(game.steam.appid, &c.slug, c.revision))
}

fn read(dir: &Path) -> Result<Manifest> {
    let text = fs::read(dir.join("collection.json")).with_context(|| tr!("the archive has no collection.json", "o arquivo não tem o collection.json"))?;
    let mut m = parse(&serde_json::from_slice(&text)?);
    m.dir = dir.to_path_buf();
    Ok(m)
}

fn parse(v: &Value) -> Manifest {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let home = text(&v["info"]["domainName"]);
    let mods: Vec<Entry> = list(&v["mods"])
        .iter()
        .map(|m| {
            let s = &m["source"];
            let steps = list(&m["choices"]["options"]);
            let chosen = steps.iter().flat_map(|step| {
                list(&step["groups"]).into_iter().map(|g| {
                    let options = list(&g["choices"]).iter().map(|c| (text(&c["name"]), c["idx"].as_u64().unwrap_or(0) as usize)).collect();
                    (text(&step["name"]), text(&g["name"]), options)
                })
            });
            let ids = [("fileMD5", "md5"), ("tag", "tag"), ("logicalFileName", "logicalFilename"), ("fileExpression", "fileExpression")];
            Entry {
                name: text(&m["name"]),
                domain: Some(text(&m["domainName"])).filter(|d| !d.is_empty()).unwrap_or_else(|| home.clone()).to_lowercase(),
                mod_id: s["modId"].as_u64().unwrap_or(0),
                file_id: s["fileId"].as_u64().unwrap_or(0),
                bundled: (s["type"] == "bundle").then(|| text(&s["fileExpression"])),
                chosen: chosen.collect(),
                patches: m["patches"].as_object().into_iter().flatten().filter_map(|(f, c)| Some((f.replace('\\', "/"), u32::from_str_radix(c.as_str()?, 16).ok()?))).collect(),
                phase: m["phase"].as_u64().unwrap_or(0),
                ids: ids.into_iter().map(|(r, s2)| (r.to_string(), text(&s[s2]))).filter(|(_, v)| !v.is_empty()).collect(),
            }
        })
        .collect();
    let find = |r: &Value| mods.iter().position(|m| m.ids.iter().any(|(k, v)| r[k.as_str()] == v.as_str()));
    let rules = list(&v["modRules"]);
    let under = rules.iter().filter_map(|r| {
        let (a, b) = (find(&r["source"])?, find(&r["reference"])?);
        match r["type"].as_str() {
            Some("after") => Some((b, a)),
            Some("before") => Some((a, b)),
            _ => None,
        }
    });
    Manifest {
        dir: PathBuf::new(),
        under: under.filter(|(a, b)| a != b).collect(),
        plugins: list(&v["plugins"]).iter().map(|p| (text(&p["name"]), p["enabled"].as_bool().unwrap_or(true))).filter(|(n, _)| !n.is_empty()).collect(),
        after: list(&v["pluginRules"]["plugins"]).iter().map(|p| (text(&p["name"]), list(&p["after"]).iter().map(|a| a.as_str().map(String::from).unwrap_or_else(|| text(&a["name"]))).collect())).collect(),
        mods,
    }
}

/// Places in an order that respects every pair (first, then), and otherwise stays as close as
/// possible to `rank`. What is in a circle goes at the end.
fn sorted<K: Ord + Copy>(n: usize, pairs: &[(usize, usize)], rank: impl Fn(usize) -> K) -> Vec<usize> {
    let mut waits = vec![0; n];
    pairs.iter().for_each(|(_, b)| waits[*b] += 1);
    let mut ready: BTreeSet<(K, usize)> = (0..n).filter(|i| waits[*i] == 0).map(|i| (rank(i), i)).collect();
    let mut out = Vec::new();
    while let Some((_, i)) = ready.pop_first() {
        out.push(i);
        for (_, b) in pairs.iter().filter(|(a, _)| *a == i) {
            waits[*b] -= 1;
            if waits[*b] == 0 {
                ready.insert((rank(*b), *b));
            }
        }
    }
    let mut left: Vec<usize> = (0..n).filter(|i| !out.contains(i)).collect();
    left.sort_by_key(|i| rank(*i));
    out.extend(left);
    out
}

impl Manifest {
    /// The mods, the one that wins last.
    fn order(&self) -> Vec<usize> {
        sorted(self.mods.len(), &self.under, |i| self.mods[i].phase)
    }

    fn entry(&self, mod_id: u64, file_id: u64) -> Option<&Entry> {
        self.mods.iter().find(|e| e.bundled.is_none() && e.mod_id == mod_id && e.file_id == file_id)
    }

    /// Puts what is still to be downloaded in the order of the collection.
    pub fn arrange(&self, items: &mut [Item]) {
        let order = self.order();
        let place = |i: &Item| order.iter().position(|n| self.mods[*n].mod_id == i.mod_id && self.mods[*n].file_id == i.file_id);
        items.sort_by_key(|i| place(i).unwrap_or(usize::MAX));
    }

    /// What the dialog says about it.
    pub fn describe(&self) -> String {
        let n = |k: usize, one: String, many: String| if k == 1 { one } else { many };
        let mut parts = Vec::new();
        let chosen = self.mods.iter().filter(|m| !m.chosen.is_empty()).count();
        if chosen > 0 {
            parts.push(n(chosen, tr!("options of 1 installer", "opções de 1 instalador"), tr!("options of {chosen} installers", "opções de {chosen} instaladores")));
        }
        if !self.under.is_empty() {
            parts.push(tr!("which mod wins", "qual mod vence"));
        }
        let patches: usize = self.mods.iter().map(|m| m.patches.len()).sum();
        if patches > 0 {
            parts.push(n(patches, tr!("1 patch", "1 patch"), tr!("{patches} patches", "{patches} patches")));
        }
        if !self.plugins.is_empty() || !self.after.is_empty() {
            parts.push(tr!("the plugins", "os plugins"));
        }
        if parts.is_empty() { String::new() } else { tr!("The author's choices go along: {}.", "As escolhas do autor vão junto: {}.", parts.join(", ")) }
    }
}

/// The author's options in this installer. `None` when it doesn't have them: another version.
fn choices(m: &fomod::Module, chosen: &Chosen, has: &dyn Fn(&str) -> bool) -> Option<Choices> {
    let mut c = Choices::new();
    let mut used = BTreeSet::new();
    for (s, step) in m.steps.iter().enumerate() {
        m.suggest(&mut c, s, has);
        for (g, group) in step.groups.iter().enumerate() {
            let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
            let Some(i) = (0..chosen.len()).find(|i| !used.contains(i) && same(&chosen[*i].0, &step.name) && same(&chosen[*i].1, &group.name)) else { continue };
            used.insert(i);
            c.retain(|(cs, cg, _)| (*cs, *cg) != (s, g));
            for (name, idx) in &chosen[i].2 {
                let by_name = group.options.iter().position(|o| same(&o.name, name));
                c.insert((s, g, by_name.or(Some(*idx).filter(|i| name.is_empty() && *i < group.options.len()))?));
            }
        }
    }
    (used.len() == chosen.len()).then_some(c)
}

/// Installs a downloaded file of the collection the way its author did. Stops to ask only when
/// the author's options don't fit the installer.
pub fn install(game: &Game, m: &Manifest, path: &Path, name: &str, source: &NexusSource, fresh: bool) -> Result<Record> {
    let Some(e) = m.entry(source.mod_id, source.file_id) else {
        return install::install_archive(game, path, Some(name.into()), Some(source.clone()), &How { replace: true, fresh, ..Default::default() });
    };
    put(game, m, e, path, name, Some(source.clone()), fresh)
}

fn put(game: &Game, m: &Manifest, e: &Entry, path: &Path, name: &str, source: Option<NexusSource>, fresh: bool) -> Result<Record> {
    let run = |choices| install::install_archive(game, path, Some(name.into()), source.clone(), &How { replace: true, choices, fresh, get: false });
    let mut rec = match run(None) {
        Err(err) => {
            let c = err.downcast::<Choose>()?;
            match choices(&c.module, &e.chosen, &|f| install::has_file(game, f)).filter(|_| !e.chosen.is_empty()) {
                Some(chosen) => run(Some(chosen))?,
                None => return Err(c.into()),
            }
        }
        r => r?,
    };
    if let Err(err) = patch(game, m, e, &rec) {
        rec.warning = Some(tr!("the collection's patch wasn't applied: {err:#}", "o patch da coleção não foi aplicado: {err:#}"));
    }
    Ok(rec)
}

/// Applies the patches of a mod to its files.
fn patch(game: &Game, m: &Manifest, e: &Entry, rec: &Record) -> Result<()> {
    if e.patches.is_empty() {
        return Ok(());
    }
    let _lock = records::lock(game.steam.appid)?;
    let recs = records::load(game.steam.appid);
    let r = recs.same_mod(rec).map(|i| &recs.mods[i]).context("record")?;
    let from = m.dir.join("patches");
    let mut names = Names::new(&from);
    let mut tx = Deploy::new(game.dir());
    let mut failed = Vec::new();
    for (file, crc) in &e.patches {
        let mut one = || -> Result<(PathBuf, Vec<u8>)> {
            let tail = file.to_lowercase();
            let rel = r.files.iter().filter(|f| is_safe(f)).find(|f| f.to_lowercase() == tail || f.to_lowercase().ends_with(&format!("/{tail}")));
            let rel = rel.with_context(|| tr!("the mod doesn't have it", "o mod não tem ele"))?;
            let at = game.dir().join(r.replaced.get(rel).or(r.hidden.get(rel)).filter(|k| is_safe(k)).unwrap_or(rel));
            let old = fs::read(&at)?;
            let mut sum = flate2::Crc::new();
            sum.update(&old);
            if sum.sum() != *crc {
                bail!("{}", tr!("it isn't the version the patch is for", "não é a versão para a qual o patch foi feito"));
            }
            let diff = format!("{}/{file}.diff", e.name);
            if !is_safe(&diff) {
                bail!("path");
            }
            Ok((at, bspatch(&old, &fs::read(from.join(names.fit(Path::new(&diff))))?)?))
        };
        match one() {
            Ok((at, new)) => {
                let tmp = install::TempDir::new()?;
                fs::write(tmp.0.join("new"), new)?;
                tx.copy(&tmp.0.join("new"), &at)?;
            }
            Err(e) => failed.push(format!("{file}: {e:#}")),
        }
    }
    tx.commit();
    if failed.is_empty() { Ok(()) } else { bail!("{}", failed.join("; ")) }
}

/// Applies a patch made by bsdiff, in the original format or in the one of its newer versions.
pub fn bspatch(old: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    const LIMIT: usize = 2 << 30;
    // The sign is in the last bit, not in two's complement.
    let int = |b: &[u8]| -> Result<i64> {
        let n = u64::from_le_bytes(b.get(..8).context("the patch ends too early")?.try_into()?);
        let v = (n & !(1 << 63)) as i64;
        Ok(if n >> 63 == 1 { -v } else { v })
    };
    let size = |b: &[u8]| -> Result<usize> { usize::try_from(int(b)?).ok().filter(|n| *n <= LIMIT).context("the patch has a wrong size") };
    let bz = |b: &[u8]| -> Result<Vec<u8>> {
        let mut out = Vec::new();
        bzip2::read::BzDecoder::new(b).take(LIMIT as u64).read_to_end(&mut out)?;
        Ok(out)
    };
    // Three streams, or a single one with everything in turns.
    let (len, streams) = if let Some(p) = patch.strip_prefix(b"BSDIFF40") {
        let (a, b, len) = (size(p)?, size(p.get(8..).unwrap_or(&[]))?, size(p.get(16..).unwrap_or(&[]))?);
        let part = |r: std::ops::Range<usize>| p.get(r).context("the patch ends too early");
        (len, vec![bz(part(24..24 + a)?)?, bz(part(24 + a..24 + a + b)?)?, bz(part(24 + a + b..p.len())?)?])
    } else if let Some(p) = patch.strip_prefix(b"ENDSLEY/BSDIFF43") {
        (size(p)?, vec![bz(p.get(8..).unwrap_or(&[]))?])
    } else {
        bail!("unknown format of patch");
    };
    let mut at = vec![0usize; streams.len()];
    let mut take = |stream: usize, n: usize| -> Result<&[u8]> {
        let s = stream.min(streams.len() - 1);
        let b = streams[s].get(at[s]..at[s].saturating_add(n)).context("the patch ends too early")?;
        at[s] += n;
        Ok(b)
    };
    let mut new: Vec<u8> = Vec::new();
    let mut pos = 0i64;
    while new.len() < len {
        let c = take(0, 24)?;
        let (add, extra, seek) = (size(c)?, size(&c[8..])?, int(&c[16..])?);
        if new.len() + add + extra > len {
            bail!("the patch doesn't fit");
        }
        for (i, d) in take(1, add)?.iter().enumerate() {
            let o = usize::try_from(pos + i as i64).ok().and_then(|p| old.get(p)).copied().unwrap_or(0);
            new.push(d.wrapping_add(o));
        }
        new.extend(take(2, extra)?);
        pos = pos.checked_add(add as i64).and_then(|p| p.checked_add(seek)).context("the patch has a wrong size")?;
    }
    Ok(new)
}

/// A file from the Nexus was installed: when a collection was waiting for it, and it was the last
/// one, applies the rest of what its author chose. Returns what to tell the user.
pub fn arrived(game: &Game, source: &NexusSource) -> Option<String> {
    let c = waiting(game, source.mod_id, source.file_id)?;
    let problems = match got(game, &c.slug, source.file_id) {
        Ok(false) => return None,
        Ok(true) => load(game, &c).map_or_else(|e| vec![format!("{e:#}")], |m| finish(game, &m, &c.slug)),
        Err(e) => vec![format!("{e:#}")],
    };
    Some(if problems.is_empty() { tr!("{} is complete.", "{} está completa.", c.name) } else { format!("{}:\n{}", c.name, problems.join("\n")) })
}

/// Mods that the installed revision brought and the new one doesn't have.
pub fn dropped(game: &Game, slug: &str, c: &Collection) -> Vec<String> {
    let recs = records::load(game.steam.appid);
    let Some(old) = recs.collections.iter().find(|o| o.slug == slug) else { return Vec::new() };
    let gone = |d: &str, id: u64| old.files.iter().any(|f| f.0 == d && f.1 == id) && !c.items.iter().any(|i| i.mod_id == id);
    let elsewhere = |id: u64| recs.collections.iter().any(|o| o.slug != slug && o.files.iter().any(|f| f.1 == id));
    crate::mods::list(game).into_iter().filter(|m| m.enabled && m.nexus_key.as_ref().is_some_and(|(d, id)| gone(d, *id) && !elsewhere(*id))).map(|m| m.id).collect()
}

/// Of the mods to download, the ones that take the place of a version from the revision before.
/// Not when a mod has several files: the others would leave with it.
pub fn replaced(game: &Game, slug: &str, c: &Collection, missing: &[Item]) -> BTreeSet<u64> {
    let recs = records::load(game.steam.appid);
    let Some(old) = recs.collections.iter().find(|o| o.slug == slug) else { return BTreeSet::new() };
    let once = |id: u64| old.files.iter().filter(|f| f.1 == id).count() == 1 && c.items.iter().filter(|i| i.mod_id == id).count() == 1;
    missing.iter().map(|i| i.mod_id).filter(|id| once(*id)).collect()
}

/// Installed collections with a newer revision on the site, and its number.
pub fn newer(game: &Game) -> Vec<(Installed, u64)> {
    let all = records::load(game.steam.appid).collections;
    all.into_iter().filter_map(|c| {
        let n = crate::collections::latest(&c.domain, &c.slug).inspect_err(|e| crate::log::line(&format!("collection {}: {e:#}", c.slug))).ok()?;
        (n > c.revision).then_some((c, n))
    }).collect()
}

/// Writes in the game's record that the collection is being installed.
pub fn begin(game: &Game, new: Installed) -> Result<()> {
    let _lock = records::lock(game.steam.appid)?;
    let mut recs = records::load(game.steam.appid);
    recs.collections.retain(|c| c.slug != new.slug);
    recs.collections.push(new);
    records::save(game.steam.appid, &recs)
}

/// A file of the collection was installed. Returns whether it was the last one.
pub fn got(game: &Game, slug: &str, file_id: u64) -> Result<bool> {
    let _lock = records::lock(game.steam.appid)?;
    let mut recs = records::load(game.steam.appid);
    let Some(c) = recs.collections.iter_mut().find(|c| c.slug == slug) else { return Ok(false) };
    c.got.insert(file_id);
    let last = c.pending && c.files.iter().all(|f| c.got.contains(&f.2));
    records::save(game.steam.appid, &recs)?;
    Ok(last)
}

#[derive(Default)]
pub struct Report {
    pub done: usize,
    /// Names of the mods that weren't downloaded or installed, with the reason.
    pub failed: Vec<String>,
    /// Waiting for the user's answer.
    pub stopped: Vec<(Downloaded, anyhow::Error)>,
    pub problems: Vec<String>,
}

/// Downloads and installs everything, for Premium accounts. `fresh`: mods whose version from
/// before goes away.
pub fn download_all(game: &Game, items: &[Item], of: Option<(&Manifest, &str)>, fresh: &BTreeSet<u64>, step: &dyn Fn(String), changed: &dyn Fn()) -> Report {
    let mut r = Report::default();
    for (n, i) in items.iter().enumerate() {
        step(tr!("Installing {} ({}/{})…", "Instalando {} ({}/{})…", i.name, n + 1, items.len()));
        let link = nexus::NxmLink { domain: i.domain.clone(), mod_id: i.mod_id, file_id: i.file_id, key: None, expires: None };
        let id = downloads::add(game.steam.appid, &game.steam.name, link);
        let dl = match downloads::run(id, changed) {
            Ok(d) => d,
            Err(e) => {
                r.failed.push(format!("{}: {e:#}", i.name));
                continue;
            }
        };
        let fresh = fresh.contains(&i.mod_id);
        let installed = match of {
            Some((m, _)) => install(game, m, &dl.path, &dl.mod_name, &dl.source, fresh),
            None => install::install_archive(game, &dl.path, Some(dl.mod_name.clone()), Some(dl.source.clone()), &How { fresh, ..Default::default() }),
        };
        match installed {
            Ok(rec) => {
                downloads::installed(&dl.path);
                r.done += 1;
                r.problems.extend(rec.warning.map(|w| format!("{}: {w}", rec.name)));
                if let Some((_, slug)) = of
                    && let Err(e) = got(game, slug, i.file_id)
                {
                    r.problems.push(format!("{}: {e:#}", i.name));
                }
            }
            Err(e) if e.is::<Choose>() || e.is::<install::Conflict>() || e.is::<crate::reloaded::Needs>() => r.stopped.push((dl, e)),
            Err(e) => r.failed.push(format!("{}: {e:#}", i.name)),
        }
    }
    // With something missing it goes on waiting: opening the collection again resumes it.
    if let Some((m, slug)) = of
        && r.failed.is_empty()
        && r.stopped.is_empty()
    {
        step(tr!("Applying the author's choices…", "Aplicando as escolhas do autor…"));
        r.problems.extend(finish(game, m, slug));
    }
    r
}

/// The collection that is waiting for this file, if there is one.
pub fn waiting(game: &Game, mod_id: u64, file_id: u64) -> Option<Installed> {
    records::load(game.steam.appid).collections.into_iter().find(|c| c.pending && c.files.iter().any(|f| f.1 == mod_id && f.2 == file_id))
}

/// Once every mod is there: the files the author put in the archive, which mod wins and the
/// plugins. Returns what didn't work.
pub fn finish(game: &Game, m: &Manifest, slug: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut note = |what: &str, r: Result<()>| {
        if let Err(e) = r {
            problems.push(format!("{what}: {e:#}"));
        }
    };
    let there: Vec<String> = records::load(game.steam.appid).mods.into_iter().map(|r| r.name).collect();
    for i in m.order() {
        let e = &m.mods[i];
        let Some(file) = &e.bundled else { continue };
        if there.contains(&e.name) {
            continue;
        }
        let at = m.dir.join("bundled").join(file);
        let r = if install::is_plain_name(file) && at.exists() { put(game, m, e, &at, &e.name, None, false).map(|_| ()) } else { Err(anyhow::anyhow!("{}", tr!("not in the archive", "não está no arquivo"))) };
        note(&e.name, r);
    }
    if game.loader == Loader::Files {
        note(&tr!("order of the mods", "ordem dos mods"), order(game, m));
    }
    if plugins::kind(game).is_some() && !(m.plugins.is_empty() && m.after.is_empty()) {
        note("plugins", arrange_plugins(game, m));
    }
    let done = || -> Result<()> {
        let _lock = records::lock(game.steam.appid)?;
        let mut recs = records::load(game.steam.appid);
        recs.collections.iter_mut().filter(|c| c.slug == slug).for_each(|c| c.pending = false);
        records::save(game.steam.appid, &recs)
    };
    note(&tr!("record", "registro"), done());
    problems
}

fn order(game: &Game, m: &Manifest) -> Result<()> {
    let recs = records::load(game.steam.appid);
    let of = |e: &Entry| {
        recs.mods.iter().find(|r| match &r.nexus {
            Some(n) => e.bundled.is_none() && n.mod_id == e.mod_id && n.domain.eq_ignore_ascii_case(&e.domain),
            None => e.bundled.is_some() && r.name == e.name,
        })
    };
    let mut ids: Vec<String> = Vec::new();
    // Of a mod with several files, the last one says the place.
    for id in m.order().into_iter().rev().filter_map(|i| of(&m.mods[i])).map(crate::mods::id_of) {
        if !ids.contains(&id) {
            ids.insert(0, id);
        }
    }
    crate::order::set(game, &ids)
}

fn arrange_plugins(game: &Game, m: &Manifest) -> Result<()> {
    let now = plugins::list(game)?;
    for p in &now {
        if let Some((_, on)) = m.plugins.iter().find(|(n, _)| n.eq_ignore_ascii_case(&p.name)).filter(|(_, on)| *on != p.active && !p.fixed) {
            plugins::set_active(game, &p.name, *on)?;
        }
    }
    // LOOT first, then what the author wants different.
    let sorted_by_loot = plugins::sort(game).map(|_| ());
    let Some(list) = plugins::order(game) else { return sorted_by_loot };
    let at = |n: &str| list.iter().position(|(p, _)| p.eq_ignore_ascii_case(n));
    let pairs: Vec<(usize, usize)> = m.after.iter().flat_map(|(n, after)| after.iter().filter_map(|a| Some((at(a)?, at(n)?))).collect::<Vec<_>>()).filter(|(a, b)| a != b).collect();
    if !pairs.is_empty() {
        let new: Vec<(String, bool)> = sorted(list.len(), &pairs, |i| i).into_iter().map(|i| list[i].clone()).collect();
        if new != list {
            plugins::set_order(game, &new)?;
        }
    }
    sorted_by_loot
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_decide_the_order() {
        let v = serde_json::json!({"info": {"domainName": "Skyrim"}, "mods": [
            {"name": "a", "source": {"type": "nexus", "modId": 1, "fileId": 10, "md5": "aa"}, "phase": 1},
            {"name": "b", "source": {"type": "nexus", "modId": 2, "fileId": 20, "logicalFilename": "B"}},
            {"name": "c", "source": {"type": "bundle", "fileExpression": "C files"}},
            {"name": "d", "source": {"type": "nexus", "modId": 4, "fileId": 40, "tag": "dd"}}],
            "modRules": [{"type": "before", "source": {"tag": "dd"}, "reference": {"logicalFileName": "B"}},
                {"type": "after", "source": {"fileExpression": "C files"}, "reference": {"fileMD5": "aa"}},
                {"type": "requires", "source": {"tag": "dd"}, "reference": {"fileMD5": "aa"}},
                {"type": "after", "source": {"tag": "gone"}, "reference": {"fileMD5": "aa"}}]});
        let m = parse(&v);
        let names: Vec<&str> = m.order().into_iter().map(|i| m.mods[i].name.as_str()).collect();
        assert_eq!(names, ["d", "b", "a", "c"]);
        assert_eq!((m.mods[0].domain.as_str(), m.mods[2].bundled.as_deref()), ("skyrim", Some("C files")));
        // A circle doesn't lose anything.
        assert_eq!(sorted(3, &[(0, 1), (1, 0)], |i| i), [2, 0, 1]);
    }

    #[test]
    fn patches_in_both_formats() {
        use std::io::Write;
        let bz = |b: &[u8]| {
            let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
            e.write_all(b).unwrap();
            e.finish().unwrap()
        };
        let int = |n: i64| ((n.unsigned_abs()) | if n < 0 { 1 << 63 } else { 0 }).to_le_bytes();
        // "hello world" → "hellO!world": 5 bytes with a difference, one new, skip one, 5 equal.
        let old = b"hello world";
        let control = [int(5), int(1), int(1), int(5), int(0), int(-3)].concat();
        let diff = [0, 0, 0, 0, b'O'.wrapping_sub(b'o'), 0, 0, 0, 0, 0];
        let (c, d, x) = (bz(&control), bz(&diff), bz(b"!"));
        let v40 = [b"BSDIFF40".as_slice(), &int(c.len() as i64), &int(d.len() as i64), &int(11), &c, &d, &x].concat();
        assert_eq!(bspatch(old, &v40).unwrap(), b"hellO!world");
        let mixed = [&control[..24], &diff[..5], b"!", &control[24..], &diff[5..]].concat();
        let v43 = [b"ENDSLEY/BSDIFF43".as_slice(), &int(11), &bz(&mixed)].concat();
        assert_eq!(bspatch(old, &v43).unwrap(), b"hellO!world");
        for bad in [&v40[..30], b"BSDIFF40", b"nothing", &[b"ENDSLEY/BSDIFF43".as_slice(), &int(-1)].concat()] {
            assert!(bspatch(old, bad).is_err());
        }
    }
}
