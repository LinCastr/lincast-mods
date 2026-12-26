//! Hades and Hades II: a mod is a folder in `Content/Mods` whose `modfile.txt` says which files of the game it changes,
//! and with what. Someone has to make those changes: this does what SGG Mod Importer does
//! (https://github.com/SGG-Modding/ModImporter, MIT), and also undoes them when no mod needs them.

use crate::deploy::{Deploy, KEPT, Names, exists};
use crate::games::{Game, Loader};
use crate::records::{self, Records, is_safe};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

const SCOPE: &str = "Content";
const MODS: &str = "Content/Mods";
/// Where Mod Importer keeps the game's files that it changed, and how it marks them.
const BACKUP: &str = "Content/Backup";
const IMPORTER: &str = "MODIFIED by Mod Importer";
const OURS: &str = "MODIFIED by lin-mods";

/// A file of the game with the changes of the mods in it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edited {
    /// Where the one without them is. Empty when there was none.
    pub kept: String,
    /// Of what the app wrote.
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Import,
    TopImport,
    Replace,
    Sjson,
    Csv,
}

#[derive(Debug, Clone, PartialEq)]
struct Step {
    mode: Mode,
    /// File of the mod, from the game folder.
    source: String,
    priority: i64,
}

/// File of the game → what the mods do to it, in order.
type Plan = BTreeMap<String, Vec<Step>>;

/// The folder of a mod and what is wrong with it.
type Wrong = Vec<(String, String)>;

/// The file that imports go to when a mod doesn't say.
fn default_target(g: &Game) -> Option<&'static str> {
    match g.def.filter(|_| g.loader == Loader::Files)?.nexus.as_deref()? {
        "hades" => Some("Scripts/RoomManager.lua"),
        "hades2" => Some("Scripts/RoomLogic.lua"),
        _ => None,
    }
}

pub fn applies(g: &Game) -> bool {
    default_target(g).is_some()
}

/// A package for Hell2Modding, the other loader of Hades II: its scripts don't go in the game's folders.
pub fn is_for_hell2modding(nexus: Option<&str>, files: &[PathBuf]) -> bool {
    let has = |dir: &Path, n: &str| files.iter().any(|f| f.parent() == Some(dir) && f.file_name().is_some_and(|x| x.eq_ignore_ascii_case(n)));
    let main = files.iter().filter(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case("main.lua"))).filter_map(|f| f.parent());
    nexus == Some("hades2") && main.into_iter().any(|d| has(d, "manifest.json") || d.parent().is_some_and(|up| d.ends_with("plugins") && has(up, "manifest.json")))
}

// ---- modfile.txt ---------------------------------------------------------------

/// The commands, each one as its words. `::` starts a comment, `-:` and `:-` are around one, and `;` ends a command
/// like the end of the line does. Between quotes, nothing of that counts.
fn commands(text: &str) -> Vec<Vec<String>> {
    let (mut out, mut comment) = (Vec::new(), false);
    for line in text.trim_start_matches('\u{feff}').lines() {
        let (mut words, mut word, mut quoted, mut rest) = (Vec::new(), String::new(), false, line);
        while let Some(c) = rest.chars().next() {
            let mut skip = c.len_utf8();
            if comment {
                (comment, skip) = if rest.starts_with(":-") { (false, 2) } else { (true, skip) };
            } else if c == '"' {
                words.push(std::mem::take(&mut word));
                quoted = !quoted;
            } else if quoted {
                word.push(c);
            } else if rest.starts_with("::") {
                break;
            } else if rest.starts_with("-:") {
                (comment, skip) = (true, 2);
            } else if c == ';' {
                words.push(std::mem::take(&mut word));
                out.push(std::mem::take(&mut words));
            } else if c == ',' || c.is_whitespace() {
                words.push(std::mem::take(&mut word));
            } else {
                word.push(c);
            }
            rest = &rest[skip..];
        }
        words.push(word);
        out.push(words);
    }
    out.iter_mut().for_each(|w| w.retain(|w| !w.is_empty()));
    out.retain(|w| !w.is_empty());
    out
}

/// `path` from the folder `from`, both from the game folder. `None` when it leaves the game's content.
fn inside(from: &str, path: &str) -> Option<String> {
    let mut out = PathBuf::from(from);
    for c in Path::new(&path.replace('\\', "/")).components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::ParentDir => drop(out.pop()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    let ok = out.starts_with(SCOPE) && out != Path::new(SCOPE) && !out.starts_with(BACKUP);
    ok.then(|| out.to_string_lossy().to_string())
}

struct Reader<'a> {
    dir: &'a Path,
    names: Names,
    target: &'a str,
    plan: Plan,
    wrong: Wrong,
}

impl Reader<'_> {
    fn complain(&mut self, folder: &str, what: String) {
        if !self.wrong.iter().any(|(f, w)| f == folder && *w == what) {
            self.wrong.push((folder.into(), what));
        }
    }

    /// The files that a name means: itself, or the ones in it when it is a folder.
    fn files(&mut self, from: &str, name: &str) -> Vec<String> {
        let Some(rel) = inside(from, name) else { return Vec::new() };
        let rel = self.names.fit(Path::new(&rel));
        let at = self.dir.join(&rel);
        let text = |p: &Path| p.to_string_lossy().to_string();
        if !at.is_dir() {
            return if at.is_file() { vec![text(&rel)] } else { Vec::new() };
        }
        let mut found: Vec<String> = fs::read_dir(at).into_iter().flatten().flatten().filter(|e| e.path().is_file()).map(|e| text(&rel.join(e.file_name()))).collect();
        found.sort();
        found
    }

    fn read(&mut self, folder: &str, modfile: &str, depth: u32) {
        let Ok(bytes) = fs::read(self.dir.join(modfile)) else { return };
        let from = modfile.rsplit_once('/').map_or("", |(d, _)| d);
        let mut to: Vec<String> = vec![self.target.into()];
        let mut priority = 100;
        for words in commands(&crate::fomod::decode(&bytes)) {
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let (mode, sources) = match words[..] {
                ["To", ref paths @ ..] => {
                    to = if paths.is_empty() { vec![self.target.into()] } else { paths.iter().map(|p| p.to_string()).collect() };
                    continue;
                }
                ["Load", "Priority", ref n @ ..] | ["Priority", ref n @ ..] => {
                    priority = n.first().map_or(100, |n| n.parse().unwrap_or(priority));
                    continue;
                }
                ["Include", ref paths @ ..] => {
                    for p in paths {
                        let files = self.files(from, p);
                        if files.is_empty() {
                            self.complain(folder, missing(p));
                        }
                        // One that includes itself would never end.
                        for f in files.iter().filter(|_| depth < 20) {
                            self.read(folder, f, depth + 1);
                        }
                    }
                    continue;
                }
                ["Top", "Import", ref s @ ..] => (Mode::TopImport, s),
                ["Import", ref s @ ..] => (Mode::Import, s),
                ["Replace", ref s @ ..] => (Mode::Replace, s),
                ["SJSON", ref s @ ..] => (Mode::Sjson, s),
                ["CSV", ref s @ ..] => (Mode::Csv, s),
                _ => {
                    self.complain(folder, tr!("the app doesn't know how to do \"{}\"", "o app não sabe fazer \"{}\"", words.join(" ")));
                    continue;
                }
            };
            for s in sources {
                let files = self.files(from, s);
                if files.is_empty() {
                    self.complain(folder, missing(s));
                }
                for t in &to {
                    let Some(t) = inside(SCOPE, t).filter(|t| !Path::new(t).starts_with(MODS)) else {
                        self.complain(folder, tr!("{t} is not a file of the game", "{t} não é um arquivo do jogo"));
                        continue;
                    };
                    let t = self.names.fit(Path::new(&t)).to_string_lossy().to_string();
                    let steps = self.plan.entry(t).or_default();
                    for source in files.iter().cloned() {
                        // Each of these goes above what is there, so the first to go in ends below.
                        if mode == Mode::TopImport {
                            steps.insert(0, Step { mode, source, priority: -priority });
                        } else {
                            steps.push(Step { mode, source, priority });
                        }
                    }
                }
            }
        }
    }
}

fn missing(name: &str) -> String {
    tr!("its file {name} is missing", "falta o arquivo {name} dele")
}

/// Folders of `Content/Mods` with a `modfile.txt`, the one that wins last: the ones that aren't of the app, and then
/// the app's from the bottom of its list.
fn folders(g: &Game, recs: &Records) -> Vec<String> {
    let place = |n: &str| {
        let at = format!("{MODS}/{n}/").to_lowercase();
        recs.mods.iter().rposition(|r| r.off.is_none() && r.files.iter().any(|f| f.to_lowercase().starts_with(&at)))
    };
    let at = g.dir().join(Names::new(g.dir()).fit(Path::new(MODS)));
    let mut out: Vec<String> = fs::read_dir(at).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    out.sort_by_key(|n| (place(n), n.to_lowercase()));
    out
}

fn plan(g: &Game, recs: &Records) -> (Plan, Wrong) {
    let mut r = Reader { dir: g.dir(), names: Names::new(g.dir()), target: default_target(g).unwrap_or(""), plan: Plan::new(), wrong: Wrong::new() };
    for folder in folders(g, recs) {
        let modfile = r.names.fit(Path::new(&format!("{MODS}/{folder}/modfile.txt")));
        r.read(&folder, &modfile.to_string_lossy(), 0);
    }
    for steps in r.plan.values_mut() {
        steps.sort_by_key(|s| s.priority);
    }
    r.plan.retain(|_, s| !s.is_empty());
    (r.plan, r.wrong)
}

// ---- The changes ---------------------------------------------------------------

/// The file with everything that the mods do to it. What can't be done is left out, and said in `wrong`.
fn changed(g: &Game, target: &str, clean: Option<&[u8]>, steps: &[Step], wrong: &mut Wrong) -> Vec<u8> {
    let mut now = clean.unwrap_or_default().to_vec();
    for s in steps {
        // The game runs the scripts from Content/Scripts.
        let line = format!("Import \"..{}\"", s.source.strip_prefix(SCOPE).unwrap_or(&s.source));
        let read = || fs::read(g.dir().join(&s.source)).with_context(|| s.source.clone());
        let new = match s.mode {
            Mode::Import => Ok([&now, format!("\n{line}").as_bytes()].concat()),
            Mode::TopImport => {
                let bom = if now.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 };
                Ok([&now[..bom], format!("{line}\n").as_bytes(), &now[bom..]].concat())
            }
            Mode::Replace => read(),
            Mode::Sjson => read().and_then(|m| sjson(&now, &m)),
            Mode::Csv => read().and_then(|m| csv(&now, &m)),
        };
        match new {
            Ok(n) => now = n,
            Err(e) => {
                let folder = s.source.split('/').nth(2).unwrap_or("").to_string();
                wrong.push((folder, tr!("the app couldn't make its changes in {target}: {e:#}", "o app não conseguiu fazer as mudanças dele em {target}: {e:#}")));
            }
        }
    }
    let mark = match Path::new(target).extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("lua") => format!("\n-- {OURS}\n"),
        Some("sjson") => format!("\n/* {OURS} */\n"),
        _ => String::new(),
    };
    now.extend(mark.as_bytes());
    now
}

fn text(b: &[u8]) -> Result<&str> {
    Ok(std::str::from_utf8(b)?.trim_start_matches('\u{feff}'))
}

/// A row with `<row` and `column>` says where the next ones go; `_append` puts them at the end and `_replace` changes
/// whole rows. Empty cells stay as they are.
fn csv(base: &[u8], map: &[u8]) -> Result<Vec<u8>> {
    let (mut rows, map) = (csv_rows(text(base)?), csv_rows(text(map)?));
    let (mut row, mut col, mut whole, mut append) = (0, 0, false, false);
    for new in map {
        match &new.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [r, c] if r.starts_with('<') && c.ends_with('>') => {
                (row, col, whole, append) = (r[1..].trim().parse()?, c[..c.len() - 1].trim().parse::<usize>()?, false, false);
                continue;
            }
            ["_append"] => {
                (append, whole) = (true, false);
                continue;
            }
            ["_replace"] => {
                (append, whole) = (false, true);
                continue;
            }
            _ => {}
        }
        if append {
            rows.push(new);
            continue;
        }
        let old = rows.get_mut(row).with_context(|| tr!("there is no line {row}", "não existe a linha {row}"))?;
        if whole {
            *old = new;
        } else {
            for (i, v) in new.into_iter().enumerate().filter(|(_, v)| !v.is_empty()) {
                let cell = old.get_mut(col + i).with_context(|| tr!("there is no line {row}", "não existe a linha {row}"))?;
                *cell = if v == "_delete" { String::new() } else { v };
            }
        }
        row += 1;
    }
    let cell = |c: &String| if c.contains([',', '"', '\n', '\r']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c.clone() };
    let mut out = String::from("\u{feff}");
    for r in rows {
        out += &(r.iter().map(cell).collect::<Vec<_>>().join(",") + "\r\n");
    }
    Ok(out.into())
}

fn csv_rows(t: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => cell.extend(chars.next()),
            '"' if quoted || cell.is_empty() => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.len() > 1 || r.iter().any(|c| !c.is_empty()));
    rows
}

/// The text formats of the game: JSON with `=`, without commas and with names that need no quotes.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Map(Vec<(String, Value)>),
    List(Vec<Value>),
    /// As it is written, quotes included.
    Plain(String),
    /// Taken out, or a place of a list that nothing is said about.
    Nothing,
}

impl Value {
    fn word(&self) -> Option<&str> {
        match self {
            Value::Plain(t) => Some(t.trim_matches('"')),
            _ => None,
        }
    }

    fn is(&self, word: &str) -> bool {
        self.word() == Some(word)
    }

    fn equals(&self, other: &Value) -> bool {
        let number = |v: &Value| v.word().and_then(|w| w.parse::<f64>().ok());
        match (self, other) {
            (Value::Plain(_), Value::Plain(_)) => self.word() == other.word() || number(self).is_some() && number(self) == number(other),
            _ => self == other,
        }
    }

    /// Has everything that `what` has.
    fn has(&self, what: &Value) -> bool {
        match (self, what) {
            (Value::Map(a), Value::Map(b)) => b.iter().all(|(k, v)| a.iter().any(|(n, x)| n == k && x.has(v))),
            (Value::List(a), Value::List(b)) => b.iter().enumerate().all(|(i, v)| a.get(i).is_some_and(|x| x.has(v))),
            (_, Value::Nothing) => true,
            _ => self.equals(what),
        }
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn fail<T>(&self, what: &str) -> Result<T> {
        bail!("{}", tr!("line {}: expected {what}", "linha {}: esperava {what}", self.text[..self.at].matches('\n').count() + 1))
    }

    fn until(&mut self, end: &str) -> Result<()> {
        match self.rest().find(end) {
            Some(n) => self.at += n + end.len(),
            None => return self.fail(end),
        }
        Ok(())
    }

    /// Goes to what comes next, over spaces, commas and comments.
    fn next(&mut self) -> Result<Option<char>> {
        loop {
            let rest = self.rest();
            if rest.starts_with("//") {
                self.at += rest.find('\n').unwrap_or(rest.len());
            } else if rest.starts_with("/*") {
                self.until("*/")?;
            } else {
                match rest.chars().next() {
                    Some(c) if c.is_whitespace() || c == ',' => self.at += c.len_utf8(),
                    c => return Ok(c),
                }
            }
        }
    }

    fn quoted(&mut self) -> Result<&'a str> {
        let from = self.at;
        if self.rest().starts_with("\"\"\"") {
            self.at += 3;
            self.until("\"\"\"")?;
            return Ok(&self.text[from..self.at]);
        }
        let mut escaped = false;
        for (i, c) in self.rest().char_indices().skip(1) {
            match c {
                '"' if !escaped => {
                    self.at += i + 1;
                    return Ok(&self.text[from..self.at]);
                }
                c => escaped = c == '\\' && !escaped,
            }
        }
        self.fail("\"")
    }

    fn bare(&mut self) -> Result<&'a str> {
        let rest = self.rest();
        let n = rest.find(|c: char| c.is_whitespace() || ",=:{}[]\"".contains(c)).unwrap_or(rest.len());
        let n = rest[..n].find("/*").or_else(|| rest[..n].find("//")).unwrap_or(n);
        if n == 0 {
            return self.fail("a value");
        }
        self.at += n;
        Ok(&rest[..n])
    }

    /// Up to `end`, or to the end of the file.
    fn map(&mut self, end: Option<char>, depth: u32) -> Result<Value> {
        let mut out: Vec<(String, Value)> = Vec::new();
        loop {
            let c = self.next()?;
            if c == end {
                self.at += c.map_or(0, char::len_utf8);
                return Ok(Value::Map(out));
            }
            let key = match c {
                None => return self.fail("}"),
                Some('"') => self.quoted()?.trim_matches('"').to_string(),
                _ => self.bare()?.to_string(),
            };
            if !matches!(self.next()?, Some('=' | ':')) {
                return self.fail("=");
            }
            self.at += 1;
            self.next()?;
            let v = self.value(depth)?;
            // The last one counts.
            match out.iter_mut().find(|(k, _)| *k == key) {
                Some((_, old)) => *old = v,
                None => out.push((key, v)),
            }
        }
    }

    fn value(&mut self, depth: u32) -> Result<Value> {
        if depth > 100 {
            return self.fail("}");
        }
        let rest = self.rest();
        match rest.chars().next() {
            Some('{') => {
                self.at += 1;
                self.map(Some('}'), depth + 1)
            }
            Some('[') => {
                let from = self.at;
                // [=[ text ]=]
                let equals = rest[1..].bytes().take_while(|b| *b == b'=').count();
                if equals > 0 && rest[1 + equals..].starts_with('[') {
                    self.until(&format!("]{}]", "=".repeat(equals)))?;
                    return Ok(Value::Plain(self.text[from..self.at].into()));
                }
                self.at += 1;
                let mut out = Vec::new();
                while self.next()? != Some(']') {
                    out.push(self.value(depth + 1)?);
                }
                self.at += 1;
                Ok(Value::List(out))
            }
            Some('"') => Ok(Value::Plain(self.quoted()?.into())),
            _ => Ok(Value::Plain(self.bare()?.into())),
        }
    }

    /// The whole file, and whether it has braces around it.
    fn file(text: &'a str) -> Result<(Value, bool)> {
        let mut p = Parser { text, at: 0 };
        let braces = p.next()? == Some('{');
        if braces {
            p.at += 1;
        }
        let v = p.map(braces.then_some('}'), 0)?;
        if p.next()?.is_some() {
            return p.fail("the end");
        }
        Ok((v, braces))
    }
}

fn write(v: &Value, level: usize, out: &mut String) {
    let pad = "  ".repeat(level);
    match v {
        Value::Map(m) => {
            *out += "{\n";
            write_map(m, level + 1, out);
            *out += &format!("{pad}}}");
        }
        Value::List(l) => {
            *out += "[\n";
            for v in l {
                *out += &format!("{pad}  ");
                write(v, level + 1, out);
                *out += "\n";
            }
            *out += &format!("{pad}]");
        }
        Value::Plain(t) => *out += t,
        Value::Nothing => {}
    }
}

fn write_map(m: &[(String, Value)], level: usize, out: &mut String) {
    for (k, v) in m {
        let bare = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        *out += &"  ".repeat(level);
        *out += &if bare { format!("{k} = ") } else { format!("\"{k}\" = ") };
        write(v, level, out);
        *out += "\n";
    }
}

/// What `map` does to `old`.
fn mapped(old: Value, map: Value) -> Value {
    let get = |m: &[(String, Value)], key: &str| m.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
    let on = |v: Option<Value>| v.is_some_and(|v| !v.is("false") && !v.is("0") && !v.is("null") && !v.is(""));
    let map = match map {
        // Places of a list, by number.
        Value::Map(m) if on(get(&m, "_sequence")) => {
            let mut list = Vec::new();
            for (k, v) in m {
                // Nobody means a list of thousands.
                if let Some(i) = k.parse::<usize>().ok().filter(|i| *i < 10_000) {
                    list.resize(list.len().max(i + 1), Value::Nothing);
                    list[i] = v;
                }
            }
            Value::List(list)
        }
        m => m,
    };
    match (old, map) {
        (old, Value::Nothing) => old,
        (_, m) if m.is("_delete") => Value::Nothing,
        (Value::List(mut old), Value::List(mut m)) => match m.first().and_then(Value::word) {
            Some("_append") => {
                old.extend(m.into_iter().skip(1));
                Value::List(old)
            }
            Some("_replace") => {
                m.remove(0);
                Value::List(m)
            }
            Some("_search") => search(Value::List(old), m.into_iter().nth(1)),
            _ => {
                old.resize(old.len().max(m.len()), Value::Nothing);
                for (o, v) in old.iter_mut().zip(m) {
                    *o = mapped(std::mem::replace(o, Value::Nothing), v);
                }
                Value::List(old)
            }
        },
        (Value::Map(mut old), Value::Map(mut m)) => {
            if let Some(s) = get(&m, "_search") {
                return search(Value::Map(old), Some(s));
            }
            if on(get(&m, "_replace")) {
                m.retain(|(k, _)| k != "_replace");
                return Value::Map(m);
            }
            for (k, v) in m {
                match old.iter_mut().find(|(n, _)| *n == k) {
                    Some((_, o)) => *o = mapped(std::mem::replace(o, Value::Nothing), v),
                    None => old.push((k, mapped(Value::Nothing, v))),
                }
            }
            Value::Map(old)
        }
        // New: there is nothing to add to, but what it says is still to be done.
        (_, m @ Value::List(_)) => mapped(Value::List(Vec::new()), m),
        (_, m @ Value::Map(_)) => mapped(Value::Map(Vec::new()), m),
        (_, m) => m,
    }
}

/// `pairs`: what an item has to have, and what to do to the ones that have it, one after the other.
fn search(mut old: Value, pairs: Option<Value>) -> Value {
    let Some(Value::List(pairs)) = pairs else { return old };
    for [what, map] in pairs.as_chunks::<2>().0 {
        let items: Vec<&mut Value> = match &mut old {
            Value::Map(m) => m.iter_mut().map(|(_, v)| v).collect(),
            Value::List(l) => l.iter_mut().collect(),
            _ => Vec::new(),
        };
        for v in items {
            if *v != Value::Nothing && v.has(what) {
                *v = mapped(std::mem::replace(v, Value::Nothing), map.clone());
            }
        }
    }
    old
}

fn without_nothing(v: Value) -> Value {
    match v {
        Value::Map(m) => Value::Map(m.into_iter().filter(|(_, v)| *v != Value::Nothing).map(|(k, v)| (k, without_nothing(v))).collect()),
        Value::List(l) => Value::List(l.into_iter().filter(|v| *v != Value::Nothing).map(without_nothing).collect()),
        v => v,
    }
}

fn sjson(base: &[u8], map: &[u8]) -> Result<Vec<u8>> {
    let (old, braces) = if base.is_empty() { (Value::Map(Vec::new()), true) } else { Parser::file(text(base)?)? };
    let (map, _) = Parser::file(text(map)?)?;
    let mut out = String::from(if base.starts_with(b"\xef\xbb\xbf") { "\u{feff}" } else { "" });
    match without_nothing(mapped(old, map)) {
        Value::Map(m) if !braces => write_map(&m, 0, &mut out),
        v => write(&v, 0, &mut out),
    }
    Ok(out.into())
}

// ---- In the game ---------------------------------------------------------------

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

fn contains(b: &[u8], what: &str) -> bool {
    b.windows(what.len()).any(|w| w == what.as_bytes())
}

/// Made by the app: also when someone changed it later.
fn is_ours(b: &[u8], e: &Edited) -> bool {
    sha256(b) == e.sha256 || contains(b, OURS)
}

/// What the target is without the changes of the mods, and whether that is what is in the game now.
fn clean(dir: &Path, target: &str, edited: Option<&Edited>, now: &Option<Vec<u8>>) -> Result<(Option<Vec<u8>>, bool)> {
    let read = |rel: &str| fs::read(dir.join(rel)).with_context(|| rel.to_string());
    let kept = |e: &Edited| if e.kept.is_empty() { Ok(None) } else { read(&e.kept).map(Some) };
    let Some(b) = now else { return Ok((None, true)) };
    if let Some(e) = edited.filter(|e| is_ours(b, e)) {
        return Ok((kept(e)?, false));
    }
    if contains(b, IMPORTER) {
        // Changed by Mod Importer, before the app or after it.
        let backup = format!("{BACKUP}{}", target.strip_prefix(SCOPE).unwrap_or(target));
        if let Ok(old) = read(&backup) {
            return Ok((match edited.filter(|e| is_ours(&old, e)) { Some(e) => kept(e)?, None => Some(old) }, false));
        }
        if dir.join(format!("{backup}.del")).exists() {
            return Ok((None, false));
        }
    }
    Ok((now.clone(), true))
}

/// Brings the game's files in line with the mods that are on. The caller holds the game's lock.
pub fn sync(g: &Game) -> Result<()> {
    let mut recs = records::load(g.steam.appid);
    let (plan, mut wrong) = plan(g, &recs);
    if plan.is_empty() && recs.edited.is_empty() {
        return Ok(());
    }
    let dir = g.dir().to_path_buf();
    let mut tx = Deploy::new(&dir);
    let tmp = records::data_dir().join(format!("{}.edit.tmp", g.steam.appid));
    let write = |tx: &mut Deploy, b: &[u8], to: &Path| -> Result<()> {
        fs::write(&tmp, b)?;
        let done = tx.copy(&tmp, to);
        let _ = fs::remove_file(&tmp);
        done
    };
    let mut any = false;
    let old = recs.edited.clone();

    // A mod that has the whole file came or went since: what was put away in its place has the changes in it.
    for (t, e) in old.iter().filter(|(t, e)| is_safe(t) && (e.kept.is_empty() || is_safe(&e.kept))) {
        let of_mods = recs.mods.iter().flat_map(|r| [r.replaced.get(t).cloned(), r.hidden.get(t).cloned(), r.off.as_ref().map(|o| format!("{o}/{t}"))]);
        let places: Vec<String> = of_mods.chain([recs.originals.get(t).cloned()]).flatten().filter(|p| is_safe(p)).collect();
        for p in places {
            if fs::read(dir.join(&p)).is_ok_and(|b| is_ours(&b, e)) {
                crate::folders::closed(g)?;
                any = true;
                if e.kept.is_empty() {
                    tx.set_aside(&dir.join(&p))?;
                    if recs.originals.get(t) == Some(&p) {
                        recs.originals.remove(t);
                    }
                } else {
                    write(&mut tx, &fs::read(dir.join(&e.kept))?, &dir.join(&p))?;
                }
            }
        }
    }

    let targets: std::collections::BTreeSet<&String> = plan.keys().chain(old.keys().filter(|t| is_safe(t))).collect();
    for t in targets {
        let at = dir.join(t);
        let now = if exists(&at) { Some(fs::read(&at).with_context(|| t.clone())?) } else { None };
        let entry = old.get(t).filter(|e| e.kept.is_empty() || is_safe(&e.kept));
        let (clean, in_use) = clean(&dir, t, entry, &now)?;
        let Some(steps) = plan.get(t) else {
            // No mod needs it any more.
            crate::folders::closed(g)?;
            any = true;
            match clean {
                Some(b) if !in_use => write(&mut tx, &b, &at)?,
                None if now.is_some() => drop(tx.set_aside(&at)?),
                _ => {}
            }
            if let Some(e) = recs.edited.remove(t).filter(|e| is_safe(&e.kept) && exists(&dir.join(&e.kept))) {
                tx.set_aside(&dir.join(e.kept))?;
            }
            continue;
        };
        let new = changed(g, t, clean.as_deref(), steps, &mut wrong);
        if entry.is_some() && now.as_ref() == Some(&new) {
            continue;
        }
        crate::folders::closed(g)?;
        any = true;
        let same = |e: &&Edited| if e.kept.is_empty() { clean.is_none() } else { clean.is_some() && fs::read(dir.join(&e.kept)).ok() == clean };
        let kept = match (entry.filter(same), &clean) {
            (Some(e), _) => e.kept.clone(),
            (None, clean) => {
                if let Some(e) = entry.filter(|e| !e.kept.is_empty() && exists(&dir.join(&e.kept))) {
                    tx.set_aside(&dir.join(&e.kept))?;
                }
                match clean {
                    Some(b) => {
                        let k = recs.keep_path(t);
                        write(&mut tx, b, &dir.join(&k))?;
                        k
                    }
                    None => String::new(),
                }
            }
        };
        write(&mut tx, &new, &at)?;
        recs.edited.insert(t.clone(), Edited { kept, sha256: sha256(&new) });
    }
    for (folder, what) in wrong {
        crate::log::line(&format!("{}: {folder}: {what}", g.steam.name));
    }
    if any {
        records::save(g.steam.appid, &recs)?;
        tx.commit();
        crate::mods::remove_empty(&dir.join(KEPT));
    }
    Ok(())
}

/// The mods that are on and that can't do all they want: name in the list, and what is wrong.
pub fn problems(g: &Game) -> Vec<(String, String)> {
    if !applies(g) {
        return Vec::new();
    }
    let recs = records::load(g.steam.appid);
    let (plan, mut wrong) = plan(g, &recs);
    for (t, steps) in &plan {
        let now = fs::read(g.dir().join(t)).ok();
        if let Ok((clean, _)) = clean(g.dir(), t, recs.edited.get(t), &now) {
            changed(g, t, clean.as_deref(), steps, &mut wrong);
        }
    }
    let name = |folder: String| {
        let at = format!("{MODS}/{folder}/").to_lowercase();
        recs.mods.iter().find(|r| r.off.is_none() && r.files.iter().any(|f| f.to_lowercase().starts_with(&at))).map(|r| r.name.clone()).unwrap_or(folder)
    };
    wrong.into_iter().map(|(folder, what)| (name(folder), what)).collect()
}

/// What to say when a mod that was just installed has a problem.
pub fn warning(g: &Game, name: &str) -> Option<String> {
    let found: Vec<String> = problems(g).into_iter().filter(|(n, _)| n == name).map(|(_, w)| w).collect();
    let more = if found.len() > 1 { format!(" (+{})", found.len() - 1) } else { String::new() };
    found.first().map(|w| format!("{w}{more}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_commands() {
        let text = "\u{feff}:: a comment\nLoad Priority 50; To \"Game/Text/en/Help Text.en.sjson\"\n-: Import \"no.lua\"\nImport \"no.lua\" :- SJSON a.sjson,b.sjson :: more\n\n\tTop Import \"x;y::z.lua\"\nTo\n";
        let got: Vec<String> = commands(text).iter().map(|w| w.join("|")).collect();
        assert_eq!(got, ["Load|Priority|50", "To|Game/Text/en/Help Text.en.sjson", "SJSON|a.sjson|b.sjson", "Top|Import|x;y::z.lua", "To"]);
    }

    #[test]
    fn nothing_leaves_the_content_of_the_game() {
        assert_eq!(inside("Content/Mods/A", "Sub\\..\\b.lua").as_deref(), Some("Content/Mods/A/b.lua"));
        assert_eq!(inside("Content/Mods/A", "../B/b.lua").as_deref(), Some("Content/Mods/B/b.lua"));
        for p in ["../../../x64/a.dll", "../../../../a", "/etc/passwd", "../../..", "../../Backup/a"] {
            assert_eq!(inside("Content/Mods/A", p), None, "{p}");
        }
    }

    fn map(old: &str, new: &str) -> String {
        String::from_utf8(sjson(old.as_bytes(), new.as_bytes()).unwrap()).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn changes_the_texts_of_the_game() {
        // As the game writes them, with comments, commas and names in quotes.
        let old = "{\r\n  lang = \"en\" // main\n  Texts = [\n    { Id = \"A\" DisplayName = \"Say \\\"hi\\\"\" }, /* two */\n    { \"Id\": \"B\", Size: 1.50 On = true }\n  ]\n}\n";
        assert_eq!(map(old, "{}"), r#"{ lang = "en" Texts = [ { Id = "A" DisplayName = "Say \"hi\"" } { Id = "B" Size = 1.50 On = true } ] }"#);
        assert_eq!(map(old, "{ Texts = [ \"_append\" { Id = \"C\" } ] New = [ \"_append\" 1 ] }"), r#"{ lang = "en" Texts = [ { Id = "A" DisplayName = "Say \"hi\"" } { Id = "B" Size = 1.50 On = true } { Id = "C" } ] New = [ 1 ] }"#);
        assert_eq!(map(old, "{ lang = \"_delete\" Texts = [ { Id = \"Z\" DisplayName = \"_delete\" } ] }"), r#"{ Texts = [ { Id = "Z" } { Id = "B" Size = 1.50 On = true } ] }"#);
        assert_eq!(map(old, "{ Texts = { _sequence = true 1 = { Size = 2 } } }"), r#"{ lang = "en" Texts = [ { Id = "A" DisplayName = "Say \"hi\"" } { Id = "B" Size = 2 On = true } ] }"#);
        assert_eq!(map(old, "{ Texts = [ \"_search\" [ { Size = 1.5 } { On = false } { Id = \"A\" } \"_delete\" ] ] }"), r#"{ lang = "en" Texts = [ { Id = "B" Size = 1.50 On = false } ] }"#);
        assert_eq!(map(old, "{ Texts = [ \"_replace\" 1 2 ] }"), r#"{ lang = "en" Texts = [ 1 2 ] }"#);
        assert_eq!(map("A = { B = 1 C = 2 }\nD = [=[ x } ]=]", "A = { _replace = true E = 3 }"), "A = { E = 3 } D = [=[ x } ]=]");
        for bad in ["{ A = ", "{ A 1 }", "{ A = 1 } }", "{ A = \"x }"] {
            assert!(sjson(bad.as_bytes(), b"{}").is_err(), "{bad}");
        }
        assert!(sjson("{ A = ".repeat(5000).as_bytes(), b"{}").is_err());
    }

    #[test]
    fn changes_the_tables_of_the_game() {
        let old = "\u{feff}Id,Text\r\nA,\"one, two\"\r\nB,x\r\n";
        let got = csv(old.as_bytes(), b"<1,1>\n\"say \"\"hi\"\"\"\n_delete\n_append\nC,y\n").unwrap();
        assert_eq!(String::from_utf8(got).unwrap(), "\u{feff}Id,Text\r\nA,\"say \"\"hi\"\"\"\r\nB,\r\nC,y\r\n");
        assert!(csv(old.as_bytes(), b"<9,0>\nx,y\n").is_err());
    }
}
