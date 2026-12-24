//! Dragon Age: Origins. Loose files go to the override folder of the Windows user, where the game
//! finds them by name alone. Add-ins (.dazip) also have to be in its list, AddIns.xml.

use crate::deploy::exists;
use crate::games::Game;
use crate::rdr2::Layout;
use crate::records::{self, is_safe};
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

const USER: &str = ".lin-mods-user";
const MANIFEST: &str = "Manifest.xml";

/// What the game reads from the override folder.
const KINDS: &[&str] = &[
    "ani", "anb", "are", "arl", "bnk", "bwm", "cif", "cub", "cur", "cut", "dds", "dlg", "erf", "evt", "fev", "fsb", "fxa", "fxe", "fxm", "gad", "gda", "gfx", "ldf", "lst", "lvl", "mao", "mat", "mmh", "mop", "mor", "msh", "ncs", "phy", "plo",
    "rim", "rml", "sav", "stg", "tga", "tlk", "tmsh", "tnt", "ttf", "uam", "utc", "uti", "utm", "utp", "vfx", "wav", "wbd", "xls",
];

/// Where each file of an archive goes. `root` is where it was extracted.
pub fn layout(root: &Path, files: &[PathBuf]) -> Layout {
    let mut out = Layout::default();
    let text = |f: &Path| f.to_string_lossy().to_lowercase();
    let addins: Vec<(PathBuf, String)> = files
        .iter()
        .filter(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case(MANIFEST)))
        .filter_map(|f| {
            let uid = items(&crate::fomod::decode(&fs::read(root.join(f)).ok()?)).ok()?.into_iter().next()?.0;
            Some((f.parent()?.to_path_buf(), uid)).filter(|(_, u)| is_safe(u) && !u.contains(['/', '\\']))
        })
        .collect();
    for f in files {
        if let Some((dir, uid)) = addins.iter().find(|(d, _)| f.starts_with(d)) {
            let r = f.strip_prefix(dir).unwrap_or(f);
            let mut comps = r.components();
            if comps.next().is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("Contents")) {
                out.files.push((f.clone(), Path::new(USER).join(comps.as_path())));
            } else if r.as_os_str().eq_ignore_ascii_case(MANIFEST) {
                out.files.push((f.clone(), Path::new(USER).join("addins").join(uid).join(MANIFEST)));
            }
            continue;
        }
        let comps: Vec<String> = f.components().map(|c| text(Path::new(c.as_os_str()))).collect();
        let name = f.file_name().unwrap_or_default();
        let ext = f.extension().map(|e| text(Path::new(e))).unwrap_or_default();
        let known = KINDS.contains(&ext.as_str()) || name.eq_ignore_ascii_case("chargenmorphcfg.xml");
        let package = comps.iter().position(|c| c == "packages").filter(|i| comps.get(i + 1).is_some_and(|c| c.starts_with("core")));
        if let Some(i) = package.filter(|_| !comps.iter().any(|c| c == "override")) {
            out.files.push((f.clone(), Path::new(USER).join(f.components().skip(i).collect::<PathBuf>())));
        } else if known {
            // Awakening's own folder, when the archive says so.
            let core = package.map_or("core", |i| if comps[i + 1] == "core_ep1" { "core_ep1" } else { "core" });
            out.files.push((f.clone(), Path::new(USER).join("packages").join(core).join("override").join(name)));
        }
    }
    out
}

fn list_file(g: &Game) -> Option<PathBuf> {
    let rel = g.def.filter(|_| g.loader == crate::games::Loader::Files)?.addins.as_ref()?;
    Some(crate::plugins::user_dir(g)?.join(rel))
}

pub fn applies(g: &Game) -> bool {
    g.def.is_some_and(|d| d.addins.is_some()) && g.loader == crate::games::Loader::Files
}

/// The add-ins of a manifest or of the game's list: their UID and their text.
fn items(xml: &str) -> Result<Vec<(String, String)>> {
    let doc = roxmltree::Document::parse(xml)?;
    let nodes = doc.descendants().filter(|n| n.has_tag_name("AddInItem"));
    Ok(nodes.filter_map(|n| Some((n.attribute("UID")?.to_string(), xml[n.range()].to_string()))).collect())
}

/// The item of a manifest as the game's list has it: installed and on.
fn turned_on(item: &str) -> Result<String> {
    let doc = roxmltree::Document::parse(item)?;
    let root = doc.root_element();
    let mut out = item.to_string();
    let mut old: Vec<_> = root.attributes().filter(|a| ["Enabled", "State"].contains(&a.name())).map(|a| a.range()).collect();
    old.sort_by_key(|r| std::cmp::Reverse(r.start));
    for r in old {
        out.replace_range(r, "");
    }
    out.insert_str("<AddInItem".len(), " Enabled=\"1\" State=\"2\"");
    Ok(out)
}

/// The list without `gone` and with `mine` at the end.
fn with(text: &str, gone: &[String], mine: &[(String, String)]) -> Result<String> {
    let broken = || tr!("AddIns.xml isn't as the game writes it", "o AddIns.xml não está como o jogo escreve");
    let doc = roxmltree::Document::parse(text).with_context(broken)?;
    let list = doc.root_element();
    if !list.has_tag_name("AddInsList") {
        bail!("{}", broken());
    }
    let out = |uid: &str| gone.iter().any(|g| g == uid) || mine.iter().any(|(m, _)| m == uid);
    let kept = list.children().filter(|n| n.is_element() && !n.attribute("UID").is_some_and(out)).map(|n| text[n.range()].to_string());
    let all: Vec<String> = kept.chain(mine.iter().map(|(_, item)| item.clone())).collect();
    let body: String = all.iter().map(|i| format!("  {i}\n")).collect();
    Ok(format!("{}<AddInsList>\n{body}</AddInsList>\n", &text[..list.range().start]))
}

/// Brings the game's list in line with the add-ins that are on. What the app didn't install
/// stays. The caller holds the game's lock.
pub fn sync(g: &Game) -> Result<()> {
    let Some(at) = list_file(g) else { return Ok(()) };
    let mut recs = records::load(g.steam.appid);
    let mut mine: Vec<(String, String)> = Vec::new();
    let on = recs.mods.iter().filter(|r| r.off.is_none());
    for f in on.flat_map(|r| &r.files).filter(|f| is_safe(f) && Path::new(f).file_name().is_some_and(|n| n.eq_ignore_ascii_case(MANIFEST))) {
        let p = g.dir().join(f);
        for (uid, item) in items(&crate::fomod::decode(&fs::read(&p).with_context(|| f.clone())?)).with_context(|| f.clone())? {
            if !mine.iter().any(|(m, _)| *m == uid) {
                mine.push((uid, turned_on(&item)?));
            }
        }
    }
    if mine.is_empty() && recs.listed.is_empty() {
        return Ok(());
    }
    let old = if exists(&at) { fs::read_to_string(&at).with_context(|| at.display().to_string())? } else { "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<AddInsList>\n</AddInsList>\n".into() };
    let new = with(old.trim_start_matches('\u{feff}'), &recs.listed, &mine)?;
    if new != old {
        if crate::proton::running(&g.steam) {
            bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
        }
        fs::create_dir_all(at.parent().context("folder")?)?;
        let tmp = at.with_extension("xml.lin-mods");
        fs::write(&tmp, new)?;
        fs::rename(&tmp, &at)?;
    }
    recs.listed = mine.into_iter().map(|(uid, _)| uid).collect();
    records::save(g.steam.appid, &recs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_keeps_what_others_put_in_it() {
        let list = "<?xml version=\"1.0\"?>\n<AddInsList>\n  <AddInItem UID=\"dlc\" Enabled=\"0\"><Title/></AddInItem>\n</AddInsList>\n";
        let manifest = "<Manifest Type=\"AddIn\"><AddInsList><AddInItem UID=\"mine\" Name=\"a\" Enabled=\"0\" State=\"1\"><Title DefaultText=\"A &amp; B\"/></AddInItem></AddInsList></Manifest>";
        let mine: Vec<_> = items(manifest).unwrap().into_iter().map(|(u, i)| (u, turned_on(&i).unwrap())).collect();
        let on = with(list, &[], &mine).unwrap();
        let got = items(&on).unwrap();
        assert_eq!(got.iter().map(|(u, _)| u.as_str()).collect::<Vec<_>>(), ["dlc", "mine"]);
        assert!(got[1].1.contains("Enabled=\"1\" State=\"2\"") && got[1].1.contains("A &amp; B") && !got[1].1.contains("State=\"1\""), "{on}");
        assert_eq!(with(&on, &["mine".into()], &[]).unwrap(), list);
        assert!(with("<Other/>", &[], &mine).is_err());
    }

    #[test]
    fn loose_files_go_to_the_override_folder() {
        let files = ["Mod/packages/core/override/Hair/a.msh", "Mod/b.dds", "Mod/readme.txt", "x/packages/core/data/c.erf"].map(PathBuf::from);
        let l = layout(Path::new("/nonexistent"), &files);
        let to: Vec<String> = l.files.iter().map(|(_, t)| t.to_string_lossy().to_string()).collect();
        assert_eq!(to, [".lin-mods-user/packages/core/override/a.msh", ".lin-mods-user/packages/core/override/b.dds", ".lin-mods-user/packages/core/data/c.erf"]);
    }
}
