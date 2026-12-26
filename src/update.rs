//! Updating the app itself, from the releases on GitHub. Only the builds made for a release do
//! it (the release workflow sets LINMODS_RELEASE when compiling): a copy built from source or
//! installed by a package manager is updated by whoever installed it.

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// By its number, the repository answers under any name.
const API: &str = "https://api.github.com/repositories/1414533155/releases/latest";
/// The repository was called lincast-mods until 0.2.2, and lin-mods after that.
const DOWNLOADS: [&str; 3] = ["https://github.com/LinCastr/linmods/releases/download/", "https://github.com/LinCastr/lin-mods/releases/download/", "https://github.com/LinCastr/lincast-mods/releases/download/"];
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Seconds between two checks.
pub const EVERY: u64 = 20 * 3600;

/// Test builds can point to a server of their own.
fn test_server() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("LINMODS_UPDATE_SERVER").ok() } else { None }
}

/// The file to replace and the release's asset that replaces it. `None`: not a release build.
fn target() -> Option<(PathBuf, String)> {
    if option_env!("LINMODS_RELEASE").is_none() && test_server().is_none() {
        return None;
    }
    let arch = std::env::consts::ARCH;
    match appimage() {
        Some(p) => Some((p, format!("linmods-{arch}.AppImage"))),
        None => Some((program()?, format!("linmods-{arch}"))),
    }
}

/// The AppImage this program is running from. The variables alone aren't enough: a program
/// started by another AppImage inherits them.
pub fn appimage() -> Option<PathBuf> {
    let mount = PathBuf::from(std::env::var_os("APPDIR")?);
    let file = PathBuf::from(std::env::var_os("APPIMAGE")?);
    (std::env::current_exe().ok()?.starts_with(mount) && file.is_file()).then_some(file)
}

/// The file that starts this program. Inside an AppImage the program itself is in a folder that
/// is gone when it closes. And once the file is replaced with the app open (rebuild, update),
/// Linux calls it ".../linmods (deleted)": that name in the desktop entry made the system
/// send the links to another program, and here "Restart now" would find nothing to start.
pub fn program() -> Option<PathBuf> {
    if let Some(p) = appimage() {
        return Some(p);
    }
    let exe = std::env::current_exe().ok()?.into_os_string();
    Some(match exe.as_bytes().strip_suffix(b" (deleted)") {
        Some(p) => PathBuf::from(OsStr::from_bytes(p)),
        None => exe.into(),
    })
}

pub fn supported() -> bool {
    target().is_some()
}

#[derive(Debug, Clone, PartialEq)]
struct Release {
    version: String,
    url: String,
    sha256: String,
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let v: Vec<u64> = v.trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    v.try_into().ok()
}

/// The release, when it is newer than `current` and has the asset.
fn newer(v: &Value, current: &str, asset: &str, downloads: &[&str]) -> Result<Option<Release>> {
    let tag = v["tag_name"].as_str().context("GitHub: tag_name")?;
    let (new, old) = (numbers(tag).with_context(|| format!("GitHub: {tag}"))?, numbers(current).context("version")?);
    if new <= old {
        return Ok(None);
    }
    let a = v["assets"].as_array().into_iter().flatten().find(|a| a["name"] == asset).ok_or_else(|| anyhow!("{}", tr!("version {tag} has no {asset}", "a versão {tag} não tem {asset}")))?;
    let url = a["browser_download_url"].as_str().unwrap_or_default().to_string();
    let sha256 = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or_default().to_lowercase();
    if !downloads.iter().any(|d| url.starts_with(d)) || sha256.len() != 64 {
        bail!("{}", tr!("version {tag} can't be verified", "a versão {tag} não pode ser conferida"));
    }
    Ok(Some(Release { version: tag.trim_start_matches('v').to_string(), url, sha256 }))
}

/// Looks for a new version and puts it in the place of this one, which goes on running until
/// it is closed. Returns the new version.
pub fn run() -> Result<Option<String>> {
    let Some((file, asset)) = target() else {
        bail!("{}", tr!("this copy doesn't update itself: update it the way you installed it", "esta cópia não se atualiza sozinha: atualize do jeito que você instalou"));
    };
    let server = test_server();
    let (api, downloads) = match &server {
        Some(s) => (format!("{s}/latest"), vec![format!("{s}/")]),
        None => (API.to_string(), DOWNLOADS.map(String::from).to_vec()),
    };
    let downloads: Vec<&str> = downloads.iter().map(String::as_str).collect();
    let agent = crate::loaders::agent();
    let v: Value = agent.get(&api).timeout(Duration::from_secs(30)).call().map_err(|e| anyhow!(e.to_string())).context(tr!("couldn't reach GitHub", "falha ao falar com o GitHub"))?.into_json()?;
    // The file may already be newer than the program that is running.
    let installed = version_of(&file).unwrap_or_else(|| VERSION.to_string());
    let Some(r) = newer(&v, &installed, &asset, &downloads)? else {
        return Ok((installed != VERSION).then_some(installed));
    };
    let new = file.with_file_name(format!(".{}.new", file.file_name().context("path")?.to_string_lossy()));
    let result = fetch(&agent, &r, &new).and_then(|()| {
        // It has to start on this system before it takes the place of the one that does.
        if version_of(&new).as_deref() != Some(&r.version) {
            bail!("{}", tr!("version {} doesn't start on this system", "a versão {} não abre neste sistema", r.version));
        }
        fs::rename(&new, &file).with_context(|| file.display().to_string())
    });
    if result.is_err() {
        let _ = fs::remove_file(&new);
    }
    result?;
    Ok(Some(r.version))
}

fn fetch(agent: &ureq::Agent, r: &Release, to: &Path) -> Result<()> {
    let mut out = fs::File::create(to).with_context(|| tr!("can't write to {}", "não dá para gravar em {}", to.display()))?;
    let resp = agent.get(&r.url).call().map_err(|e| anyhow!(e.to_string())).context(tr!("couldn't download the file", "falha ao baixar o arquivo"))?;
    let mut reader = resp.into_reader().take(300 << 20);
    let (mut hash, mut buf) = (Sha256::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    if hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() != r.sha256 {
        bail!("{}", tr!("the download is damaged (its checksum is wrong)", "o download está corrompido (a soma de verificação não bate)"));
    }
    out.set_permissions(fs::Permissions::from_mode(0o755))?;
    out.sync_all()?;
    Ok(())
}

/// What this copy says to `--version`. The 0.2.2 updater only takes a program that still says it is
/// lincast-mods, and asks while the file has the name of the download (`.lincast-mods-….new`).
pub fn name_and_version() -> String {
    let file = appimage().or_else(|| std::env::args_os().next().map(PathBuf::from));
    let name = file.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let old = ["lincast-mods", "lin-mods"].into_iter().find(|o| name.starts_with(&format!(".{o}")) && name.ends_with(".new"));
    format!("{} {VERSION}", old.unwrap_or("linmods"))
}

/// What a copy of the program says to `--version`.
fn version_of(p: &Path) -> Option<String> {
    let out = when_free(|| Command::new(p).arg("--version").output()).ok().filter(|o| o.status.success())?;
    String::from_utf8_lossy(&out.stdout).trim().strip_prefix("linmods ").map(String::from)
}

/// Runs a file that was just written. Linux refuses while any process has it open for writing,
/// and one started by another thread at the wrong moment holds a copy of our handle for an instant.
pub fn when_free<T>(mut run: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..50 {
        match run() {
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(20)),
            r => return r,
        }
    }
    run()
}

/// Starts the program again in this process, after the window closed.
pub fn restart() -> anyhow::Error {
    use std::os::unix::process::CommandExt;
    let Some((file, _)) = target() else { return anyhow!("update") };
    Command::new(file).exec().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_copy_that_is_still_open_is_not_a_broken_one() {
        let p = std::env::temp_dir().join(format!("linmods-busy-{}", std::process::id()));
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(b"#!/bin/sh\necho linmods 9.9.9\n").unwrap();
        f.set_permissions(fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(Command::new(&p).output().unwrap_err().kind(), io::ErrorKind::ExecutableFileBusy);
        let open = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(f);
        });
        assert_eq!(version_of(&p).as_deref(), Some("9.9.9"));
        open.join().unwrap();
        fs::remove_file(p).unwrap();
    }

    #[test]
    fn only_newer_verifiable_releases_count() {
        let sum = "a".repeat(64);
        let rel = |tag: &str, url: &str, digest: &str| serde_json::json!({"tag_name": tag, "assets": [{"name": "app", "browser_download_url": url, "digest": digest}]});
        let good = rel("v0.10.0", &format!("{}v0.10.0/app", DOWNLOADS[0]), &format!("sha256:{sum}"));
        assert_eq!(newer(&good, "0.9.1", "app", &DOWNLOADS).unwrap().unwrap().version, "0.10.0");
        assert!(newer(&good, "0.10.0", "app", &DOWNLOADS).unwrap().is_none());
        assert!(newer(&good, "1.0.0", "app", &DOWNLOADS).unwrap().is_none());
        assert!(newer(&good, "0.9.1", "other", &DOWNLOADS).is_err());
        assert!(newer(&rel("v0.10.0", "https://evil.com/app", &format!("sha256:{sum}")), "0.9.1", "app", &DOWNLOADS).is_err());
        assert!(newer(&rel("v0.10.0", &format!("{}v0.10.0/app", DOWNLOADS[0]), ""), "0.9.1", "app", &DOWNLOADS).is_err());
        assert!(newer(&rel("nightly", DOWNLOADS[0], ""), "0.9.1", "app", &DOWNLOADS).is_err());
    }
}
