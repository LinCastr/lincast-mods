//! The Witcher 3 compiles the scripts (.ws) of the mods together with its own when it opens. A
//! mod can bring a whole script of the game, changed: made for another version of the game, it
//! calls what isn't there any more, nothing compiles and the game turns the mod off. This finds
//! those mods before the game does, by comparing them with the scripts of the installed game.

use crate::games::{Game, Loader};
use crate::problems::{Problem, Why};
use crate::records;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const SCRIPTS: &str = "content/content0/scripts";
/// Where Script Merger puts the scripts that it joined: they win over the ones of the mods.
const MERGED: &str = "mod0000_mergedfiles";

pub fn applies(g: &Game) -> bool {
    g.loader == Loader::Files && g.def.is_some_and(|d| d.nexus.as_deref() == Some("witcher3"))
}

/// Path inside `scripts`, in lowercase → what the script says.
type Scripts = BTreeMap<String, Script>;

/// The names of a script, without its comments and texts.
#[derive(Debug, Default, PartialEq)]
struct Script {
    words: HashSet<String>,
    /// Followed by a parenthesis.
    calls: HashSet<String>,
    /// Functions and events that it declares.
    has: HashSet<String>,
    /// Functions of the game that it changes from outside (`@wrapMethod`).
    wraps: HashSet<String>,
}

struct Mod {
    /// The one in the list.
    name: String,
    folder: String,
    scripts: Scripts,
}

/// The mods that are on and that the game won't take as they are.
pub fn check(g: &Game) -> Vec<Problem> {
    if !applies(g) {
        return Vec::new();
    }
    let mods = mods(g);
    let game = if mods.is_empty() { Scripts::new() } else { read(&g.dir().join(SCRIPTS)) };
    if game.is_empty() { Vec::new() } else { compare(&game, &mods) }
}

/// What to say when a mod that was just installed has a problem.
pub fn warning(g: &Game, name: &str) -> Option<String> {
    match check(g).into_iter().find(|p| p.name == name)?.why {
        Why::Scripts(what) => Some(tr!("it won't work with the version of the game you have: their scripts don't match in {what}. Look for a newer version on the mod's page, or for a mod that it needs.", "ele não vai funcionar na versão do jogo que você tem: os scripts não batem em {what}. Procure uma versão mais nova na página do mod, ou um mod de que ele precisa.")),
        Why::SameScript(file, with) => Some(tr!("it changes the same script as {with} ({file}), and the game uses only one of the two.", "ele muda o mesmo script que {with} ({file}), e o jogo usa só um dos dois.")),
        _ => None,
    }
}

fn mods(g: &Game) -> Vec<Mod> {
    let recs = records::load(g.steam.appid);
    let mut names: HashMap<String, &str> = HashMap::new();
    for r in recs.mods.iter().filter(|r| r.off.is_none()) {
        for f in &r.files {
            let mut parts = f.split('/');
            if parts.next().is_some_and(|p| p.eq_ignore_ascii_case("mods"))
                && let Some(folder) = parts.next()
            {
                names.insert(folder.to_lowercase(), &r.name);
            }
        }
    }
    let mut out = Vec::new();
    for e in inside(g.dir(), "mods").and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let folder = e.file_name().to_string_lossy().to_string();
        // The game skips folders with another start.
        let Some(at) = inside(&e.path(), "content").and_then(|c| inside(&c, "scripts")).filter(|_| folder.to_lowercase().starts_with("mod")) else { continue };
        let scripts = read(&at);
        if !scripts.is_empty() {
            let name = names.get(&folder.to_lowercase()).map_or_else(|| folder.clone(), |n| n.to_string());
            out.push(Mod { name, folder: folder.to_lowercase(), scripts });
        }
    }
    out.sort_by(|a, b| a.folder.cmp(&b.folder));
    out
}

/// A folder by its name in any letter case.
fn inside(dir: &Path, name: &str) -> Option<PathBuf> {
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)))
}

fn read(root: &Path) -> Scripts {
    let mut out = Scripts::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (p, Ok(kind)) = (e.path(), e.file_type()) else { continue };
            if kind.is_dir() {
                todo.push(p);
            } else if kind.is_file()
                && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ws"))
                && let (Ok(rel), Ok(b)) = (p.strip_prefix(root), fs::read(&p))
            {
                out.insert(rel.to_string_lossy().to_lowercase(), script(&text(&b)));
            }
        }
    }
    out
}

/// Scripts come in UTF-16, UTF-8 and the old encodings of Windows. Names are always ASCII.
fn text(b: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].as_chunks::<2>().0.iter().map(|c| f(*c)).collect::<Vec<_>>());
    match b {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(b).into_owned(),
    }
}

fn script(t: &str) -> Script {
    let mut s = Script::default();
    let b = t.as_bytes();
    let (mut i, mut last, mut note) = (0, "", "");
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => i = t[i..].find('\n').map_or(b.len(), |n| i + n),
            b'/' if b.get(i + 1) == Some(&b'*') => i = t[i + 2..].find("*/").map_or(b.len(), |n| i + n + 4),
            q @ (b'"' | b'\'') => {
                i += 1;
                // A text ends in its line: one quote too many doesn't hide the rest of the file.
                while i < b.len() && b[i] != q && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let end = b[i..].iter().position(|c| !c.is_ascii_alphanumeric() && *c != b'_').map_or(b.len(), |n| i + n);
                let word = &t[i..end];
                let call = b[end..].iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'(');
                if i > 0 && b[i - 1] == b'@' {
                    note = word;
                } else if last == "function" || last == "event" {
                    let changes = note.eq_ignore_ascii_case("wrapMethod") || note.eq_ignore_ascii_case("replaceMethod");
                    if changes { &mut s.wraps } else { &mut s.has }.insert(word.into());
                    note = "";
                } else if call && word != "wrappedMethod" {
                    s.calls.insert(word.into());
                }
                s.words.insert(word.into());
                last = word;
                i = end;
            }
            _ => i += 1,
        }
    }
    s
}

fn compare(game: &Scripts, mods: &[Mod]) -> Vec<Problem> {
    let known: HashSet<&String> = game.values().flat_map(|s| &s.words).collect();
    let added: HashSet<&String> = mods.iter().flat_map(|m| m.scripts.values()).flat_map(|s| &s.has).collect();
    let mut owners: HashMap<&String, usize> = HashMap::new();
    for f in game.values().flat_map(|s| &s.has) {
        *owners.entry(f).or_default() += 1;
    }
    let merged = mods.iter().find(|m| m.folder == MERGED);
    // The copy of Script Merger is the one the game reads.
    let used = |m: &Mod, file: &String| m.folder == MERGED || merged.is_none_or(|j| !j.scripts.contains_key(file));

    let mut out: Vec<Problem> = Vec::new();
    for m in mods {
        let mut wrong: BTreeSet<&String> = BTreeSet::new();
        let mut same = None;
        for (file, s) in m.scripts.iter().filter(|(f, _)| used(m, f)) {
            // What it uses and nobody has.
            wrong.extend(s.calls.iter().chain(&s.wraps).filter(|c| !known.contains(c) && !added.contains(c)));
            // What it took from the game when it replaced this script, and other scripts call.
            if let Some(old) = game.get(file) {
                let gone = old.has.iter().filter(|f| owners[f] == 1 && !added.contains(f));
                wrong.extend(gone.filter(|f| game.iter().any(|(at, s)| at != file && !m.scripts.contains_key(at) && s.calls.contains(*f))));
            }
            let twin = |o: &&Mod| o.name != m.name && o.folder != MERGED && o.scripts.get(file).is_some_and(|t| t != s);
            if same.is_none() && m.folder != MERGED {
                same = mods.iter().find(twin).map(|o| Why::SameScript(file.rsplit('/').next().unwrap_or(file).into(), o.name.clone()));
            }
        }
        let why = if wrong.is_empty() { same } else { Some(Why::Scripts(some(&wrong))) };
        if let Some(why) = why
            && !out.iter().any(|p| p.name == m.name)
        {
            out.push(Problem { name: m.name.clone(), why });
        }
    }
    out
}

/// The first names, and how many more there are.
fn some(names: &BTreeSet<&String>) -> String {
    let first = names.iter().take(3).map(|n| n.as_str()).collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(3) {
        0 => first,
        more => format!("{first} (+{more})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "class Map { function Show() { Draw(NewName()); } function NewName() : int {} }";
    const HUD: &str = "class Hud { event OnOpen() { map.NewName(); } function Draw(x : int) {} }";

    fn scripts(l: &[(&str, &str)]) -> Scripts {
        l.iter().map(|(p, t)| (p.to_string(), script(t))).collect()
    }

    fn a_mod(folder: &str, l: &[(&str, &str)]) -> Mod {
        Mod { name: folder.into(), folder: folder.to_lowercase(), scripts: scripts(l) }
    }

    fn found(mods: &[Mod]) -> Vec<(String, Why)> {
        compare(&scripts(&[("gui/map.ws", MAP), ("gui/hud.ws", HUD)]), mods).into_iter().map(|p| (p.name, p.why)).collect()
    }

    fn wrong(names: &str) -> Why {
        Why::Scripts(names.into())
    }

    #[test]
    fn reads_the_names_of_a_script() {
        let s = script("// Old()\n/* Older( */ @wrapMethod(CMap)\nfunction Show() { var t : string = \"Text(\"; Go (1); wrappedMethod(); }\n@addMethod(CMap) timer function Mine(a : int) { isn't }\nevent OnX() {}");
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        assert_eq!(s.wraps, set(&["Show"]));
        assert_eq!(s.has, set(&["Mine", "OnX"]));
        assert_eq!(s.calls, set(&["Go"]), "wrappedMethod is the way to call what a mod changes");
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("Go()".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(text(&wide), "Go()");
        script("'é\\");
        script("\"\\é ü\" /* é");
    }

    #[test]
    fn finds_scripts_of_another_version() {
        let up_to_date = MAP.replace("Show()", "Show(more : bool)");
        assert_eq!(found(&[a_mod("modA", &[("gui/map.ws", &up_to_date)])]), []);
        let calls_old = MAP.replace("Draw(", "OldDraw(");
        assert_eq!(found(&[a_mod("modA", &[("gui/map.ws", &calls_old)])]), [("modA".into(), wrong("OldDraw"))]);
        assert_eq!(found(&[a_mod("modA", &[("gui/map.ws", "class Map { function Show() { Draw(1); } }")])]), [("modA".into(), wrong("NewName"))], "the game's other scripts call it");
        // Scripts of its own, and changes from outside.
        assert_eq!(found(&[a_mod("modA", &[("local/a.ws", "@wrapMethod(Map) function Show() { wrappedMethod(); Mine(); } function Mine() { NewName(); }")])]), []);
        assert_eq!(found(&[a_mod("modA", &[("local/a.ws", "@wrapMethod(Map) function Hide() {}")])]), [("modA".into(), wrong("Hide"))]);
        // What another mod has is not missing.
        assert_eq!(found(&[a_mod("modA", &[("local/a.ws", "function A() { Shared(); }")]), a_mod("modLib", &[("local/lib.ws", "function Shared() {}")])]), []);
    }

    #[test]
    fn finds_two_mods_with_the_same_script() {
        let (a, b) = (MAP.replace("Draw(", "Show("), MAP.replace("Draw(", "OnOpen("));
        let two = || vec![a_mod("modA", &[("gui/map.ws", &a)]), a_mod("modB", &[("gui/map.ws", &b)])];
        let same = |with: &str| Why::SameScript("map.ws".into(), with.into());
        assert_eq!(found(&two()), [("modA".into(), same("modB")), ("modB".into(), same("modA"))]);
        let mut joined = two();
        joined.push(a_mod("mod0000_MergedFiles", &[("gui/map.ws", MAP)]));
        assert_eq!(found(&joined), []);
    }
}
