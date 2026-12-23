//! What a Windows game needs from Wine/Proton for its mod loader: the loader's DLL has to win
//! over Wine's own, and some loaders want Microsoft's Visual C++ runtime. Both are set in the
//! game's prefix (what winecfg and winetricks do), so no launch option is needed.

use crate::games::Game;
use crate::steam::{self, SteamGame};
use anyhow::{Context, Result, bail};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const SECTION: &str = r"[Software\\Wine\\DllOverrides]";

/// The game's Wine prefix (the folder with drive_c), once the game has been opened.
pub fn prefix(g: &SteamGame) -> Option<PathBuf> {
    if let Some(l) = &g.other {
        // Proton puts the prefix one level down, plain Wine doesn't.
        let p = l.prefix.as_ref()?;
        return [p.join("pfx"), p.clone()].into_iter().find(|p| p.join("user.reg").is_file());
    }
    let own = g.dir.ancestors().find(|a| a.file_name().is_some_and(|n| n == "steamapps")).map(Path::to_path_buf);
    own.into_iter()
        .chain(steam::libraries().into_iter().map(|l| l.join("steamapps")))
        .map(|s| s.join("compatdata").join(g.appid.to_string()).join("pfx"))
        .find(|p| p.join("user.reg").is_file())
}

/// Value of a DLL in the prefix's overrides ("native,builtin").
fn override_of<'a>(reg: &'a str, dll: &str) -> Option<&'a str> {
    let key = format!("\"{dll}\"=");
    section(reg)?.lines().find_map(|l| {
        let (k, v) = l.split_at_checked(key.len())?;
        k.eq_ignore_ascii_case(&key).then(|| v.trim().trim_matches('"'))
    })
}

/// Text of the overrides section, header included.
fn section(reg: &str) -> Option<&str> {
    let start = if reg.starts_with(SECTION) { 0 } else { reg.find(&format!("\n{SECTION}"))? + 1 };
    let body = &reg[start..];
    Some(&body[..body.find("\n[").map_or(body.len(), |e| e + 1)])
}

/// The registry with the DLL set to `value`, or without it (`None`).
fn with_override(reg: &str, dll: &str, value: Option<&str>) -> String {
    let line = value.map(|v| format!("\"{dll}\"=\"{v}\"\n")).unwrap_or_default();
    let Some(old) = section(reg) else {
        return if line.is_empty() { reg.to_string() } else { format!("{}\n\n{SECTION} {}\n{line}", reg.trim_end(), crate::records::now()) };
    };
    let key = format!("\"{dll}\"=").to_lowercase();
    let mut new = String::new();
    let mut put = false;
    for l in old.split_inclusive('\n') {
        if l.to_lowercase().starts_with(&key) {
            continue;
        }
        // Values go right after the header and its #time line.
        if !put && !l.starts_with('[') && !l.starts_with('#') {
            new += &line;
            put = true;
        }
        new += l;
    }
    if !put {
        if !new.ends_with('\n') {
            new.push('\n');
        }
        new += &line;
    }
    let start = old.as_ptr() as usize - reg.as_ptr() as usize;
    format!("{}{new}{}", &reg[..start], &reg[start + old.len()..])
}

/// Will Wine use the loader's DLL because of the prefix's settings?
pub fn has_override(g: &SteamGame, dll: &str) -> bool {
    prefix(g)
        .and_then(|p| fs::read_to_string(p.join("user.reg")).ok())
        .and_then(|r| override_of(&r, dll).map(|v| v.starts_with('n')))
        .unwrap_or(false)
}

/// Is something running in this prefix? Wine rewrites the registry when it closes, so a
/// change made meanwhile is lost.
fn in_use(prefix: &Path) -> bool {
    let real = fs::canonicalize(prefix).unwrap_or_else(|_| prefix.to_path_buf());
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        let Ok(env) = fs::read(e.path().join("environ")) else { return false };
        env.split(|b| *b == 0).any(|v| {
            let v = v.strip_prefix(b"WINEPREFIX=").or_else(|| v.strip_prefix(b"STEAM_COMPAT_DATA_PATH="));
            v.is_some_and(|v| {
                let p = Path::new(std::ffi::OsStr::from_bytes(v));
                !v.is_empty() && fs::canonicalize(p).is_ok_and(|p| p == real || p.join("pfx") == real)
            })
        })
    })
}

/// Is the game open? By its prefix, the AppID Steam gives it, or a program in its folder.
pub fn running(g: &SteamGame) -> bool {
    if prefix(g).is_some_and(|p| in_use(&p)) {
        return true;
    }
    let dir = fs::canonicalize(&g.dir).unwrap_or_else(|_| g.dir.clone());
    let id = format!("SteamAppId={}", g.appid);
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        let ours = |link: &str| fs::read_link(e.path().join(link)).is_ok_and(|p| p.starts_with(&dir));
        ours("exe") || (g.other.is_none() && fs::read(e.path().join("environ")).is_ok_and(|v| v.split(|b| *b == 0).any(|v| v == id.as_bytes())))
    })
}

fn edit(g: &SteamGame, dll: &str, value: Option<&str>) -> Result<()> {
    let Some(prefix) = prefix(g) else {
        bail!("{}", tr!("open {} once so its Windows folder is created, then try again", "abra {} uma vez para a pasta do Windows dele ser criada e tente de novo", g.name));
    };
    if in_use(&prefix) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.name));
    }
    let file = prefix.join("user.reg");
    let reg = fs::read_to_string(&file).with_context(|| tr!("opening {}", "abrindo {}", file.display()))?;
    if !reg.starts_with("WINE REGISTRY") {
        bail!("{}", tr!("{} is not a Wine registry", "{} não é um registro do Wine", file.display()));
    }
    let new = with_override(&reg, dll, value);
    if new == reg {
        return Ok(());
    }
    // The registry as it was before the app ever touched it.
    let backup = prefix.join("user.reg.lincast-backup");
    if !backup.exists() {
        fs::copy(&file, &backup)?;
    }
    let tmp = prefix.join("user.reg.lincast-tmp");
    fs::write(&tmp, new)?;
    fs::set_permissions(&tmp, fs::metadata(&file)?.permissions())?;
    fs::rename(&tmp, &file).with_context(|| tr!("saving {}", "salvando {}", file.display()))
}

/// Makes Wine load the loader's DLL from the game folder.
pub fn fix(g: &Game) -> Result<()> {
    if !g.steam.uses_proton() {
        return Ok(());
    }
    g.dlls().iter().try_for_each(|dll| edit(&g.steam, dll, Some("native,builtin")))
}

/// Undoes `fix`, when the loader goes away.
pub fn unfix(g: &Game) -> Result<()> {
    // Mods that brought a DLL are gone by now, so ask the definition, not the folder.
    let dlls: Vec<String> = match g.def {
        Some(d) if g.loader == crate::games::Loader::Files => d.dlls.iter().filter_map(|p| Path::new(p).file_stem()).map(|s| s.to_string_lossy().to_lowercase()).collect(),
        _ => g.dlls(),
    };
    dlls.iter().filter(|dll| has_override(&g.steam, dll)).try_for_each(|dll| edit(&g.steam, dll, None))
}

// ---- Visual C++ ---------------------------------------------------------------

/// Wine marks its own DLLs in the DOS stub.
fn is_wine_dll(p: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 128];
    let Ok(n) = fs::File::open(p).and_then(|mut f| f.read(&mut head)) else { return true };
    let text = String::from_utf8_lossy(&head[..n]);
    text.contains("Wine builtin") || text.contains("Wine placeholder")
}

/// Is Microsoft's Visual C++ runtime missing from the prefix? `false` without a prefix, and
/// for other launchers: protontricks only knows Steam's games, and they have their own way.
pub fn vcrun_missing(g: &SteamGame) -> bool {
    g.other.is_none() && prefix(g).is_some_and(|p| is_wine_dll(&p.join("drive_c/windows/system32/vcruntime140.dll")))
}

fn have(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

/// The command that installs the runtime: protontricks, from the system or Flatpak.
fn vcrun_command(g: &SteamGame) -> Result<Command> {
    const VERB: &str = "vcrun2022";
    let id = g.appid.to_string();
    if have("protontricks") {
        let mut c = Command::new("protontricks");
        c.args([&id, "-q", VERB]);
        return Ok(c);
    }
    const FLATPAK: &str = "com.github.Matoking.protontricks";
    if have("flatpak") && Command::new("flatpak").args(["info", FLATPAK]).output().is_ok_and(|o| o.status.success()) {
        let mut c = Command::new("flatpak");
        c.args(["run", FLATPAK, &id, "-q", VERB]);
        return Ok(c);
    }
    bail!("{}", tr!("install protontricks first (from your distribution or Flathub)", "instale o protontricks antes (pela sua distribuição ou pelo Flathub)"))
}

/// Downloads and installs the runtime in the game's prefix. Takes a few minutes.
pub fn install_vcrun(g: &SteamGame) -> Result<()> {
    if let Some(l) = &g.other {
        bail!("{}", tr!("use {}'s own Winetricks or dependencies screen for this", "use a tela de Winetricks ou dependências do próprio {} para isso", l.name));
    }
    let Some(prefix) = prefix(g) else {
        bail!("{}", tr!("open {} once so its Windows folder is created, then try again", "abra {} uma vez para a pasta do Windows dele ser criada e tente de novo", g.name));
    };
    if in_use(&prefix) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.name));
    }
    let out = vcrun_command(g)?.output()?;
    if !out.status.success() || vcrun_missing(g) {
        let err = String::from_utf8_lossy(&out.stderr);
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
        bail!("{}", tr!("the Visual C++ installer didn't finish: {last}", "o instalador do Visual C++ não terminou: {last}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = "WINE REGISTRY Version 2\n\n#arch=win64\n\n[Software\\\\Wine\\\\AppDefaults\\\\X.exe\\\\DllOverrides] 1\n\"winhttp\"=\"builtin\"\n\n[Software\\\\Wine\\\\DllOverrides] 2\n#time=1dc\n\"atiadlxx\"=\"disabled\"\n\n[Volatile] 3\n\"a\"=\"b\"\n";

    #[test]
    fn override_goes_in_the_right_section() {
        assert_eq!(override_of(REG, "winhttp"), None, "another program's override");
        let new = with_override(REG, "winhttp", Some("native,builtin"));
        assert_eq!(override_of(&new, "winhttp"), Some("native,builtin"));
        assert_eq!(override_of(&new, "atiadlxx"), Some("disabled"));
        assert!(new.contains("2\n#time=1dc\n\"winhttp\"=\"native,builtin\"\n\"atiadlxx\""), "{new}");
        assert!(new.ends_with("[Volatile] 3\n\"a\"=\"b\"\n"));
        assert_eq!(with_override(&new, "winhttp", Some("native,builtin")), new, "twice changes nothing");
        assert_eq!(with_override(&new, "winhttp", None), REG);
    }

    #[test]
    fn override_section_is_created_when_missing() {
        let new = with_override("WINE REGISTRY Version 2\n\n[A] 1\n\"x\"=\"y\"\n", "version", Some("native,builtin"));
        assert_eq!(override_of(&new, "VERSION"), Some("native,builtin"));
        assert!(new.contains("\"x\"=\"y\"\n\n[Software"), "{new}");
        assert_eq!(with_override("WINE REGISTRY Version 2\n", "version", None), "WINE REGISTRY Version 2\n");
    }
}
