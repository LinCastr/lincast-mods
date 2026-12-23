//! Installs the mod loader (MelonLoader or BepInEx) in Unity games running through Proton.

use crate::deploy::{Deploy, Names, exists};
use crate::games::{Loader, detect_loader};
use crate::records::{self, LoaderRecord, Records};
use crate::steam::{self, SteamGame};
use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Windows Unity game (runs through Proton). `il2cpp` = compiled to C++ (GameAssembly.dll);
/// otherwise Mono. This decides which BepInEx fits.
#[derive(Debug, Clone)]
pub struct UnityGame {
    pub steam: SteamGame,
    pub il2cpp: bool,
}

pub fn unity_kind(dir: &Path) -> Option<bool> {
    let has_exe = fs::read_dir(dir).ok()?.flatten().any(|e| {
        e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))
    });
    if !has_exe {
        return None;
    }
    if dir.join("GameAssembly.dll").is_file() {
        return Some(true);
    }
    if dir.join("UnityPlayer.dll").is_file() {
        return Some(false);
    }
    // Old Unity (no UnityPlayer.dll): <Game>_Data/Managed/UnityEngine.dll.
    fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let p = e.path();
        let is_data = p.is_dir() && e.file_name().to_string_lossy().ends_with("_Data");
        if is_data && p.join("il2cpp_data").is_dir() {
            Some(true)
        } else if is_data && p.join("Managed/UnityEngine.dll").is_file() {
            Some(false)
        } else {
            None
        }
    })
}

/// Installed Unity games that don't have a loader yet.
pub fn unity_games_without_loader() -> Vec<UnityGame> {
    crate::games::installed()
        .into_iter()
        .filter(|g| crate::games::detect_loader(&g.dir).is_none())
        .filter_map(|g| unity_kind(&g.dir).map(|il2cpp| UnityGame { steam: g, il2cpp }))
        .collect()
}

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(concat!("lincast-mods/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(std::time::Duration::from_secs(15))
        .build()
}

/// Asset of a GitHub repository's latest release whose name satisfies `pick`.
fn github_asset(repo: &str, tag: Option<&str>, pick: impl Fn(&str) -> bool) -> Result<(String, String)> {
    let url = match tag {
        Some(t) => format!("https://api.github.com/repos/{repo}/releases/tags/{t}"),
        None => format!("https://api.github.com/repos/{repo}/releases/latest"),
    };
    let v: serde_json::Value = agent().get(&url).call().context(tr!("couldn't reach GitHub", "falha ao consultar o GitHub"))?.into_json()?;
    v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|a| {
            let name = a["name"].as_str()?;
            let url = a["browser_download_url"].as_str()?;
            pick(name).then(|| (name.to_string(), url.to_string()))
        })
        .ok_or_else(|| anyhow!("{}", tr!("couldn't find the right file in the latest release of {repo}", "não achei o arquivo certo na versão mais nova de {repo}")))
}

/// Newest BepInEx 6 "bleeding edge" build (the page lists newest first). Recent
/// IL2CPP games need it; the pre.2 on GitHub is old.
fn bepinex_be(il2cpp: bool) -> Result<(String, String)> {
    let kind = if il2cpp { "IL2CPP" } else { "Mono" };
    let html = agent()
        .get("https://builds.bepinex.dev/projects/bepinex_be")
        .call()
        .context(tr!("couldn't reach builds.bepinex.dev", "falha ao consultar builds.bepinex.dev"))?
        .into_string()?;
    let needle = format!("BepInEx-Unity.{kind}-win-x64-");
    let href = html
        .split("href=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .find(|h| h.contains(&needle) && h.ends_with(".zip"))
        .ok_or_else(|| anyhow!("{}", tr!("couldn't find the BepInEx 6 {kind} build", "não achei a build do BepInEx 6 {kind}")))?;
    let name = href.rsplit('/').next().unwrap_or("bepinex.zip").replace("%2B", "+");
    Ok((name, format!("https://builds.bepinex.dev{href}")))
}

fn pick_download(loader: Loader, il2cpp: bool) -> Result<(String, String)> {
    match loader {
        Loader::MelonLoader => github_asset("LavaGang/MelonLoader", None, |n| n == "MelonLoader.x64.zip"),
        Loader::BepInEx if !il2cpp => {
            github_asset("BepInEx/BepInEx", None, |n| n.starts_with("BepInEx_win_x64_") && n.ends_with(".zip"))
        }
        Loader::BepInEx => bepinex_be(true).or_else(|_| {
            github_asset("BepInEx/BepInEx", Some("v6.0.0-pre.2"), |n| {
                n == "BepInEx-Unity.IL2CPP-win-x64-6.0.0-pre.2.zip"
            })
        }),
        Loader::Smapi | Loader::Files => bail!("{}", tr!("SMAPI has its own installer (smapi.io)", "o SMAPI tem instalador próprio (smapi.io)")),
    }
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| steam::home().join(".cache"))
        .join("lincast-mods/loaders")
}

/// Downloads (or reuses from the cache) the loader and puts it in the game folder.
/// Returns the name of the installed archive (with the version).
pub fn install(game: &SteamGame, loader: Loader, il2cpp: bool, mut progress: impl FnMut(u64, u64)) -> Result<String> {
    let (name, url) = pick_download(loader, il2cpp)?;
    let dest_dir = cache_dir();
    fs::create_dir_all(&dest_dir)?;
    let file = dest_dir.join(&name);
    if !file.is_file() {
        let resp = agent().get(&url).call().with_context(|| tr!("couldn't download {name}", "falha ao baixar {name}"))?;
        let total: u64 = resp.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
        let part = dest_dir.join(format!("{name}.part"));
        let mut out = fs::File::create(&part)?;
        let mut reader = resp.into_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            progress(done, total);
        }
        out.flush()?;
        fs::rename(&part, &file)?;
    }
    let tmp = crate::install::TempDir::new()?;
    crate::install::extract(&file, &tmp.0).with_context(|| tr!("extracting {name}", "extraindo {name}"))?;
    place(game, loader, &tmp.0, &name)?;
    Ok(name)
}

/// Folders a loader brings or creates on the first run.
const LOADER_DIRS: [&str; 6] = ["BepInEx", "MelonLoader", "Mods", "Plugins", "UserLibs", "UserData"];

/// Copies the extracted loader into the game folder and records its files, keeping the game's
/// own file where one is replaced and the settings of a loader that was already there.
pub fn place(game: &SteamGame, loader: Loader, src: &Path, name: &str) -> Result<()> {
    let _lock = records::lock(game.appid)?;
    let mut recs = records::load(game.appid);
    let tx = place_in(&game.dir, &mut recs, loader, src, name)?;
    records::save(game.appid, &recs)?;
    tx.commit();
    Ok(())
}

fn place_in(dir: &Path, recs: &mut Records, loader: Loader, src: &Path, name: &str) -> Result<Deploy> {
    let first = detect_loader(dir).is_none();
    let mut rec = recs.loader.take().unwrap_or_else(|| LoaderRecord {
        name: String::new(),
        files: Vec::new(),
        dirs: LOADER_DIRS.iter().filter(|d| !exists(&dir.join(d))).map(|d| d.to_string()).collect(),
    });
    rec.name = name.to_string();
    let mut tx = Deploy::new(dir);
    let mut names = Names::new(dir);
    let mut files = Vec::new();
    crate::install::walk(src, &mut files);
    for f in &files {
        let rel = names.fit(f.strip_prefix(src)?);
        let (dst, key) = (dir.join(&rel), rel.to_string_lossy().to_string());
        if exists(&dst) {
            if rel.starts_with("BepInEx/config") {
                continue;
            }
            if first && !rec.files.contains(&key) {
                let kept = recs.keep_path(&key);
                tx.move_to(&dst, &dir.join(&kept))?;
                recs.originals.insert(key.clone(), kept);
            }
        }
        tx.copy(f, &dst)?;
        if !rec.files.contains(&key) {
            rec.files.push(key);
        }
    }
    // BepInEx only creates plugins/ when the game starts; creating it now lets the app list and install.
    tx.mkdirs(&dir.join(loader.mods_dir()))?;
    recs.loader = Some(rec);
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loader_keeps_the_games_file_and_the_users_config() {
        let base = std::env::temp_dir().join(format!("lincast-loader-{}", std::process::id()));
        let (game, src) = (base.join("game"), base.join("src"));
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(src.join("BepInEx/config")).unwrap();
        fs::create_dir_all(src.join("BepInEx/core")).unwrap();
        fs::write(game.join("Winhttp.dll"), "the game's").unwrap();
        for f in ["winhttp.dll", "BepInEx/core/b.dll", "BepInEx/config/BepInEx.cfg"] {
            fs::write(src.join(f), "1").unwrap();
        }
        let mut recs = Records::default();
        place_in(&game, &mut recs, Loader::BepInEx, &src, "v1.zip").unwrap().commit();
        let kept = recs.originals["Winhttp.dll"].clone();
        assert_eq!(fs::read_to_string(game.join(&kept)).unwrap(), "the game's");
        assert_eq!(fs::read_to_string(game.join("Winhttp.dll")).unwrap(), "1");
        assert!(!game.join("winhttp.dll").exists() && game.join("BepInEx/plugins").is_dir());
        let l = recs.loader.as_ref().unwrap();
        assert_eq!((l.name.as_str(), l.files.len()), ("v1.zip", 3));
        assert!(l.dirs.contains(&"BepInEx".to_string()));

        // A newer version keeps the edited config and still knows the game's own file.
        fs::write(game.join("BepInEx/config/BepInEx.cfg"), "mine").unwrap();
        fs::write(src.join("winhttp.dll"), "2").unwrap();
        place_in(&game, &mut recs, Loader::BepInEx, &src, "v2.zip").unwrap().commit();
        assert_eq!(fs::read_to_string(game.join("BepInEx/config/BepInEx.cfg")).unwrap(), "mine");
        assert_eq!(recs.originals.len(), 1);
        assert_eq!(recs.originals["Winhttp.dll"], kept);
        assert!(recs.loader.unwrap().dirs.contains(&"BepInEx".to_string()));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn detects_unity() {
        let base = std::env::temp_dir().join(format!("lincast-unity-{}", std::process::id()));
        let (mono, il2, old, nat) = (base.join("mono"), base.join("il2"), base.join("old"), base.join("nat"));
        for d in [&mono, &il2, &old.join("Jogo_Data/Managed"), &nat] {
            fs::create_dir_all(d).unwrap();
        }
        for (d, f) in [(&mono, "UnityPlayer.dll"), (&il2, "GameAssembly.dll"), (&old.join("Jogo_Data/Managed"), "UnityEngine.dll"), (&nat, "UnityPlayer.so")] {
            fs::write(d.join(f), "").unwrap();
        }
        for d in [&mono, &il2, &old] {
            fs::write(d.join("Jogo.exe"), "").unwrap();
        }
        assert_eq!(unity_kind(&mono), Some(false));
        assert_eq!(unity_kind(&il2), Some(true));
        assert_eq!(unity_kind(&old), Some(false));
        assert_eq!(unity_kind(&nat), None, "a native Linux game is left out");
        fs::remove_dir_all(base).unwrap();
    }
}
