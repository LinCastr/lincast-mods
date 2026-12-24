//! Red Dead Redemption 2. Its mods come in kinds that go to different places, often several in
//! the same archive:
//!
//! - scripts (`.asi`), beside the game's program with whatever comes beside them;
//! - Lenny's Mod Loader: a folder with an `install.xml`, or files for `stream` and `replace`,
//!   all of it inside `lml`;
//! - .NET scripts, in `scripts`;
//! - loose files of the game (`.ytd`, `.ymt`…) with nothing that says where they go.
//!
//! The rules were checked against the lists of files of the most downloaded mods of the Nexus.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The loaders themselves: what comes with them goes beside the game's program.
const LOADERS: &[&str] = &["dinput8.dll", "version.dll", "winmm.dll", "dxgi.dll", "d3d12.dll", "scripthookrdr2.dll", "scripthookrdrnetapi.dll", "modmanager.core.dll"];
/// What the `stream` folder takes without being told the file's place in the game.
const STREAM: &[&str] = &["ytd", "yft", "ydr", "ydd", "ytyp", "ymap", "ymt", "ymf", "yld", "yed", "ybn"];
/// More versions than this isn't a question anybody can answer.
const MAX_VERSIONS: usize = 60;

pub type Files = Vec<(PathBuf, PathBuf)>;

#[derive(Debug, Default, PartialEq)]
pub struct Layout {
    /// File of the archive → place in the game folder.
    pub files: Files,
    /// Files that nothing says where to put.
    pub left: Vec<PathBuf>,
}

fn low(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn parent(p: &Path) -> PathBuf {
    p.parent().unwrap_or(Path::new("")).to_path_buf()
}

/// Position of a folder with this name in the file's path.
fn folder(p: &Path, which: &[&str]) -> Option<usize> {
    let n = p.components().count().saturating_sub(1);
    p.components().take(n).position(|c| which.iter().any(|w| c.as_os_str().eq_ignore_ascii_case(w)))
}

fn from(p: &Path, i: usize) -> PathBuf {
    p.components().skip(i).collect()
}

/// Something to read, and not a file of the mod: some scripts keep their data in .txt files.
fn is_note(p: &Path) -> bool {
    const WORDS: &[&str] = &["read", "install", "instruction", "changelog", "change log", "release", "license", "credit", "how to"];
    let n = name(p);
    match ext(p).as_str() {
        "md" | "pdf" | "url" | "docx" | "doc" | "rtf" => true,
        "txt" => WORDS.iter().any(|w| n.contains(w)),
        "" => n == "license" || n == "readme",
        _ => false,
    }
}

fn is_picture(p: &Path) -> bool {
    matches!(ext(p).as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
}

/// Folders for who writes mods, not for who plays.
fn is_extra(p: &Path) -> bool {
    parent(p).components().any(|c| {
        let c = c.as_os_str().to_string_lossy().to_lowercase();
        c.starts_with("example") || ["sdk", "src", "source", "for errors", "modmanager"].contains(&c.as_str())
    })
}

/// Extras that the author leaves for the player to add by hand.
fn is_optional(p: &Path) -> bool {
    parent(p).components().any(|c| c.as_os_str().to_string_lossy().to_lowercase().contains("optional"))
}

fn is_anchor(p: &Path) -> bool {
    ext(p) == "asi" || LOADERS.contains(&name(p).as_str())
}

/// Where each file of an archive goes. `installed` are the files that mods already have in the
/// game folder: a patch for one of them brings files with the same path and nothing else.
pub fn layout(files: &[PathBuf], stem: &str, installed: &[String]) -> Layout {
    let mut out = Layout::default();
    let files: Vec<&PathBuf> = files.iter().filter(|f| !is_extra(f)).collect();
    // Only what is optional is what the user wants.
    let all_optional = files.iter().all(|f| is_optional(f) || is_note(f) || is_picture(f));

    let mut manifests: Vec<PathBuf> = files.iter().filter(|f| name(f) == "install.xml" && folder(f, &["lml"]).is_none()).map(|f| parent(f)).collect();
    manifests.sort_by_key(|d| d.components().count());
    // One inside another belongs to it.
    let manifests = manifests.into_iter().fold(Vec::<PathBuf>::new(), |mut v, d| {
        if !v.iter().any(|m| d.starts_with(m)) {
            v.push(d);
        }
        v
    });
    let in_manifest = |f: &Path| manifests.iter().find(|m| f.starts_with(m));
    let mut anchors: Vec<PathBuf> = Vec::new();
    for f in files.iter().filter(|f| folder(f, &["lml"]).is_none() && in_manifest(f).is_none()) {
        let shaders = folder(f, &["reshade-shaders"]).map(|i| f.components().take(i).collect::<PathBuf>());
        if let Some(d) = shaders.or_else(|| is_anchor(f).then(|| parent(f))) {
            anchors.push(d);
        }
    }
    anchors.sort_by_key(|d| d.components().count());
    anchors.dedup();
    let anchor = |f: &Path| anchors.iter().find(|a| f.starts_with(a));

    // A folder that only wraps what is inside, as it has more than the mod: the rest of the
    // path is the author's, and other mods count on it.
    let wraps = |d: &Path| {
        files.iter().any(|f| {
            let Ok(r) = f.strip_prefix(d) else { return false };
            r.components().count() == 1 && (is_note(r) || is_anchor(r)) || folder(r, &["stream", "replace", "lml"]) == Some(0)
        })
    };
    let lml_name = |m: &Path| -> PathBuf {
        if m.as_os_str().is_empty() {
            return PathBuf::from(stem);
        }
        let wrap = m.ancestors().skip(1).find(|d| wraps(d));
        m.strip_prefix(wrap.unwrap_or(Path::new(""))).unwrap_or(m).to_path_buf()
    };

    // A version of a file of the mod itself, beside its folder, is known by the same means.
    let own = files.iter().filter_map(|f| Some((*f, in_manifest(f)?))).map(|(f, m)| Path::new("lml").join(lml_name(m)).join(f.strip_prefix(m).unwrap_or(f)).to_string_lossy().to_string());
    let own: Vec<String> = own.collect();
    let known: Vec<&str> = own.iter().chain(installed.iter().filter(|i| !own.contains(i))).map(String::as_str).collect();

    for &f in &files {
        if is_optional(f) && !all_optional {
            if !is_note(f) && !is_picture(f) {
                out.left.push(f.clone());
            }
            continue;
        }
        let to = if let Some(i) = folder(f, &["lml"]) {
            from(f, i)
        } else if let Some(m) = in_manifest(f) {
            // The game doesn't look for scripts there.
            if ext(f) == "asi" {
                PathBuf::from(f.file_name().unwrap_or_default())
            } else {
                Path::new("lml").join(lml_name(m)).join(f.strip_prefix(m).unwrap_or(f))
            }
        } else if let Some(i) = folder(f, &["stream", "replace"]) {
            Path::new("lml").join(from(f, i))
        } else if let Some(a) = anchor(f) {
            let r = f.strip_prefix(a).unwrap_or(f);
            if is_note(r) || r.components().count() == 1 && is_picture(r) {
                continue;
            }
            r.to_path_buf()
        } else if let Some(i) = folder(f, &["scripts"]) {
            from(f, i)
        } else if let Some(i) = folder(f, &["update_1", "update_2", "update_3", "update_4"]) {
            Path::new("lml/replace").join(from(f, i))
        } else if is_note(f) || is_picture(f) || ext(f) == "txt" {
            continue;
        } else if let Some(p) = patched(f, &known) {
            PathBuf::from(p)
        } else if matches!(ext(f).as_str(), "dll" | "cs" | "vb") {
            Path::new("scripts").join(f.file_name().unwrap_or_default())
        } else if STREAM.contains(&ext(f).as_str()) {
            Path::new("lml/stream").join(f.file_name().unwrap_or_default())
        } else {
            out.left.push(f.clone());
            continue;
        };
        out.files.push((f.clone(), to));
    }
    out
}

/// The installed file that this one is another version of: the one whose path ends in the most
/// of its own, when there is only one. The name alone is enough for the game's files, but every
/// script has a "Settings.ini".
fn patched<'a>(f: &Path, installed: &[&'a str]) -> Option<&'a str> {
    let n = f.components().count();
    let of_the_game = ext(f) == "meta" || STREAM.contains(&ext(f).as_str());
    for i in 0..if of_the_game { n } else { n - 1 } {
        let tail = low(&from(f, i));
        let mut hits = installed.iter().filter(|p| {
            let p = p.to_lowercase();
            p == tail || p.ends_with(&format!("/{tail}"))
        });
        if let Some(p) = hits.next() {
            return hits.next().is_none().then_some(p);
        }
    }
    None
}

/// What an archive with the same file in several versions asks: one list of files for each
/// version, with its name.
#[derive(Debug, Default, PartialEq)]
pub struct Versions {
    pub always: Files,
    /// Folder where the versions are, and what to choose one from.
    pub groups: Vec<(PathBuf, Vec<(String, Files)>)>,
}

/// None when there are too many.
pub fn versions(files: &Files) -> Option<Versions> {
    let mut by: BTreeMap<String, Vec<&Path>> = BTreeMap::new();
    for (src, to) in files {
        by.entry(low(to)).or_default().push(src);
    }
    by.retain(|_, v| v.len() > 1);
    // Where the paths of the versions part.
    let shared = |v: &[&Path]| {
        let mut p = parent(v[0]);
        while !v.iter().all(|x| parent(x).starts_with(&p)) {
            p = parent(&p);
        }
        p
    };
    let mut tops: Vec<PathBuf> = by.values().map(|v| shared(v)).collect::<BTreeSet<_>>().into_iter().collect();
    tops.sort_by_key(|t| t.components().count());
    let manifests: BTreeSet<PathBuf> = files.iter().filter(|(s, _)| name(s) == "install.xml").map(|(s, _)| parent(s)).collect();
    let mut out = Versions::default();
    let (mut inside, mut plain): (Vec<PathBuf>, BTreeSet<&Path>) = Default::default();
    for top in tops {
        // A choice inside a version belongs to it.
        if inside.iter().any(|d| top.starts_with(d)) {
            continue;
        }
        let here: Vec<&Path> = by.values().filter(|v| shared(v) == top).flatten().copied().collect();
        // The folder of the mod itself, when the others only have versions of its files.
        let mut whole = manifests.iter().filter(|m| here.iter().any(|s| s.starts_with(m)));
        let whole = whole.next().filter(|_| whole.next().is_none());
        let version = |src: &Path| -> Option<PathBuf> {
            let r = src.strip_prefix(&top).ok()?;
            let own = whole.is_some_and(|m| src.starts_with(m));
            (r.components().count() > 1 && !own).then(|| top.join(r.components().next().unwrap()))
        };
        let dirs: BTreeSet<PathBuf> = here.iter().filter_map(|s| version(s)).collect();
        if dirs.is_empty() {
            continue;
        }
        // One of the versions may lie outside the folders of the others.
        let main: Files = files.iter().filter(|(s, _)| here.contains(&s.as_path()) && version(s).is_none()).cloned().collect();
        let mut options = Vec::new();
        if !main.is_empty() {
            options.push((tr!("Main version", "Versão principal"), main.clone()));
        }
        for d in &dirs {
            let own: Files = files.iter().filter(|(s, _)| s.starts_with(d)).cloned().collect();
            let taken: BTreeSet<String> = own.iter().map(|(_, to)| low(to)).collect();
            let rest: Files = main.iter().filter(|(_, to)| !taken.contains(&low(to))).cloned().collect();
            let label = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for (inner, f) in flat(&own)? {
                options.push((label.clone() + &inner, rest.iter().cloned().chain(f).collect()));
            }
            if options.len() > MAX_VERSIONS {
                return None;
            }
        }
        plain.extend(here.into_iter().filter(|s| version(s).is_none()));
        inside.extend(dirs);
        out.groups.push((top, options));
    }
    let always: Files = files.iter().filter(|(s, _)| !plain.contains(s.as_path()) && !inside.iter().any(|d| s.starts_with(d))).cloned().collect();
    // Patches for other mods come like this too, and the player may have none of those.
    for (_, options) in out.groups.iter_mut().filter(|_| !always.is_empty()) {
        options.push((tr!("None of these", "Nenhuma destas"), Files::new()));
    }
    out.always = always;
    Some(out)
}

/// The versions inside a version, each as a list of its own.
fn flat(files: &Files) -> Option<Vec<(String, Files)>> {
    let v = versions(files)?;
    let mut out = vec![(String::new(), v.always)];
    for (_, options) in v.groups {
        out = out.iter().flat_map(|(n, f)| options.iter().map(move |(label, more)| (format!("{n} / {label}"), f.iter().chain(more).cloned().collect()))).collect();
        if out.len() > MAX_VERSIONS {
            return None;
        }
    }
    Some(out)
}

/// The game's saves, which aren't something to install.
pub fn is_save(files: &[PathBuf]) -> bool {
    files.iter().any(|f| name(f).strip_prefix("srdr3").is_some_and(|n| n.len() >= 4 && n.bytes().take(4).all(|b| b.is_ascii_digit())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay(files: &[&str], installed: &[&str]) -> (Vec<String>, Vec<String>) {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let installed: Vec<String> = installed.iter().map(|s| s.to_string()).collect();
        let l = layout(&files, "The Mod", &installed);
        (l.files.iter().map(|(_, to)| to.to_string_lossy().to_string()).collect(), l.left.iter().map(|p| p.to_string_lossy().to_string()).collect())
    }

    /// The shapes of real archives of the Nexus.
    #[test]
    fn each_kind_goes_to_its_place() {
        for (files, want) in [
            // Scripts, with the folder and the files they read.
            (vec!["Rampage_1.0/README.txt", "Rampage_1.0/Rampage.asi", "Rampage_1.0/RampageFiles/Lists/a.json"], vec!["Rampage.asi", "RampageFiles/Lists/a.json"]),
            (vec!["Hideouts.asi", "Hideouts.ini", "Hideouts_CustomPeds.txt", "ReleaseNotes.txt"], vec!["Hideouts.asi", "Hideouts.ini", "Hideouts_CustomPeds.txt"]),
            // Their loader.
            (vec!["ScriptHook V2 2.0/ScriptHookRDR2.dll", "ScriptHook V2 2.0/sdk/ScriptHookRDR2.lib"], vec!["ScriptHookRDR2.dll"]),
            // Lenny's: with its folder, without it, and without any folder.
            (vec!["lml/Unlocker/install.xml", "lml/Unlocker/x64/a.meta"], vec!["lml/Unlocker/install.xml", "lml/Unlocker/x64/a.meta"]),
            (vec!["W.E.R.O/install.xml", "W.E.R.O/fred.xml", "how to install.txt"], vec!["lml/W.E.R.O/install.xml", "lml/W.E.R.O/fred.xml"]),
            (vec!["install.xml", "a.ytd"], vec!["lml/The Mod/install.xml", "lml/The Mod/a.ytd"]),
            // Folders of the author stay, and the ones that only wrap go.
            (vec!["Readme.txt", "Horseman/VFX/Gun/install.xml", "Horseman/VFX/Gun/a.ymt"], vec!["lml/Horseman/VFX/Gun/install.xml", "lml/Horseman/VFX/Gun/a.ymt"]),
            (vec!["Law Final/README.txt", "Law Final/law/install.xml", "Law Final/law/x/a.meta"], vec!["lml/law/install.xml", "lml/law/x/a.meta"]),
            (vec!["J 3.4/JMRP/install.xml", "J 3.4/stream/a.ytd"], vec!["lml/JMRP/install.xml", "lml/stream/a.ytd"]),
            // Both.
            (vec!["Camp/Camp.asi", "Camp/lml/stream/a.ymt", "Camp/lml/replace/update_4/b.ymt"], vec!["Camp.asi", "lml/stream/a.ymt", "lml/replace/update_4/b.ymt"]),
            (vec!["Gang/install.xml", "Gang/Addon/a.ymt", "Gang/Script/No.asi"], vec!["lml/Gang/install.xml", "lml/Gang/Addon/a.ymt", "No.asi"]),
            // Nothing that says where.
            (vec!["black vest/player_three.ytd", "black vest/photo.jpg"], vec!["lml/stream/player_three.ytd"]),
            (vec!["MyScript.dll", "readme.txt"], vec!["scripts/MyScript.dll"]),
            // ReShade.
            (vec!["photo_3.0/photo.ini", "photo_3.0/reshade-shaders/shaders/a.fx"], vec!["photo.ini", "reshade-shaders/shaders/a.fx"]),
        ] {
            assert_eq!(lay(&files, &[]), (want.iter().map(|s| s.to_string()).collect(), vec![]), "{files:?}");
        }
    }

    #[test]
    fn a_patch_goes_over_the_mod_it_is_for() {
        let there = ["lml/Horseman/Weapons/Main/main/gun.ytd", "lml/Blood/fx.ymt", "One/Lang.dat", "Two/Lang.dat"];
        assert_eq!(lay(&["Horseman/Weapons/Main/main/gun.ytd"], &there).0, ["lml/Horseman/Weapons/Main/main/gun.ytd"]);
        assert_eq!(lay(&["Small/fx.ymt"], &there).0, ["lml/Blood/fx.ymt"]);
        // Two mods have one: it could be for either.
        assert_eq!(lay(&["Lang.dat"], &there), (vec![], vec!["Lang.dat".to_string()]));
        assert_eq!(lay(&["Lang.dat"], &["One/Lang.dat"]).0, Vec::<String>::new());
        assert_eq!(lay(&["Polish/One/Lang.dat"], &["One/Lang.dat"]).0, ["One/Lang.dat"]);
        assert_eq!(lay(&["dispatch.meta"], &there), (vec![], vec!["dispatch.meta".to_string()]));
    }

    #[test]
    fn what_is_optional_is_left_out_and_said() {
        let (files, left) = lay(&["Brawl.asi", "lml/Brawl/install.xml", "Harder (Optional)/a.meta", "Harder (Optional)/readme.txt"], &[]);
        assert_eq!((files, left), (vec!["Brawl.asi".to_string(), "lml/Brawl/install.xml".into()], vec!["Harder (Optional)/a.meta".to_string()]));
        assert_eq!(lay(&["Optional/Extra.asi"], &[]).0, ["Extra.asi"]);
    }

    type Named = Vec<(String, Vec<String>)>;

    fn split(files: &[&str]) -> (Vec<String>, Vec<(String, Named)>) {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let names = |f: Files| f.iter().map(|(s, _)| s.to_string_lossy().to_string()).collect::<Vec<_>>();
        let v = versions(&layout(&files, "M", &[]).files).unwrap();
        (names(v.always), v.groups.into_iter().map(|(t, o)| (t.to_string_lossy().to_string(), o.into_iter().map(|(n, f)| (n, names(f))).collect())).collect())
    }

    fn own(v: &[(&str, &[&str])]) -> Named {
        v.iter().map(|(n, f)| (n.to_string(), f.iter().map(|s| s.to_string()).collect())).collect()
    }

    #[test]
    fn several_versions_are_told_apart() {
        assert_eq!(split(&["a.asi", "lml/A/install.xml"]), (vec!["a.asi".into(), "lml/A/install.xml".into()], vec![]));
        let v = split(&["Light/P.asi", "Light/P.ini", "Heavy/P.asi", "Heavy/P.ini"]);
        assert_eq!(v, (vec![], vec![("".into(), own(&[("Heavy", &["Heavy/P.asi", "Heavy/P.ini"]), ("Light", &["Light/P.asi", "Light/P.ini"])]))]));
        // A choice inside another, and a file for all of them.
        let v = split(&["Bay/coat.ytd", "Bay/Blue/eyes.ymt", "Bay/Brown/eyes.ymt", "Roan/coat.ytd", "Roan/Blue/eyes.ymt", "Roan/Brown/eyes.ymt", "saddle.ytd"]);
        assert_eq!(v.0, ["saddle.ytd"]);
        assert_eq!(v.1[0].1.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Bay / Blue", "Bay / Brown", "Bay / None of these", "Roan / Blue", "Roan / Brown", "Roan / None of these", "None of these"]);
        assert_eq!(v.1[0].1[0].1, ["Bay/coat.ytd", "Bay/Blue/eyes.ymt"]);
        // Two choices that have nothing to do with each other.
        let v = split(&["Bay/Blue/bay.ymt", "Bay/Brown/bay.ymt", "Roan/Blue/roan.ymt", "Roan/Brown/roan.ymt"]);
        assert_eq!(v.1.iter().map(|(t, o)| (t.as_str(), o.len())).collect::<Vec<_>>(), [("Bay", 2), ("Roan", 2)]);
        // The main one lies outside.
        let v = split(&["black/hat.ytd", "hat.ytd", "hat+hi.ytd"]);
        assert_eq!(v, (vec!["hat+hi.ytd".into()], vec![("".into(), own(&[("Main version", &["hat.ytd"]), ("black", &["black/hat.ytd"]), ("None of these", &[])]))]));
    }

    #[test]
    fn a_version_beside_the_mod_replaces_its_file() {
        let v = split(&["Guns/install.xml", "Guns/gun.ymt", "Guns/a.meta", "Buckshot/gun.ymt"]);
        assert_eq!(v.0, ["Guns/install.xml", "Guns/a.meta"]);
        assert_eq!(v.1, [("".to_string(), own(&[("Main version", &["Guns/gun.ymt"]), ("Buckshot", &["Buckshot/gun.ymt"]), ("None of these", &[])]))]);
    }

    #[test]
    fn saves_are_recognised() {
        assert!(is_save(&["640DD797/SRDR30000".into()]));
        assert!(!is_save(&["a/SRDR.asi".into()]));
    }
}
