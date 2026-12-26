//! The Witcher 3: two mods that change the same script of the game, and the game uses one. This makes a third with
//! the changes of all of them, in a mod folder of the app's own that wins over the others. What two mods change in
//! the same place isn't guessed: the one lower in the list stays out, and the app says so.

use crate::deploy::Deploy;
use crate::games::Game;
use crate::records::{self, Records};
use crate::witcher::{self, declared, inside, ws_files};
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// The game reads folders that start with "mod", the first by name when nothing else says so.
pub const FOLDER: &str = "mod0000_LinMods";
const SCRIPTS: &str = "content/content0/scripts";

/// A script of the game → the folders whose changes are in the joined one, the one that wins first.
pub type Joined = BTreeMap<String, Vec<String>>;

/// A mod folder and its scripts, by path in lowercase.
type Folder = (String, BTreeMap<String, PathBuf>);

/// The folders with scripts: first the app's, from the top of its list, and then what the user put there.
fn folders(g: &Game, order: &[String]) -> Vec<Folder> {
    let mut out: Vec<Folder> = Vec::new();
    for e in inside(g.dir(), "mods").and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let ours = name.eq_ignore_ascii_case(FOLDER) || name.eq_ignore_ascii_case(witcher::MERGED);
        if ours || !name.to_lowercase().starts_with("mod") {
            continue;
        }
        if let Some(at) = inside(&e.path(), "content").and_then(|c| inside(&c, "scripts")) {
            out.push((name, ws_files(&at).into_iter().map(|(rel, p)| (rel.to_lowercase(), p)).collect()));
        }
    }
    let place = |n: &str| order.iter().position(|o| o.eq_ignore_ascii_case(n)).unwrap_or(order.len());
    out.sort_by_key(|(n, _)| (place(n), n.to_lowercase()));
    out
}

fn plain(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The script of a mod with the game's own lines where only spaces are different, or a mod whose author's editor
/// changed the tabs would seem to change everything.
fn like(base: &str, text: &str) -> String {
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut read = |t: &str| {
        t.lines().fold(String::new(), |out, l| {
            let next = numbers.len();
            out + &format!("{}\n", numbers.entry(plain(l)).or_insert(next))
        })
    };
    let (from, to) = (read(base), read(text));
    let (mut old, mut new) = (base.lines(), text.lines());
    let mut out: Vec<&str> = Vec::new();
    // With this much around each change there is one piece, with every line.
    let patch = diffy::DiffOptions::new().set_context_len(base.len() + text.len()).create_patch(&from, &to).to_string();
    for l in patch.lines().skip_while(|l| !l.starts_with("@@")).skip(1) {
        match l.as_bytes().first() {
            Some(b' ') => {
                out.extend(old.next());
                new.next();
            }
            Some(b'-') => drop(old.next()),
            Some(b'+') => out.extend(new.next()),
            _ => {}
        }
    }
    if out.is_empty() { base.into() } else { out.join("\n") }
}

/// Gives a number to each line: what the merge reads can't be taken for one of its marks.
#[derive(Default)]
struct Lines {
    numbers: HashMap<String, usize>,
    text: Vec<String>,
}

impl Lines {
    fn read(&mut self, text: &str) -> String {
        let mut out = String::new();
        for l in text.lines() {
            let n = *self.numbers.entry(l.into()).or_insert_with(|| {
                self.text.push(l.into());
                self.text.len() - 1
            });
            out += &format!("{n}\n");
        }
        out
    }

    fn write(&self, numbers: &str) -> Vec<&str> {
        numbers.lines().filter_map(|n| self.text.get(n.parse::<usize>().ok()?)).map(String::as_str).collect()
    }
}

/// Whole pieces: functions, variables or statements, and not the half of something.
fn complete(lines: &[&str]) -> bool {
    let (mut depth, mut last) = (0i32, ' ');
    for l in lines {
        let l = l.split("//").next().unwrap_or("");
        for c in l.chars().filter(|c| !c.is_whitespace()) {
            depth += match c {
                '{' | '(' | '[' => 1,
                '}' | ')' | ']' => -1,
                _ => 0,
            };
            if depth < 0 {
                return false;
            }
            last = c;
        }
    }
    let first = lines.iter().map(|l| l.trim_start()).find(|l| !l.is_empty()).unwrap_or("");
    depth == 0 && matches!(last, ';' | '}') && !first.starts_with("else") && !lines.iter().any(|l| l.contains("/*") || l.contains("*/"))
}

/// Two mods that put something new in the same place: both can stay, when they are whole pieces with other names.
fn both(ours: &[&str], theirs: &[&str]) -> bool {
    let (a, b) = (declared(&ours.join("\n")), declared(&theirs.join("\n")));
    let vars = |l: &[&str]| l.iter().map(|l| plain(l)).filter(|l| l.split([' ', ':']).any(|w| w == "var")).collect::<Vec<_>>();
    let (va, vb) = (vars(ours), vars(theirs));
    complete(ours) && complete(theirs) && !a.iter().any(|n| b.contains(n)) && !va.iter().any(|n| vb.contains(n))
}

/// The changes of the two, or `None` when they change the same place.
fn merge(lines: &Lines, base: &str, ours: &str, theirs: &str) -> Option<String> {
    let marked = match diffy::MergeOptions::new().merge(base, ours, theirs) {
        Ok(t) => return Some(t),
        Err(t) => t,
    };
    let (mut out, mut part) = (String::new(), 0);
    let mut parts = [String::new(), String::new(), String::new()];
    for l in marked.lines() {
        match l.get(..7) {
            Some("<<<<<<<") => part = 1,
            Some("|||||||") => part = 2,
            Some("=======") => part = 3,
            Some(">>>>>>>") => {
                let [ours, base, theirs] = std::mem::take(&mut parts);
                if !lines.write(&base).iter().all(|l| l.trim().is_empty()) || !both(&lines.write(&ours), &lines.write(&theirs)) {
                    return None;
                }
                out += &(ours + &theirs);
                part = 0;
            }
            _ if part == 0 => out += &format!("{l}\n"),
            _ => parts[part - 1] += &format!("{l}\n"),
        }
    }
    Some(out)
}

/// Joins the scripts of the mods to the first one, leaving out the ones that don't fit. The second value says which
/// are in.
fn join(base: &str, mods: &[&str]) -> (String, Vec<usize>) {
    let mut lines = Lines::default();
    let from = lines.read(base);
    let texts: Vec<String> = mods.iter().map(|m| lines.read(&like(base, m))).collect();
    let count = |t: &str| {
        let mut n: HashMap<String, usize> = HashMap::new();
        declared(&lines.write(t).join("\n")).into_iter().for_each(|f| *n.entry(f).or_default() += 1);
        n
    };
    let before = count(&from);
    let (mut all, mut inside) = (texts[0].clone(), vec![0]);
    for (i, t) in texts.iter().enumerate().skip(1) {
        let Some(new) = merge(&lines, &from, &all, t) else { continue };
        // The same function twice, put in two places.
        let (a, b) = (count(&all), count(t));
        let most = |f: &String| [&before, &a, &b].iter().filter_map(|n| n.get(f)).max().copied().unwrap_or(0);
        if count(&new).iter().all(|(f, n)| *n <= most(f)) {
            all = new;
            inside.push(i);
        }
    }
    (lines.write(&all).join("\r\n") + "\r\n", inside)
}

/// Written as the game's own script is.
fn encode(text: &str, like: &[u8]) -> Vec<u8> {
    let wide = |mark: [u8; 2], f: fn(u16) -> [u8; 2]| mark.into_iter().chain(text.encode_utf16().flat_map(f)).collect();
    match like {
        [0xff, 0xfe, ..] => wide([0xff, 0xfe], u16::to_le_bytes),
        [0xfe, 0xff, ..] => wide([0xfe, 0xff], u16::to_be_bytes),
        [0xef, 0xbb, 0xbf, ..] => [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
        _ => text.as_bytes().to_vec(),
    }
}

struct Script {
    /// Path as the game has it.
    rel: String,
    text: String,
    bytes: Vec<u8>,
    from: Vec<String>,
}

/// Every script that has to be joined. `skip`: folders that won't work with this version of the game.
fn plan(g: &Game, order: &[String], skip: &[String]) -> Result<Vec<Script>> {
    let mut folders = folders(g, order);
    folders.retain(|(n, _)| !skip.iter().any(|s| s.eq_ignore_ascii_case(n)));
    let mut who: BTreeMap<&String, Vec<(&String, &PathBuf)>> = BTreeMap::new();
    for (name, files) in &folders {
        files.iter().for_each(|(f, p)| who.entry(f).or_default().push((name, p)));
    }
    who.retain(|_, l| l.len() > 1);
    if who.is_empty() {
        return Ok(Vec::new());
    }
    // What the user joined with Script Merger is theirs.
    let merger = inside(g.dir(), "mods").and_then(|d| inside(&d, witcher::MERGED)).and_then(|d| inside(&d, "content")).and_then(|d| inside(&d, "scripts"));
    let done: Vec<String> = merger.map(|d| ws_files(&d).into_iter().map(|(rel, _)| rel.to_lowercase()).collect()).unwrap_or_default();
    let mut out = Vec::new();
    for (rel, at) in ws_files(&g.dir().join(SCRIPTS)) {
        let key = rel.to_lowercase();
        let Some(mods) = who.get(&key).filter(|_| !done.contains(&key)) else { continue };
        let base = fs::read(&at).with_context(|| at.display().to_string())?;
        let texts = mods.iter().map(|(_, p)| Ok(witcher::text(&fs::read(p).with_context(|| p.display().to_string())?))).collect::<Result<Vec<_>>>()?;
        let same = |a: &String, b: &String| a.lines().map(plain).eq(b.lines().map(plain));
        if texts.iter().all(|t| same(t, &texts[0])) {
            continue;
        }
        let (text, inside) = join(&witcher::text(&base), &texts.iter().map(String::as_str).collect::<Vec<_>>());
        if inside.len() > 1 {
            out.push(Script { rel, bytes: encode(&text, &base), text, from: inside.into_iter().map(|i| mods[i].0.clone()).collect() });
        }
    }
    Ok(out)
}

/// Brings the joined scripts in line with the mods that are on, `order` from the top of the list. True when they
/// changed. The caller holds the game's lock.
pub fn sync(g: &Game, recs: &mut Records, order: &[String]) -> Result<bool> {
    let folder = |g: &Game| inside(g.dir(), "mods").unwrap_or_else(|| g.dir().join("Mods")).join(FOLDER);
    let scripts = folder(g).join("content/scripts");
    let there = |new: &[Script]| recs.joined.len() == new.len() && new.iter().all(|s| recs.joined.get(&s.rel) == Some(&s.from) && fs::read(scripts.join(&s.rel)).is_ok_and(|b| b == s.bytes));
    let mut new = if recs.apart { Vec::new() } else { plan(g, order, &[])? };
    if there(&new) {
        return Ok(false);
    }
    if !new.is_empty() {
        // Better two mods that aren't joined than a script that stops the game.
        let wrong = witcher::unfit(g);
        if !wrong.is_empty() {
            new = plan(g, order, &wrong)?;
        }
        let texts: Vec<(&str, &str)> = new.iter().map(|s| (s.rel.as_str(), s.text.as_str())).collect();
        let bad = witcher::unknown(g, &texts);
        new.retain(|s| !bad.contains(&s.rel));
        if there(&new) {
            return Ok(false);
        }
    }
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first", "feche {} antes", g.steam.name));
    }
    let mut tx = Deploy::new(g.dir());
    for old in recs.joined.keys().map(|r| scripts.join(r)).filter(|p| p.is_file()) {
        tx.set_aside(&old)?;
    }
    let tmp = records::data_dir().join(format!("{}.script.tmp", g.steam.appid));
    for s in &new {
        fs::write(&tmp, &s.bytes)?;
        let copied = tx.copy(&tmp, &scripts.join(&s.rel));
        let _ = fs::remove_file(&tmp);
        copied?;
    }
    recs.joined = new.into_iter().map(|s| (s.rel, s.from)).collect();
    records::save(g.steam.appid, recs)?;
    tx.commit();
    if folder(g).is_dir() {
        crate::mods::remove_empty(&folder(g));
    }
    Ok(true)
}

/// Turns the joining on or off for the game.
pub fn set(g: &Game, on: bool) -> Result<()> {
    if !witcher::applies(g) && !crate::me3::joins(g) {
        bail!("{}", tr!("only the scripts of The Witcher 3 and the files of ELDEN RING (with me3) can be joined", "só os scripts do The Witcher 3 e os arquivos do ELDEN RING (com o me3) podem ser juntados"));
    }
    let _lock = records::lock(g.steam.appid)?;
    let mut recs = records::load(g.steam.appid);
    recs.apart = !on;
    records::save(g.steam.appid, &recs)?;
    crate::bethesda::sync(g)
}

/// What is joined, to show: "map.ws: A, B".
pub fn list(g: &Game) -> Vec<String> {
    let recs = records::load(g.steam.appid);
    let names = witcher::names(&recs);
    let name = |f: &String| names.get(&f.to_lowercase()).cloned().unwrap_or_else(|| f.clone());
    let file = |f: &str| Path::new(f).file_name().map_or_else(|| f.to_string(), |n| n.to_string_lossy().to_string());
    recs.joined.iter().map(|(f, from)| format!("{}: {}", file(f), from.iter().map(name).collect::<Vec<_>>().join(", "))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "class Map\r\n{\r\n\tvar a : int;\r\n\r\n\tfunction Show()\r\n\t{\r\n\t\tDraw();\r\n\t\tif ( a )\r\n\t\t{\r\n\t\t\tHide();\r\n\t\t}\r\n\t}\r\n\r\n\tfunction Hide()\r\n\t{\r\n\t\ta = 1;\r\n\t}\r\n}\r\n";

    fn joined(mods: &[&str]) -> (String, Vec<usize>) {
        join(BASE, mods)
    }

    #[test]
    fn joins_what_is_apart() {
        let a = BASE.replace("Draw();", "Draw(); // faster\r\n\t\tMine();");
        // Another editor: no \r, and spaces for tabs.
        let b = BASE.replace("a = 1;", "a = 2;").replace("\r\n", "\n").replace('\t', "    ");
        let (text, inside) = joined(&[&a, &b]);
        assert_eq!(inside, [0, 1]);
        assert_eq!(text, a.replace("\t\ta = 1;", "        a = 2;"));
        assert_eq!(joined(&[&b, &a]).0, text, "the order doesn't matter when they don't touch the same place");
    }

    #[test]
    fn the_same_place_is_not_guessed() {
        let a = BASE.replace("a = 1;", "a = 2;");
        let b = BASE.replace("a = 1;", "a = 3;");
        let c = BASE.replace("Draw();", "DrawAll();");
        let (text, inside) = joined(&[&a, &b, &c]);
        assert_eq!(inside, [0, 2], "the one on top stays, and the third still fits");
        assert!(text.contains("a = 2;") && text.contains("DrawAll();") && !text.contains("a = 3;"));
        assert_eq!(joined(&[&a, &a, &b]).1, [0, 1]);
    }

    #[test]
    fn new_pieces_in_the_same_place_both_stay() {
        let at = "\r\n\tfunction Hide()";
        let put = |what: &str| BASE.replace(at, &format!("\r\n{what}{at}"));
        let a = put("\tfunction One()\r\n\t{\r\n\t\tif ( a ) { Draw(); }\r\n\t}\r\n");
        let b = put("\tfunction Two()\r\n\t{\r\n\t\tDraw();\r\n\t}\r\n");
        let (text, inside) = joined(&[&a, &b]);
        assert_eq!(inside, [0, 1]);
        assert!(text.find("One()").unwrap() < text.find("Two()").unwrap(), "{text}");
        assert_eq!(text.matches('{').count(), text.matches('}').count());
        // The same name, and half of something.
        assert_eq!(joined(&[&a, &b.replace("Two", "One")]).1, [0]);
        let half = BASE.replace("\t\tDraw();", "\t\tif ( b ) {\r\n\t\tDraw();\r\n\t\t}");
        assert_eq!(joined(&[&half, &BASE.replace("\t\tDraw();", "\t\tGo();\r\n\t\tDraw();")]).1, [0]);
        // One function in two places.
        let end = |t: &str| t.replace("\t\ta = 1;\r\n\t}\r\n", "\t\ta = 1;\r\n\t}\r\n\r\n\tfunction One() {}\r\n");
        assert_eq!(joined(&[&a, &end(BASE)]).1, [0]);
        let var = |n: &str| BASE.replace("\tvar a : int;", &format!("\tvar a : int;\r\n\tvar {n} : int;"));
        assert_eq!(joined(&[&var("x"), &var("y")]).1, [0, 1]);
    }

    #[test]
    fn keeps_the_way_the_game_writes() {
        assert_eq!(encode("é", b"class"), "é".as_bytes());
        assert_eq!(encode("é", &[0xff, 0xfe, 1]), [0xff, 0xfe, 0xe9, 0]);
        assert_eq!(witcher::text(&encode("é", &[0xef, 0xbb, 0xbf])), "é");
    }
}
