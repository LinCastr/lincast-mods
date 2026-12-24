//! Baldur's Gate 3: the .pak files go in a folder of the Windows user, and the game loads only
//! the ones listed in modsettings.lsx, in that order.

use crate::deploy::exists;
use crate::games::Game;
use crate::records::{self, Records, is_safe};
use anyhow::{Context, Result, bail};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// What the list says about a mod, which its .pak has in Mods/<folder>/meta.lsx.
#[derive(Debug, Clone, PartialEq, Default)]
struct Module {
    folder: String,
    name: String,
    uuid: String,
    md5: String,
    version: String,
    publish: String,
}

/// The file with the list, for the games that have one.
fn list_file(g: &Game) -> Option<PathBuf> {
    let rel = g.def.filter(|_| g.loader == crate::games::Loader::Files)?.modsettings.as_ref()?;
    Some(crate::plugins::user_dir(g)?.join(rel))
}

pub fn applies(g: &Game) -> bool {
    g.def.is_some_and(|d| d.modsettings.is_some()) && g.loader == crate::games::Loader::Files
}

/// Brings the game's list in line with the mods that are on, in the order of the app's list.
/// Mods the app didn't install keep their place. The caller holds the game's lock.
pub fn sync(g: &Game) -> Result<()> {
    let Some(at) = list_file(g) else { return Ok(()) };
    let mut recs = records::load(g.steam.appid);
    let mine = modules(g, &recs);
    if mine.is_empty() && recs.listed.is_empty() {
        return Ok(());
    }
    if !at.is_file() {
        bail!("{}", tr!("open {} once so it creates its list of mods, then press Play here", "abra {} uma vez para ele criar a lista de mods e depois use o Jogar daqui", g.steam.name));
    }
    let old = fs::read_to_string(&at).with_context(|| at.display().to_string())?;
    let new = with(&old, &recs.listed, &mine)?;
    if new != old {
        if crate::proton::running(&g.steam) {
            bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
        }
        let tmp = at.with_extension("lsx.lin-mods");
        fs::write(&tmp, new)?;
        fs::rename(&tmp, &at)?;
    }
    recs.listed = mine.into_iter().map(|m| m.uuid).collect();
    records::save(g.steam.appid, &recs)
}

/// The modules of the mods that are on.
fn modules(g: &Game, recs: &Records) -> Vec<Module> {
    let mut out: Vec<Module> = Vec::new();
    let on = recs.mods.iter().filter(|r| r.off.is_none());
    let paks = on.flat_map(|r| r.files.iter().filter(|f| !r.replaced.contains_key(*f) && !r.hidden.contains_key(*f)));
    for f in paks.filter(|f| is_safe(f) && f.to_lowercase().ends_with(".pak")) {
        let p = g.dir().join(f);
        if !exists(&p) {
            continue;
        }
        match meta(&p) {
            Ok(Some(m)) if !out.iter().any(|x| x.uuid == m.uuid) => out.push(m),
            // Without one it only replaces files of the game, which needs no list.
            Ok(_) => {}
            Err(e) => crate::log::line(&format!("{f}: {e:#}")),
        }
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The list without `gone` and with `mods` at the end.
fn with(text: &str, gone: &[String], mods: &[Module]) -> Result<String> {
    const OPEN: &str = "<node id=\"ModuleShortDesc\">";
    const CLOSE: &str = "</node>";
    let broken = || tr!("modsettings.lsx isn't as the game writes it", "o modsettings.lsx não está como o jogo escreve");
    roxmltree::Document::parse(text).with_context(broken)?;
    let start = text.find("<node id=\"Mods\">").with_context(broken)?;
    let out = |uuid: &str| gone.iter().any(|g| g.eq_ignore_ascii_case(uuid)) || mods.iter().any(|m| m.uuid.eq_ignore_ascii_case(uuid));
    let (mut kept, mut end, mut rest) = (Vec::new(), None, start);
    while let Some(a) = text[rest..].find(OPEN).map(|i| rest + i) {
        let b = text[a..].find(CLOSE).map(|i| a + i + CLOSE.len()).with_context(broken)?;
        let block = &text[a..b];
        let uuid = block.split("id=\"UUID\"").nth(1).and_then(|s| s.split("value=\"").nth(1)).and_then(|s| s.split('"').next()).unwrap_or("");
        if !out(uuid) {
            kept.push(block.to_string());
        }
        (end, rest) = (Some(b), b);
    }
    // The game's own module is always there: without it this isn't a list to change.
    let end = end.with_context(broken)?;
    let first = text[start..].find(OPEN).map(|i| start + i).with_context(broken)?;
    let indent = text[..first].rsplit('\n').next().filter(|s| s.trim().is_empty()).unwrap_or("").to_string();
    for m in mods {
        let line = |id: &str, kind: &str, value: &str| format!("\n{indent}    <attribute id=\"{id}\" type=\"{kind}\" value=\"{}\"/>", escape(value));
        kept.push(format!(
            "{OPEN}{}{}{}{}{}{}\n{indent}{CLOSE}",
            line("Folder", "LSString", &m.folder),
            line("MD5", "LSString", &m.md5),
            line("Name", "LSString", &m.name),
            line("PublishHandle", "uint64", &m.publish),
            line("UUID", "guid", &m.uuid),
            line("Version64", "int64", &m.version),
        ));
    }
    Ok(format!("{}{}{}", &text[..first], kept.join(&format!("\n{indent}")), &text[end..]))
}

// ---- Reading a .pak --------------------------------------------------------

/// Bigger than any list of files or meta.lsx there is: a broken file must not fill the memory.
const LIMIT: usize = 64 << 20;

fn number<const N: usize>(b: &[u8], at: usize) -> Result<[u8; N]> {
    b.get(at..at + N).and_then(|s| s.try_into().ok()).context("the .pak ends too early")
}

fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(number(b, at)?))
}

fn u64_at(b: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(number(b, at)?))
}

fn part(f: &mut fs::File, at: u64, len: usize) -> Result<Vec<u8>> {
    if len > LIMIT {
        bail!("the .pak has a part that is too big");
    }
    f.seek(SeekFrom::Start(at))?;
    let mut b = vec![0; len];
    f.read_exact(&mut b)?;
    Ok(b)
}

fn unpack(data: Vec<u8>, method: u8, size: usize) -> Result<Vec<u8>> {
    if size > LIMIT {
        bail!("the .pak has a part that is too big");
    }
    match method {
        0 => Ok(data),
        1 => {
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(&data[..]).take(LIMIT as u64).read_to_end(&mut out)?;
            Ok(out)
        }
        2 => Ok(lz4_flex::block::decompress(&data, size)?),
        3 => {
            let mut out = Vec::new();
            ruzstd::decoding::StreamingDecoder::new(&data[..]).map_err(|e| anyhow::anyhow!("{e}"))?.take(LIMIT as u64).read_to_end(&mut out)?;
            Ok(out)
        }
        n => bail!("unknown compression {n}"),
    }
}

/// What the .pak says about itself. `None`: it has no module.
fn meta(p: &Path) -> Result<Option<Module>> {
    let mut f = fs::File::open(p)?;
    let head = part(&mut f, 0, 20)?;
    if &head[..4] != b"LSPK" {
        bail!("not a .pak of this game");
    }
    let version = u32_at(&head, 4)?;
    let entry = match version {
        15 | 16 => 296,
        18 => 272,
        v => bail!("version {v} of the .pak format isn't supported"),
    };
    let (at, size) = (u64_at(&head, 8)?, u32_at(&head, 16)? as usize);
    let list = part(&mut f, at, size)?;
    let count = u32_at(&list, 0)? as usize;
    let len = count.checked_mul(entry).filter(|l| *l <= LIMIT).context("the .pak has too many files")?;
    let list = unpack(list.get(8..).context("the .pak ends too early")?.to_vec(), 2, len)?;
    for e in list.chunks_exact(entry) {
        let name = String::from_utf8_lossy(&e[..256]);
        let name = name.trim_end_matches('\0').replace('\\', "/").to_lowercase();
        let parts: Vec<&str> = name.split('/').collect();
        if !matches!(parts[..], ["mods", _, "meta.lsx"]) {
            continue;
        }
        let (at, packed, size, flags) = if version == 18 {
            let high = u16::from_le_bytes(number(e, 260)?) as u64;
            (u32_at(e, 256)? as u64 | high << 32, u32_at(e, 264)? as usize, u32_at(e, 268)? as usize, e[263])
        } else {
            (u64_at(e, 256)?, u64_at(e, 264)? as usize, u64_at(e, 272)? as usize, u32_at(e, 284)? as u8)
        };
        let data = part(&mut f, at, packed)?;
        let data = unpack(data, flags & 15, size)?;
        return module(&String::from_utf8_lossy(&data)).map(Some);
    }
    Ok(None)
}

fn module(xml: &str) -> Result<Module> {
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim_end_matches('\0'))?;
    let node = doc.descendants().find(|n| n.has_tag_name("node") && n.attribute("id") == Some("ModuleInfo")).context("meta.lsx has no ModuleInfo")?;
    let get = |id: &str| node.children().find(|c| c.attribute("id") == Some(id)).and_then(|c| c.attribute("value")).unwrap_or("").to_string();
    let or = |v: String, other: &str| if v.is_empty() { other.to_string() } else { v };
    // 1.0.0.0, for the ones made before the number grew to 64 bits.
    let m = Module { folder: get("Folder"), name: get("Name"), uuid: get("UUID"), md5: get("MD5"), version: or(get("Version64"), "36028797018963968"), publish: or(get("PublishHandle"), "0") };
    if m.uuid.len() != 36 || !m.uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        bail!("meta.lsx has no valid UUID");
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "<?xml version=\"1.0\"?>\n<save>\n  <region id=\"ModuleSettings\">\n    <node id=\"root\">\n      <children>\n        <node id=\"Mods\">\n          <children>\n            <node id=\"ModuleShortDesc\">\n              <attribute id=\"UUID\" type=\"guid\" value=\"game\"/>\n            </node>\n          </children>\n        </node>\n      </children>\n    </node>\n  </region>\n</save>\n";

    #[test]
    fn the_list_goes_back_to_what_it_was() {
        let m = |u: &str| Module { uuid: u.into(), name: "A & \"B\"".into(), ..Default::default() };
        let two = with(LIST, &[], &[m("one"), m("two")]).unwrap();
        roxmltree::Document::parse(&two).unwrap();
        let at = |t: &str, u: &str| t.find(&format!("value=\"{u}\"")).unwrap();
        assert!(at(&two, "game") < at(&two, "one") && at(&two, "one") < at(&two, "two") && two.contains("A &amp; &quot;B&quot;"));
        let swapped = with(&two, &["one".into(), "two".into()], &[m("two"), m("one")]).unwrap();
        assert!(at(&swapped, "two") < at(&swapped, "one"));
        assert_eq!(with(&swapped, &["one".into(), "two".into()], &[]).unwrap(), LIST);
        assert!(with("<save/>", &[], &[m("one")]).is_err());
    }

    #[test]
    fn broken_paks_are_refused() {
        let p = std::env::temp_dir().join(format!("lin-mods-pak-{}", std::process::id()));
        for bad in [&b"LSPK"[..], b"LSPK\x12\0\0\0\xff\xff\xff\xff\0\0\0\0\xff\xff\xff\xff", b"LSPK\x12\0\0\0\x14\0\0\0\0\0\0\0\x08\0\0\0\xff\xff\xff\xff\0\0\0\0", b"nothing of the kind, really"] {
            fs::write(&p, bad).unwrap();
            assert!(meta(&p).is_err());
        }
        fs::remove_file(p).unwrap();
    }
}
