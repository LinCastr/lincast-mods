//! Record of what each mod installed, to uninstall without leftovers.
//! Kept in ~/.local/share/linmods/<appid>.json, outside the game folder.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NexusSource {
    pub domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    #[serde(default)]
    pub version: Option<String>,
}

/// Package installed from Thunderstore.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TsSource {
    pub namespace: String,
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    /// Paths relative to the game folder, always at the "enabled" location (e.g. `Mods/X.dll`,
    /// `Mods/Mod Folder`). A folder counts as one whole unit.
    pub files: Vec<String>,
    pub archive: String,
    #[serde(default)]
    pub nexus: Option<NexusSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thunderstore: Option<TsSource>,
    #[serde(default)]
    pub installed_at: u64,
    /// Files of this mod that a newer mod replaced → where this mod's copy is kept
    /// (`.linmods-replaced/<n>/...`, relative to the game folder).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replaced: BTreeMap<String, String>,
    /// Files the user turned off → where they are kept.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hidden: BTreeMap<String, String>,
    /// Disabled, in a game without a loader: the folder that holds its files meanwhile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off: Option<String>,
    /// Number the profiles know it by, which updates keep. 0 until a profile needs it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub uid: u64,
    /// Install warning (e.g. mod made for another loader). Not saved.
    #[serde(skip)]
    pub warning: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Records {
    #[serde(default)]
    pub mods: Vec<Record>,
    /// The mod loader, when the app installed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<LoaderRecord>,
    /// The game's own files that the loader replaced → where they are kept.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub originals: BTreeMap<String, String>,
    /// Files that mods created while the game ran.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub generated: BTreeSet<String>,
    /// The game's .ini was changed so that it uses the mods' loose files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loose: Option<crate::bethesda::Loose>,
    /// What the app put in the game's own list of mods: modules (Baldur's Gate 3) or folders (`folders`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listed: Vec<String>,
    /// The app made that list (Kingdom Come).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub order_file: bool,
    /// Scripts of The Witcher 3 that the app joined, and the folders whose changes are in them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub joined: crate::join::Joined,
    /// Files of Hades that have the changes of the mods in them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub edited: BTreeMap<String, crate::hades::Edited>,
    /// The user doesn't want them joined.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apart: bool,
    /// The update of the game that the files kept in `originals` are of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// The order of the plugins, and which were on, before LOOT sorted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_sort: Option<Vec<(String, bool)>>,
    /// Programs the user added to the "Tools" tab.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<crate::tools::Tool>,
    /// Nexus collections installed in the game.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collections: Vec<crate::curated::Installed>,
    /// Profile in use; empty until it is named.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// The profiles that aren't in use.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, crate::profiles::Profile>,
    /// Settings and saves of the profile in use.
    #[serde(default, skip_serializing_if = "crate::sets::Own::is_shared")]
    pub own: crate::sets::Own,
    /// Groups and notes of the list.
    #[serde(default, skip_serializing_if = "crate::labels::Labels::is_empty")]
    pub labels: crate::labels::Labels,
    /// Looking for the mod behind a problem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hunt: Option<crate::hunt::Hunt>,
    /// Numbers the kept copies: the highest one is the last to be replaced.
    #[serde(default)]
    pub kept: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoaderRecord {
    /// Archive it came from (with the version).
    pub name: String,
    pub files: Vec<String>,
    /// Loader folders that didn't exist before it: they go away with it.
    #[serde(default)]
    pub dirs: Vec<String>,
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::steam::home().join(".local/share"))
        .join("linmods")
}

fn path(appid: u32) -> PathBuf {
    data_dir().join(format!("{appid}.json"))
}

/// Held while a game's files and record change, so two installs at once (two downloads, or
/// the window and the command line) don't overwrite each other's record.
pub fn lock(appid: u32) -> Result<fs::File> {
    fs::create_dir_all(data_dir())?;
    let p = data_dir().join(format!("{appid}.lock"));
    let f = fs::File::create(&p).with_context(|| tr!("opening {}", "abrindo {}", p.display()))?;
    f.lock()?;
    Ok(f)
}

/// Paths in a record are used only when they stay inside the game folder: relative, with no
/// "..", "." or empty part (a broken or edited record must not touch anything else).
pub fn is_safe(rel: &str) -> bool {
    Path::new(rel).is_relative() && rel.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

pub fn load(appid: u32) -> Records {
    fs::read_to_string(path(appid))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(appid: u32, recs: &Records) -> Result<()> {
    let p = path(appid);
    fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(recs)?)?;
    fs::rename(&tmp, &p).with_context(|| tr!("saving {}", "salvando {}", p.display()))
}

impl Records {
    /// Record whose copy is the one in use at this path (the path itself or a folder
    /// containing it).
    pub fn owner(&self, rel: &str) -> Option<usize> {
        self.mods.iter().position(|r| {
            r.off.is_none() && !r.replaced.contains_key(rel) && !r.hidden.contains_key(rel) && r.files.iter().any(|f| f == rel || is_inside(rel, f))
        })
    }

    /// The installed record this one updates: the same mod on its site, or the same name, or
    /// exactly the same files. With a known site on both sides, the name alone is not enough.
    pub fn same_mod(&self, rec: &Record) -> Option<usize> {
        let sited = |r: &Record| r.nexus.is_some() || r.thunderstore.is_some();
        // Of ELDEN RING, many mods are only the tables, the texts or the events, which are joined.
        let joined = |f: &String| ["/regulation.bin", ".msgbnd.dcx", ".emevd.dcx"].iter().any(|e| f.to_lowercase().ends_with(e));
        let common = rec.files.iter().all(joined);
        let same_files = |r: &Record| !common && r.files.len() == rec.files.len() && r.files.iter().all(|f| rec.files.contains(f));
        self.mods.iter().position(|r| match (&r.nexus, &rec.nexus, &r.thunderstore, &rec.thunderstore) {
            (Some(a), Some(b), _, _) => a.mod_id == b.mod_id && a.domain.eq_ignore_ascii_case(&b.domain),
            (_, _, Some(a), Some(b)) => a.namespace.eq_ignore_ascii_case(&b.namespace) && a.name.eq_ignore_ascii_case(&b.name),
            _ => (r.name == rec.name && !(sited(r) && sited(rec))) || same_files(r),
        })
    }

    /// Adds a record. An update of the same mod joins the old record: files that only the old
    /// one had (an optional file from the same page) are still the mod's.
    pub fn put(&mut self, mut rec: Record) {
        let at = self.same_mod(&rec);
        if let Some(i) = at {
            let old = self.mods.remove(i);
            for f in old.files {
                if !rec.files.contains(&f) {
                    rec.files.push(f);
                }
            }
            for (f, kept) in old.replaced {
                rec.replaced.entry(f).or_insert(kept);
            }
            rec.hidden.extend(old.hidden);
            rec.uid = old.uid;
            rec.nexus = rec.nexus.or(old.nexus);
            rec.thunderstore = rec.thunderstore.or(old.thunderstore);
        }
        // The same folder under another name was replaced whole: it belongs to the new record.
        // Libraries in UserLibs/ are often shipped by several mods, and replaced files stay
        // with their mod.
        let new: std::collections::HashSet<&String> = rec.files.iter().collect();
        for r in self.mods.iter_mut().filter(|r| r.off.is_none()) {
            let covered = std::mem::take(&mut r.files);
            r.files = covered
                .into_iter()
                .filter(|f| is_shared_dir(f) || r.replaced.contains_key(f) || r.hidden.contains_key(f) || !new.contains(f) || rec.replaced.contains_key(f) || rec.hidden.contains_key(f))
                .collect();
        }
        // An update keeps its place in the order.
        let at = at.map_or(self.mods.len(), |i| i.min(self.mods.len()));
        self.mods.insert(at, rec);
        self.mods.retain(|r| !r.files.is_empty());
    }

    /// New place for a copy of `rel` that is about to be replaced.
    pub fn keep_path(&mut self, rel: &str) -> String {
        self.kept += 1;
        format!("{}/{:06}/{rel}", crate::deploy::KEPT, self.kept)
    }

    /// Takes the last kept copy of `rel` out of the records, to bring it back.
    pub fn take_kept(&mut self, rel: &str) -> Option<String> {
        let last = self.mods.iter_mut().filter(|r| r.replaced.contains_key(rel)).max_by_key(|r| r.replaced[rel].clone());
        match last {
            Some(r) => r.replaced.remove(rel),
            None => self.originals.remove(rel),
        }
        .filter(|k| is_safe(k))
    }
}

/// Is `rel` inside the folder `dir`?
pub fn is_inside(rel: &str, dir: &str) -> bool {
    rel.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

pub fn is_shared_dir(rel: &str) -> bool {
    let first = rel.split('/').next().unwrap_or("");
    first.eq_ignore_ascii_case("UserLibs")
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(name: &str, files: &[&str]) -> Record {
        Record { name: name.into(), files: files.iter().map(|f| f.to_string()).collect(), archive: String::new(), nexus: None, thunderstore: None, installed_at: 0, replaced: Default::default(), hidden: Default::default(), off: None, uid: 0, warning: None }
    }

    #[test]
    fn shared_library_does_not_drop_the_other_mod() {
        let mut r = Records::default();
        r.put(rec("A", &["Mods/A.dll", "UserLibs/L.dll"]));
        r.put(rec("B", &["Mods/B.dll", "UserLibs/L.dll"]));
        assert_eq!(r.mods.len(), 2);
        // Reinstalling A replaces only A.
        r.put(rec("A v2", &["Mods/A.dll", "UserLibs/L.dll"]));
        assert_eq!(r.mods.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["A v2", "B"]);
        assert_eq!(r.owner("Mods/Pasta/sub"), None);
    }

    #[test]
    fn the_same_name_on_two_sites_is_two_mods() {
        let mut nexus = rec("Better UI", &["Mods/A.dll"]);
        nexus.nexus = Some(NexusSource { domain: "g".into(), mod_id: 1, file_id: 1, version: None });
        let mut other = rec("Better UI", &["Mods/B.dll"]);
        other.nexus = Some(NexusSource { domain: "g".into(), mod_id: 2, file_id: 1, version: None });
        let mut ts = rec("Better UI", &["Mods/C.dll"]);
        ts.thunderstore = Some(TsSource { namespace: "o".into(), name: "Better_UI".into(), version: "1".into() });
        let mut r = Records::default();
        for m in [nexus.clone(), other, ts] {
            r.put(m);
        }
        assert_eq!(r.mods.len(), 3);
        // The Nexus page's optional file joins its record; so does a local file by name.
        nexus.files = vec!["Mods/Extra.dll".into()];
        r.put(nexus);
        assert_eq!(r.mods.len(), 3);
        assert_eq!(r.mods[0].files, ["Mods/Extra.dll", "Mods/A.dll"]);
    }

    #[test]
    fn records_from_older_versions_load() {
        let r: Records = serde_json::from_str(r#"{"mods":[{"name":"A","files":["Mods/A.dll"],"archive":"a.zip"}]}"#).unwrap();
        assert!(r.mods[0].replaced.is_empty() && r.loader.is_none() && r.kept == 0);
        for (p, ok) in [("Mods/A.dll", true), ("..", false), ("a/../b", false), ("/etc", false), ("", false), ("a//b", false)] {
            assert_eq!(is_safe(p), ok, "{p}");
        }
    }
}
