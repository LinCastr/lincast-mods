//! Installs the mod loader in Unity games: MelonLoader or BepInEx in the ones that run through
//! Proton, BepInEx in the ones made for Linux. And SMAPI in Stardew Valley.

use crate::deploy::{Deploy, Names, exists};
use crate::games::{Loader, detect_loader};
use crate::records::{self, LoaderRecord, Records};
use crate::steam::{self, SteamGame};
use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::path::{Path, PathBuf};

/// `il2cpp` = compiled to C++ (GameAssembly.dll); otherwise Mono. This decides which BepInEx
/// fits. `native`: made for Linux.
#[derive(Debug, Clone)]
pub struct UnityGame {
    pub steam: SteamGame,
    pub il2cpp: bool,
    pub native: bool,
}

/// A 64-bit Unity game made for Linux: IL2CPP or not, and its program.
pub fn linux_unity(dir: &Path) -> Option<(bool, String)> {
    let elf64 = |p: &Path| {
        let mut b = [0; 5];
        fs::File::open(p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b)).is_ok() && b == *b"\x7fELF\x02"
    };
    fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().to_string();
        let game = name.strip_suffix("_Data")?;
        let il2cpp = e.path().join("il2cpp_data").is_dir();
        if !il2cpp && !e.path().join("Managed").is_dir() {
            return None;
        }
        [format!("{game}.x86_64"), game.to_string()].into_iter().find(|p| elf64(&dir.join(p))).map(|p| (il2cpp, p))
    })
}

/// How the loader for this game is chosen.
pub fn unity(g: &SteamGame) -> Option<UnityGame> {
    let of = |il2cpp, native| UnityGame { steam: g.clone(), il2cpp, native };
    if let Some((il2cpp, _)) = linux_unity(&g.dir) {
        return Some(of(il2cpp, true));
    }
    unity_kind(&g.dir).map(|il2cpp| of(il2cpp, false))
}

/// The script that starts a Linux game with BepInEx.
fn script(dir: &Path) -> Option<String> {
    let names = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string());
    names.filter(|n| n.starts_with("run_bepinex") && n.ends_with(".sh")).min()
}

/// The launch option a Linux game needs, when it is missing: nothing else loads BepInEx there.
pub fn missing_option(g: &crate::games::Game) -> Option<(&'static str, String)> {
    // The Linux version starts SMAPI in the place of its own script.
    if g.loader == Loader::Smapi && g.steam.other.is_none() && exists(&g.dir().join("StardewModdingAPI.exe")) {
        let set = steam::launch_options(g.steam.appid).iter().any(|o| o.contains("StardewModdingAPI.exe"));
        return (!set).then(|| ("SMAPI", crate::bethesda::swap("Stardew Valley.exe", "StardewModdingAPI.exe", "")));
    }
    if g.loader != Loader::BepInEx || g.steam.other.is_some() || linux_unity(g.dir()).is_none() {
        return None;
    }
    let script = script(g.dir())?;
    let set = steam::launch_options(g.steam.appid).iter().any(|o| o.contains(&script));
    (!set).then(|| ("BepInEx", format!("./{script} %command%")))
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
        .filter(|g| crate::defs::find(g).is_none_or(|d| matches!(d.loader, Loader::BepInEx | Loader::MelonLoader)))
        .filter_map(|g| unity(&g))
        .collect()
}

/// Installed Windows games made with Unreal Engine that aren't in the list yet.
pub fn unknown_unreal_games() -> Vec<SteamGame> {
    crate::games::installed()
        .into_iter()
        .filter(|g| detect_loader(&g.dir).is_none() && crate::defs::find(g).is_none())
        .filter(|g| crate::defs::unreal_project(&g.dir).is_some_and(|p| g.dir.join(p).join("Binaries/Win64").is_dir()))
        .collect()
}

pub use crate::fetch::agent;

/// A file to download: its name, address and, on GitHub, its SHA-256.
pub struct Asset {
    pub name: String,
    pub url: String,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

/// Asset of a GitHub repository's latest release whose name satisfies `pick`.
pub fn github_asset(repo: &str, tag: Option<&str>, pick: impl Fn(&str) -> bool) -> Result<Asset> {
    let found = github_assets(repo, tag)?.into_iter().find(|a| pick(&a.name));
    found.ok_or_else(|| anyhow!("{}", tr!("couldn't find the right file in the latest release of {repo}", "não achei o arquivo certo na versão mais nova de {repo}")))
}

/// All the assets of a release.
pub fn github_assets(repo: &str, tag: Option<&str>) -> Result<Vec<Asset>> {
    // Tests answer in the site's place.
    let test = if cfg!(debug_assertions) { std::env::var("LINMODS_GITHUB").ok() } else { None };
    let api = test.unwrap_or_else(|| "https://api.github.com".into());
    let url = match tag {
        Some(t) => format!("{api}/repos/{repo}/releases/tags/{t}"),
        None => format!("{api}/repos/{repo}/releases/latest"),
    };
    let v: serde_json::Value = agent().get(&url).call().context(tr!("couldn't reach GitHub", "falha ao consultar o GitHub"))?.into_json()?;
    let all = v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let name = a["name"].as_str()?;
            let url = a["browser_download_url"].as_str()?;
            let sha256 = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(String::from);
            Some(Asset { name: name.to_string(), url: url.to_string(), sha256, size: a["size"].as_u64() })
        })
        .collect();
    Ok(all)
}

/// Newest BepInEx 6 "bleeding edge" build (the page lists newest first). Recent
/// IL2CPP games need it; the pre.2 on GitHub is old.
fn bepinex_be(il2cpp: bool, native: bool) -> Result<Asset> {
    let kind = if il2cpp { "IL2CPP" } else { "Mono" };
    let html = agent()
        .get("https://builds.bepinex.dev/projects/bepinex_be")
        .call()
        .context(tr!("couldn't reach builds.bepinex.dev", "falha ao consultar builds.bepinex.dev"))?
        .into_string()?;
    let system = if native { "linux" } else { "win" };
    let needle = format!("BepInEx-Unity.{kind}-{system}-x64-");
    let href = html
        .split("href=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .find(|h| h.contains(&needle) && h.ends_with(".zip"))
        .ok_or_else(|| anyhow!("{}", tr!("couldn't find the BepInEx 6 {kind} build", "não achei a build do BepInEx 6 {kind}")))?;
    let name = href.rsplit('/').next().unwrap_or("bepinex.zip").replace("%2B", "+");
    Ok(Asset { name, url: format!("https://builds.bepinex.dev{href}"), sha256: None, size: None })
}

fn pick_download(loader: Loader, il2cpp: bool, native: bool) -> Result<Asset> {
    match loader {
        Loader::MelonLoader if native => bail!("{}", tr!("in games made for Linux the app only installs BepInEx", "em jogos feitos para Linux o app só instala o BepInEx")),
        Loader::BepInEx if native && !il2cpp => github_asset("BepInEx/BepInEx", None, |n| n.starts_with("BepInEx_linux_x64_") && n.ends_with(".zip")),
        Loader::BepInEx if native => bepinex_be(true, true),
        Loader::MelonLoader => github_asset("LavaGang/MelonLoader", None, |n| n == "MelonLoader.x64.zip"),
        Loader::BepInEx if !il2cpp => {
            github_asset("BepInEx/BepInEx", None, |n| n.starts_with("BepInEx_win_x64_") && n.ends_with(".zip"))
        }
        Loader::BepInEx => bepinex_be(true, false).or_else(|_| {
            github_asset("BepInEx/BepInEx", Some("v6.0.0-pre.2"), |n| {
                n == "BepInEx-Unity.IL2CPP-win-x64-6.0.0-pre.2.zip"
            })
        }),
        Loader::Smapi => github_asset("Pathoschild/SMAPI", None, |n| n.starts_with("SMAPI-") && n.ends_with("-installer.zip")),
        Loader::Files => bail!("{}", tr!("this game has no loader to install", "este jogo não tem loader para instalar")),
    }
}

pub fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| steam::home().join(".cache"))
        .join("lin-mods/loaders")
}

/// Downloads (or reuses from the cache) the loader and puts it in the game folder.
/// Returns the name of the installed archive (with the version).
pub fn install(game: &SteamGame, loader: Loader, mut progress: impl FnMut(u64, u64)) -> Result<String> {
    let unity = match loader {
        Loader::Smapi => None,
        _ => Some(unity(game).with_context(|| tr!("This doesn't look like a Unity game: the loader won't work with it.", "Este jogo não parece ser um jogo Unity: o loader não serve para ele."))?),
    };
    let Asset { name, url, sha256, .. } = pick_download(loader, unity.as_ref().is_some_and(|u| u.il2cpp), unity.as_ref().is_some_and(|u| u.native))?;
    let dest_dir = cache_dir();
    let file = dest_dir.join(&name);
    if !file.is_file() {
        let want = crate::fetch::Expected { sha256, ..Default::default() };
        crate::fetch::file(&url, &file, &want, &|| true, &mut progress).with_context(|| tr!("couldn't download {name}", "falha ao baixar {name}"))?;
    }
    let mut tmp = crate::install::TempDir::new()?;
    crate::install::extract(&file, &tmp.0).with_context(|| tr!("extracting {name}", "extraindo {name}"))?;
    if loader == Loader::Smapi {
        tmp = smapi_files(&game.dir, &tmp.0)?;
    } else if unity.is_some_and(|u| u.native) {
        ready_script(&game.dir, &tmp.0)?;
    }
    place(game, loader, &tmp.0, &name)?;
    Ok(name)
}

/// The script that Steam starts in the Linux version of Stardew Valley.
const STARDEW: &str = "StardewValley";

/// What SMAPI's own installer would copy to the game folder, taken from it (`src`).
fn smapi_files(game: &Path, src: &Path) -> Result<crate::install::TempDir> {
    let native = exists(&game.join(STARDEW));
    let deps = game.join("Stardew Valley.deps.json");
    if !deps.is_file() || (!native && !exists(&game.join("Stardew Valley.exe"))) {
        bail!("{}", tr!("SMAPI needs Stardew Valley 1.6 or newer: update the game, or verify its files on Steam", "o SMAPI precisa do Stardew Valley 1.6 ou mais novo: atualize o jogo ou verifique os arquivos dele na Steam"));
    }
    let bundle = Path::new("internal").join(if native { "linux" } else { "windows" }).join("install.dat");
    let mut files = Vec::new();
    crate::install::walk(src, &mut files);
    let broken = || tr!("SMAPI's installer isn't as expected: use the one from smapi.io", "o instalador do SMAPI não está como o esperado: use o de smapi.io");
    let data = files.iter().find(|f| f.ends_with(&bundle)).with_context(broken)?;
    let out = crate::install::TempDir::new()?;
    crate::install::extract_zip(data, &out.0)?;
    // SMAPI finds the game's libraries through a copy of this one.
    fs::copy(&deps, out.0.join("StardewModdingAPI.deps.json"))?;
    if native {
        use std::os::unix::fs::PermissionsExt;
        fs::rename(out.0.join("unix-launcher.sh"), out.0.join(STARDEW)).with_context(broken)?;
        for f in [STARDEW, "StardewModdingAPI"] {
            fs::set_permissions(out.0.join(f), fs::Permissions::from_mode(0o755)).with_context(broken)?;
        }
    }
    // The mods it brings are the user's to keep or not.
    if detect_loader(game).is_some() {
        for d in fs::read_dir(out.0.join("Mods")).into_iter().flatten().flatten().filter(|d| !exists(&game.join("Mods").join(d.file_name()))) {
            fs::remove_dir_all(d.path())?;
        }
    }
    Ok(out)
}

/// SMAPI's installer, got as a mod of the Nexus: is this it?
pub fn is_smapi(src: &Path) -> bool {
    let mut files = Vec::new();
    crate::install::walk(src, &mut files);
    files.iter().any(|f| f.ends_with("internal/linux/install.dat"))
}

pub fn install_smapi(game: &SteamGame, src: &Path, name: &str) -> Result<()> {
    place(game, Loader::Smapi, &smapi_files(&game.dir, src)?.0, name)
}

/// Tells the script which program is the game, and lets it run.
fn ready_script(game: &Path, src: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (Some((_, program)), Some(name)) = (linux_unity(game), script(src)) else {
        bail!("{}", tr!("this BepInEx has no start script for Linux", "este BepInEx não tem o script de início para Linux"));
    };
    let at = src.join(name);
    let quoted: String = program.chars().flat_map(|c| "\"\\$`".contains(c).then_some('\\').into_iter().chain([c])).collect();
    let text = fs::read_to_string(&at)?.replacen("executable_name=\"\"", &format!("executable_name=\"{quoted}\""), 1);
    fs::write(&at, text)?;
    Ok(fs::set_permissions(&at, fs::Permissions::from_mode(0o755))?)
}

/// Folders a loader brings or creates on the first run.
const LOADER_DIRS: [&str; 7] = ["smapi-internal", "BepInEx", "MelonLoader", "Mods", "Plugins", "UserLibs", "UserData"];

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
    // SMAPI's installer kept the game's script under this name.
    let (kept_by_smapi, script) = (dir.join("StardewValley-original"), STARDEW.to_string());
    if loader == Loader::Smapi && !first && !recs.originals.contains_key(&script) && exists(&kept_by_smapi) {
        let kept = recs.keep_path(&script);
        tx.move_to(&kept_by_smapi, &dir.join(&kept))?;
        recs.originals.insert(script, kept);
    }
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
        let base = std::env::temp_dir().join(format!("lin-mods-loader-{}", std::process::id()));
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
    fn smapi_takes_the_place_of_the_games_script() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("lin-mods-smapi-{}", std::process::id()));
        let (game, src) = (base.join("game"), base.join("src"));
        let inside = src.join("SMAPI 4.5.2 installer/internal/linux");
        fs::create_dir_all(&game).unwrap();
        fs::create_dir_all(&inside).unwrap();
        fs::write(game.join(STARDEW), "the game's").unwrap();
        assert!(smapi_files(&game, &src).is_err());
        fs::write(game.join("Stardew Valley.deps.json"), "deps").unwrap();
        let mut z = zip::ZipWriter::new(fs::File::create(inside.join("install.dat")).unwrap());
        for f in ["unix-launcher.sh", "StardewModdingAPI", "StardewModdingAPI.dll", "smapi-internal/config.json", "Mods/SaveBackup/manifest.json"] {
            z.start_file(f, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b"smapi").unwrap();
        }
        z.finish().unwrap();
        let read = |f: &str| fs::read_to_string(game.join(f)).unwrap();
        let mut recs = Records::default();
        let staged = smapi_files(&game, &src).unwrap();
        place_in(&game, &mut recs, Loader::Smapi, &staged.0, "SMAPI-4.5.2-installer.zip").unwrap().commit();
        assert_eq!((read(STARDEW), read("StardewModdingAPI.deps.json"), read(&recs.originals[STARDEW])), ("smapi".into(), "deps".into(), "the game's".into()));
        assert_eq!(fs::metadata(game.join(STARDEW)).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(detect_loader(&game), Some(Loader::Smapi));
        // Again, over one that its own installer put there, without a mod the user removed.
        fs::rename(game.join(&recs.originals[STARDEW]), game.join("StardewValley-original")).unwrap();
        fs::remove_dir_all(game.join("Mods/SaveBackup")).unwrap();
        let mut recs = Records::default();
        let staged = smapi_files(&game, &src).unwrap();
        place_in(&game, &mut recs, Loader::Smapi, &staged.0, "v2").unwrap().commit();
        assert_eq!(read(&recs.originals[STARDEW]), "the game's");
        assert!(!game.join("StardewValley-original").exists() && !game.join("Mods/SaveBackup").exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn linux_games_get_a_script_that_runs() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("lin-mods-linux-{}", std::process::id()));
        let (game, src) = (base.join("game"), base.join("src"));
        fs::create_dir_all(game.join("A $Game_Data/Managed")).unwrap();
        fs::create_dir_all(&src).unwrap();
        assert!(linux_unity(&game).is_none());
        fs::write(game.join("A $Game.x86_64"), b"\x7fELF\x02").unwrap();
        assert_eq!(linux_unity(&game), Some((false, "A $Game.x86_64".into())));
        assert!(ready_script(&game, &src).is_err());
        fs::write(src.join("run_bepinex.sh"), "#!/bin/sh\nexecutable_name=\"\"\necho \"$executable_name\"\n").unwrap();
        ready_script(&game, &src).unwrap();
        let out = std::process::Command::new(src.join("run_bepinex.sh")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "A $Game.x86_64\n");
        assert_eq!(fs::metadata(src.join("run_bepinex.sh")).unwrap().permissions().mode() & 0o777, 0o755);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn detects_unity() {
        let base = std::env::temp_dir().join(format!("lin-mods-unity-{}", std::process::id()));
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
