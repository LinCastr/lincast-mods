//! Applications-menu entry and registration as the handler of the websites' "mod manager"
//! links: nxm:// (Nexus) and ror2mm:// (Thunderstore, the scheme r2modman uses).

use crate::games::Game;
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const DESKTOP_ID: &str = "linmods.desktop";
const SCHEMES: [&str; 2] = ["x-scheme-handler/nxm", "x-scheme-handler/ror2mm"];
const MIME_LINE: &str = "MimeType=x-scheme-handler/nxm;x-scheme-handler/ror2mm;";

fn apps_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::steam::home().join(".local/share"))
        .join("applications")
}

/// Path of the program, for the entry.
fn exe_path() -> Result<String> {
    let exe = crate::update::program().context(tr!("path of the program", "caminho do executável"))?.to_string_lossy().into_owned();
    if exe.contains(['"', '`', '$', '\\', '\n']) {
        bail!("{}", tr!("the program path has characters a desktop entry can't hold: {exe}", "o caminho do programa tem caracteres que o atalho não aceita: {exe}"));
    }
    Ok(exe)
}

/// Is linmods already the one opening both kinds of links? Also checks that the entry
/// points to a program that exists: with a broken Exec, xdg-mime ignores the choice.
pub fn is_nxm_handler() -> bool {
    let chosen = |scheme: &str| {
        Command::new("xdg-mime")
            .args(["query", "default", scheme])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == DESKTOP_ID)
    };
    SCHEMES.iter().all(|s| chosen(s)) && desktop_exec_ok()
}

fn desktop_exec_ok() -> bool {
    let Ok(txt) = fs::read_to_string(apps_dir().join(DESKTOP_ID)) else { return false };
    txt.lines()
        .find_map(|l| l.strip_prefix("Exec="))
        .map(|l| match l.strip_prefix('"') {
            Some(q) => q.split('"').next().unwrap_or(""),
            None => l.split_whitespace().next().unwrap_or(""),
        })
        .is_some_and(|p| std::path::Path::new(p).is_file())
}

const ICON_SVG: &str = include_str!("../assets/linmods.svg");

fn icon_path() -> std::path::PathBuf {
    apps_dir().parent().unwrap().join("icons/hicolor/scalable/apps/linmods.svg")
}

/// On start: creates the applications-menu entry (with icon) if it doesn't exist yet.
/// If it exists but points to a program that is gone (moved), rewrites it with the
/// current path. Only in those cases: always rewriting made any copy that was opened
/// (e.g. the development one) take the links for itself.
pub fn refresh_desktop_file() {
    let icon = icon_path();
    // Also when an update of the app brings another one.
    if fs::read(&icon).ok().as_deref() != Some(ICON_SVG.as_bytes()) {
        let _ = fs::create_dir_all(icon.parent().unwrap());
        let _ = fs::write(&icon, ICON_SVG);
        // Desktops look for it in a cache, until the folder of the theme is newer than that.
        let theme = icon.ancestors().nth(3).unwrap();
        let _ = fs::File::open(theme).and_then(|d| d.set_modified(std::time::SystemTime::now()));
    }
    let file = apps_dir().join(DESKTOP_ID);
    let exists = file.is_file();
    // Entry from an old version (generic icon): swap the icon, keep the rest.
    // Entry from an older version: generic icon, or only nxm:// links. Patch those lines
    // and keep the Exec (rewriting it would hand the links to whichever copy is running).
    if let Ok(txt) = fs::read_to_string(&file) {
        let new = txt
            .replace("Icon=applications-games", "Icon=linmods")
            .replace("MimeType=x-scheme-handler/nxm;\n", &format!("{MIME_LINE}\n"));
        if new != txt {
            let _ = fs::write(&file, new);
            let _ = Command::new("update-desktop-database").arg(apps_dir()).status();
        }
    }
    if (!exists || !desktop_exec_ok())
        && let Ok(exe) = exe_path() {
        let _ = write_desktop(&exe);
        let _ = Command::new("update-desktop-database").arg(apps_dir()).status();
    }
}

/// Takes over from the entry of the app's old name, links included.
pub fn replace_old_entry(old: &str) {
    let file = apps_dir().join(format!("{old}.desktop"));
    if !file.is_file() {
        return;
    }
    let had_links = Command::new("xdg-mime")
        .args(["query", "default", SCHEMES[0]])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == format!("{old}.desktop"));
    let _ = fs::remove_file(&file);
    let _ = fs::remove_file(icon_path().with_file_name(format!("{old}.svg")));
    if had_links {
        let _ = register_nxm_handler();
    }
}

/// Entry that opens a game with one of its profiles. By a number: names can have any letter.
fn profile_entry(g: &Game, key: &str) -> PathBuf {
    let mut crc = flate2::Crc::new();
    crc.update(key.to_lowercase().as_bytes());
    apps_dir().join(format!("linmods-{}-{:08x}.desktop", g.steam.appid, crc.sum()))
}

pub fn has_profile(g: &Game, key: &str) -> bool {
    profile_entry(g, key).is_file()
}

pub fn remove_profile(g: &Game, key: &str) -> Result<()> {
    let file = profile_entry(g, key);
    if file.is_file() {
        fs::remove_file(file)?;
    }
    Ok(())
}

/// An argument of `Exec`: quoted, then escaped as every text of the file is.
fn argument(s: &str) -> String {
    let quoted: String = s.chars().flat_map(|c| "\"`$\\".contains(c).then_some('\\').into_iter().chain([c])).collect();
    format!("\"{}\"", quoted.replace('\\', "\\\\").replace('%', "%%"))
}

pub fn add_profile(g: &Game, key: &str, label: &str) -> Result<()> {
    let icon = crate::steam::icon(g.steam.appid).map_or("linmods".into(), |p| p.to_string_lossy().into_owned());
    let line = |s: &str| s.replace('\\', "\\\\").replace(['\n', '\r'], " ");
    fs::create_dir_all(apps_dir())?;
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={} play {} {}\nIcon={}\nTerminal=false\nCategories=Game;\n",
        line(&format!("{} ({label})", g.steam.name)),
        argument(&exe_path()?),
        g.steam.appid,
        argument(if key.is_empty() { "" } else { label }),
        line(&icon),
    );
    fs::write(profile_entry(g, key), text)?;
    Ok(())
}

fn write_desktop(exe: &str) -> Result<()> {
    // Quotes only when there is a space: xdg-mime doesn't understand Exec="..." and, not
    // finding the program, ignores the choice and sends the link to another handler.
    let exec = if exe.contains(char::is_whitespace) { format!("\"{exe}\"") } else { exe.to_string() };
    let dir = apps_dir();
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join(DESKTOP_ID),
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=linmods\n\
             Comment=Mod manager\n\
             Comment[pt_BR]=Gerenciador de mods\n\
             Exec={exec} %u\n\
             Icon=linmods\n\
             Terminal=false\n\
             Categories=Game;Utility;\n\
             {MIME_LINE}\n\
             StartupWMClass=linmods\n"
        ),
    )?;
    Ok(())
}

pub fn register_nxm_handler() -> Result<()> {
    write_desktop(&exe_path()?)?;
    let dir = apps_dir();
    let ok = Command::new("xdg-mime")
        .arg("default")
        .arg(DESKTOP_ID)
        .args(SCHEMES)
        .status()
        .is_ok_and(|s| s.success());
    let _ = Command::new("update-desktop-database").arg(&dir).status();
    if !ok {
        bail!("{}", tr!("xdg-mime failed (is the xdg-utils package installed?)", "o xdg-mime falhou (o pacote xdg-utils está instalado?)"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_survive_the_entry() {
        assert_eq!(argument("My mods"), "\"My mods\"");
        assert_eq!(argument(r#"50% "x" $a \b"#), r#""50%% \\"x\\" \\$a \\\\b""#);
    }
}
