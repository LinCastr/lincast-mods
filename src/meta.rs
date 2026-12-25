//! Mod icons and Nexus info (current version, picture), cached on disk.
//!
//! Icons come from the mod folder (`icon.png`, shipped by Thunderstore packages) or from
//! the mod's main picture on the Nexus. Both are shrunk to 64×64 PNGs in
//! ~/.cache/lin-mods/icons, so a list of a hundred mods stays light.

use crate::steam;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// How long Nexus info is reused before asking again.
const INFO_TTL_SECS: u64 = 6 * 3600;
const ICON_PX: u32 = 64;

pub fn cache_root() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| steam::home().join(".cache"))
        .join("lin-mods")
}

pub fn icons_dir() -> PathBuf {
    cache_root().join("icons")
}

/// Cached icon of a Nexus mod (may not exist yet).
pub fn nexus_icon(domain: &str, mod_id: u64) -> PathBuf {
    icons_dir().join(format!("nexus-{domain}-{mod_id}.png"))
}

/// Cached icon made from a mod's own `icon.png` (key: path + modification time,
/// so a new version of the mod gets a new icon).
pub fn local_icon(src: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    if let Ok(t) = fs::metadata(src).and_then(|m| m.modified()) {
        t.hash(&mut h);
    }
    icons_dir().join(format!("local-{:016x}.png", h.finish()))
}

/// Shrinks any image (png/jpg/webp/gif) to a square 64×64 PNG, cropping the middle.
pub fn make_thumbnail(bytes: &[u8], out: &Path) -> Result<()> {
    let img = image::load_from_memory(bytes).context("unreadable image")?;
    let thumb = img.resize_to_fill(ICON_PX, ICON_PX, image::imageops::FilterType::Triangle);
    fs::create_dir_all(out.parent().unwrap())?;
    let tmp = out.with_extension("png.tmp");
    thumb.save_with_format(&tmp, image::ImageFormat::Png)?;
    fs::rename(&tmp, out)?;
    Ok(())
}

pub fn ensure_local_icon(src: &Path) -> Option<PathBuf> {
    let out = local_icon(src);
    if out.is_file() {
        return Some(out);
    }
    let bytes = fs::read(src).ok()?;
    make_thumbnail(&bytes, &out).ok()?;
    Some(out)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NexusInfo {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub picture: Option<String>,
    #[serde(default)]
    pub fetched: u64,
    /// The files of its page, for the mods whose file is known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PageFile>,
}

/// A file of a mod's page.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PageFile {
    pub id: u64,
    /// The files that take the place of each other, version after version, are of the same group.
    pub group: u64,
    pub date: u64,
    pub version: String,
    /// Taken off the page, or put among the old ones.
    pub old: bool,
    pub main: bool,
}

impl NexusInfo {
    pub fn has_file(&self, id: u64) -> bool {
        self.files.iter().any(|f| f.id == id)
    }

    /// The file of the page that took the place of this one.
    fn next(&self, id: u64) -> Option<&PageFile> {
        let mine = self.files.iter().find(|f| f.id == id)?;
        let later = || self.files.iter().filter(|f| !f.old && f.date > mine.date);
        let same = later().filter(|f| f.group == mine.group && f.group != 0).max_by_key(|f| f.date);
        // The author put the new one apart: only when there is no doubt about which it is.
        let mut mains = later().filter(|f| f.main && mine.old);
        same.or_else(|| mains.next().filter(|_| mains.next().is_none()))
    }

    /// The version to update this mod to. By its file, when it is known: the number on the page can change
    /// without a new file, and a page can have several files, each with its own number.
    pub fn newer(&self, m: &crate::mods::Mod) -> Option<String> {
        let page = self.version.as_deref();
        match m.nexus.as_ref().filter(|n| self.has_file(n.file_id)) {
            Some(n) => self.next(n.file_id).map(|f| if f.version.is_empty() { page.unwrap_or("?").into() } else { f.version.clone() }),
            None => page.filter(|p| m.version.as_deref().is_some_and(|v| crate::nexus::is_newer(p, v))).map(String::from),
        }
    }
}

/// What the Nexus says about this mod, when it was asked.
pub fn of<'a>(info: &'a HashMap<String, NexusInfo>, m: &crate::mods::Mod) -> Option<&'a NexusInfo> {
    m.nexus_key.as_ref().and_then(|(d, id)| info.get(&info_key(d, *id)))
}

fn info_path() -> PathBuf {
    cache_root().join("nexus-info.json")
}

pub fn load_info() -> HashMap<String, NexusInfo> {
    fs::read_to_string(info_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_info(map: &HashMap<String, NexusInfo>) {
    let p = info_path();
    let _ = fs::create_dir_all(p.parent().unwrap());
    if let Ok(s) = serde_json::to_string(map) {
        let _ = fs::write(p, s);
    }
}

pub fn info_key(domain: &str, mod_id: u64) -> String {
    format!("{domain}/{mod_id}")
}

pub fn is_fresh(info: &NexusInfo) -> bool {
    crate::records::now().saturating_sub(info.fetched) < INFO_TTL_SECS
}

/// Downloads the Nexus picture and stores the thumbnail. Plain GET, no API key.
pub fn fetch_nexus_icon(url: &str, out: &Path) -> Result<()> {
    let resp = ureq::AgentBuilder::new()
        .user_agent(concat!("lin-mods/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(std::time::Duration::from_secs(15))
        .build()
        .get(url)
        .call()?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader().take(20 * 1024 * 1024), &mut bytes)?;
    make_thumbnail(&bytes, out)
}

use std::io::Read as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_go_by_the_file() {
        let f = |id, group, old, main| PageFile { id, group, date: id, version: format!("v{id}"), old, main };
        let info = |files| NexusInfo { version: Some("9.0".into()), files, ..Default::default() };
        let have = |id| {
            let mut m = crate::mods::Mod::bare("Mod");
            m.version = Some("1.0".into());
            m.nexus = Some(crate::records::NexusSource { domain: "witcher3".into(), mod_id: 1, file_id: id, version: None });
            m
        };
        // The page's number changed, the file didn't.
        assert_eq!(info(vec![f(1, 7, false, true)]).newer(&have(1)), None);
        // An extra file doesn't follow the main one.
        let two = info(vec![f(1, 7, true, true), f(2, 8, false, false), f(3, 7, false, true)]);
        assert_eq!(two.newer(&have(1)).as_deref(), Some("v3"));
        assert_eq!(two.newer(&have(2)), None);
        assert_eq!(two.newer(&have(3)), None);
        // Put apart by the author: one main file is clear, two aren't.
        assert_eq!(info(vec![f(1, 7, true, false), f(4, 9, false, true)]).newer(&have(1)).as_deref(), Some("v4"));
        assert_eq!(info(vec![f(1, 7, true, false), f(4, 9, false, true), f(5, 10, false, true)]).newer(&have(1)), None);
        // A file that the page doesn't know: by the number.
        assert_eq!(info(vec![f(3, 7, false, true)]).newer(&have(99)).as_deref(), Some("9.0"));
    }

    #[test]
    fn square_thumbnail() {
        let dir = std::env::temp_dir().join(format!("lin-mods-thumb-{}", std::process::id()));
        let src = image::RgbaImage::from_pixel(300, 100, image::Rgba([200, 30, 30, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(src)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let out = dir.join("t.png");
        make_thumbnail(&png, &out).unwrap();
        let t = image::open(&out).unwrap();
        assert_eq!((t.width(), t.height()), (64, 64));
        fs::remove_dir_all(dir).unwrap();
    }
}
