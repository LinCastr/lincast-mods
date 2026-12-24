//! The settings files of the mods, read into a list and changed in place: only the bytes of the
//! value are replaced, so comments, order and line endings stay as the mod wrote them.

use crate::deploy::{Deploy, exists};
use crate::games::{Game, Loader};
use crate::{mods, records};
use anyhow::{Context, Result, bail};
use std::fs;
use std::ops::Range;
use std::path::Path;

/// Larger files aren't settings that someone edits by hand.
const LIMIT: u64 = 2 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Bool,
    /// Whole numbers only, and the limits.
    Number(bool, Option<(f64, f64)>),
    Choice(Vec<String>),
    Text,
    /// A list or a value the app doesn't understand: shown as it is in the file.
    Raw,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub section: String,
    pub key: String,
    pub value: String,
    pub default: Option<String>,
    pub help: String,
    pub kind: Kind,
    /// Where the value is in the file.
    span: Range<usize>,
    /// Written as a string between quotes.
    quoted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    /// Path from the game folder.
    pub path: String,
    /// The mod it belongs to, or the file's name.
    pub name: String,
}

fn ext(p: &str) -> String {
    p.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// Is there anything for the list? Cheap: asked every time the mods are listed.
pub fn any(g: &Game) -> bool {
    let has = |sub: &str| fs::read_dir(g.dir().join(sub)).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.path().is_dir() || ext(&e.file_name().to_string_lossy()) == "cfg")));
    match g.loader {
        Loader::BepInEx => has("BepInEx/config"),
        Loader::MelonLoader => has("UserData"),
        Loader::Smapi => fs::read_dir(g.mods_dir()).is_ok_and(|d| d.flatten().any(|e| e.path().is_dir())),
        Loader::Files => records::load(g.steam.appid).mods.iter().any(|r| r.off.is_none() && r.files.iter().any(|f| ["ini", "toml", "cfg"].contains(&ext(f).as_str()))),
    }
}

/// The settings files of the mods that are on.
pub fn files(g: &Game) -> Vec<File> {
    let dir = g.dir();
    let mut out = Vec::new();
    let mut under = |sub: &str, name: &dyn Fn(&str, &str) -> String| {
        let mut found = Vec::new();
        crate::install::walk(&dir.join(sub), &mut found);
        for f in found {
            let Ok(rel) = f.strip_prefix(dir) else { continue };
            let rel = rel.to_string_lossy().to_string();
            if ext(&rel) == "cfg" && !fs::metadata(&f).is_ok_and(|m| m.len() > LIMIT) {
                let stem = rel.rsplit('/').next().unwrap_or(&rel).trim_end_matches(".cfg");
                let text = fs::read_to_string(&f).unwrap_or_default();
                out.push(File { name: name(&text, stem), path: rel });
            }
        }
    };
    match g.loader {
        // "## Settings file was created by plugin Better Cats v1.2.0"
        Loader::BepInEx => under("BepInEx/config", &|text, stem| {
            let made = text.lines().take(3).find_map(|l| l.trim_start_matches(['\u{feff}', '#', ' ']).strip_prefix("Settings file was created by plugin "));
            made.map_or(stem, |m| m.rsplit_once(" v").map_or(m, |(n, _)| n)).trim().to_string()
        }),
        Loader::MelonLoader => under("UserData", &|_, stem| stem.to_string()),
        Loader::Smapi => {
            for m in mods::list(g).into_iter().filter(|m| m.enabled) {
                // A download may be a folder with several mods inside.
                let mut found = Vec::new();
                crate::install::walk(&g.mods_dir().join(&m.id), &mut found);
                for f in found.iter().filter(|f| f.file_name().is_some_and(|n| n == "config.json")) {
                    let (Some(at), Ok(rel)) = (f.parent(), f.strip_prefix(dir)) else { continue };
                    let Some(man) = mods::manifest(&at.join("manifest.json")) else { continue };
                    out.push(File { path: rel.to_string_lossy().to_string(), name: mods::json_field(&man, "Name").unwrap_or(m.name.clone()) });
                }
            }
        }
        Loader::Files => {
            for r in records::load(g.steam.appid).mods.iter().filter(|r| r.off.is_none()) {
                for f in r.files.iter().filter(|f| ["ini", "toml", "cfg"].contains(&ext(f).as_str()) && records::is_safe(f)) {
                    if fs::metadata(dir.join(f)).is_ok_and(|m| m.is_file() && m.len() <= LIMIT) && !r.replaced.contains_key(f) && !r.hidden.contains_key(f) {
                        out.push(File { path: f.clone(), name: f.rsplit('/').next().unwrap_or(f).to_string() });
                    }
                }
            }
        }
    }
    out.sort_by_key(|f| (f.name.to_lowercase(), f.path.clone()));
    out
}

fn text_of(g: &Game, path: &str) -> Result<String> {
    if !records::is_safe(path) || !files(g).iter().any(|f| f.path == path) {
        bail!("{}", tr!("not a settings file: {path}", "não é um arquivo de ajustes: {path}"));
    }
    let bytes = fs::read(g.dir().join(path)).with_context(|| tr!("reading {path}", "lendo {path}"))?;
    String::from_utf8(bytes).ok().with_context(|| tr!("{path} isn't written in UTF-8", "{path} não está escrito em UTF-8"))
}

pub fn read(g: &Game, path: &str) -> Result<Vec<Entry>> {
    Ok(parse(&text_of(g, path)?, &ext(path)))
}

fn parse(text: &str, ext: &str) -> Vec<Entry> {
    if ext == "json" { json(text) } else { lines(text, ext) }
}

/// What a value without a declared type looks like.
fn guess(value: &str) -> Kind {
    if ["true", "false"].contains(&value.to_lowercase().as_str()) {
        Kind::Bool
    } else if value.parse::<i64>().is_ok() {
        // An .ini doesn't say whether 1 could be 1.5.
        Kind::Number(false, None)
    } else if value.parse::<f64>().is_ok_and(f64::is_finite) {
        Kind::Number(false, None)
    } else {
        Kind::Text
    }
}

/// `key = value` files: BepInEx .cfg, MelonLoader's TOML and .ini.
fn lines(text: &str, ext: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let (mut section, mut notes) = (String::new(), Vec::<String>::new());
    let mut at = 0;
    // Inside a list or text that goes on for several lines.
    let mut until: Option<&str> = None;
    for full in text.split_inclusive('\n') {
        let start = at;
        at += full.len();
        let line = full.trim_end_matches(['\r', '\n']);
        let t = line.trim_start_matches('\u{feff}').trim();
        if let Some(end) = until {
            if t.contains(end) {
                until = None;
            }
            continue;
        }
        if t.is_empty() {
            notes.clear();
        } else if let Some(note) = t.strip_prefix(['#', ';']) {
            notes.push(note.trim_start_matches(['#', ';']).trim().to_string());
        } else if let Some(s) = t.strip_prefix('[').and_then(|s| s.split_once(']')).map(|(s, _)| s) {
            section = s.trim_matches(['[', '"']).to_string();
            notes.clear();
        } else if let Some(eq) = line.find('=') {
            let after = &line[eq + 1..];
            let mut raw = after.trim();
            let toml = ext == "toml" || ext == "cfg" && raw.starts_with('"') && raw.len() > 1 && raw.ends_with('"');
            let first = start + eq + 1 + (after.len() - after.trim_start().len());
            if ext == "toml" || toml {
                if raw.starts_with("\"\"\"") || raw.starts_with("'''") {
                    until = (raw.matches(&raw[..3]).count() < 2).then_some(if raw.starts_with('"') { "\"\"\"" } else { "'''" });
                    notes.clear();
                    continue;
                }
                if raw.starts_with('[') && !raw.contains(']') {
                    until = Some("]");
                    notes.clear();
                    continue;
                }
                // A comment after the value.
                let end = if raw.starts_with('"') { string_end(raw).unwrap_or(raw.len()) } else { raw.find('#').unwrap_or(raw.len()) };
                raw = raw[..end].trim_end();
            } else if ext == "ini"
                && let Some(c) = raw.find(" ;").or(raw.find("\t;"))
            {
                raw = raw[..c].trim_end();
            }
            let quoted = toml && raw.starts_with('"') || ext == "toml" && raw.starts_with('"');
            let value = if quoted { serde_json::from_str(raw).unwrap_or_else(|_| raw.trim_matches('"').to_string()) } else { raw.to_string() };
            let mut e = Entry { section: section.clone(), key: line[..eq].trim().trim_matches('"').to_string(), kind: Kind::Text, value, default: None, help: String::new(), span: first..first + raw.len(), quoted };
            describe(&mut e, &notes, ext);
            notes.clear();
            out.push(e);
        }
    }
    out
}

/// Reads the comments over a value. BepInEx writes the type, the default and what is accepted.
fn describe(e: &mut Entry, notes: &[String], ext: &str) {
    let mut kind = if e.quoted { Kind::Text } else { guess(&e.value) };
    let mut help = Vec::new();
    let (mut choices, mut range, mut declared, mut several) = (None, None, None, false);
    for n in notes {
        if let Some(t) = n.strip_prefix("Setting type: ") {
            declared = Some(t.to_string());
        } else if let Some(d) = n.strip_prefix("Default value:") {
            e.default = Some(d.trim().to_string());
        } else if let Some(v) = n.strip_prefix("Acceptable values: ") {
            choices = Some(v.split(", ").map(String::from).collect::<Vec<_>>());
        } else if let Some(r) = n.strip_prefix("Acceptable value range: From ") {
            range = r.split_once(" to ").and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)));
        } else if n.starts_with("Multiple values can be set at the same time") {
            several = true;
        } else if !n.is_empty() {
            help.push(n.as_str());
        }
    }
    if ext == "toml" && !e.quoted && e.value.starts_with(['[', '{', '\'']) {
        kind = Kind::Raw;
    }
    if let Some(t) = &declared {
        kind = match t.as_str() {
            "Boolean" => Kind::Bool,
            "Single" | "Double" | "Decimal" => Kind::Number(false, range),
            "Int32" | "Int64" | "Int16" | "Byte" | "SByte" | "UInt16" | "UInt32" | "UInt64" => Kind::Number(true, range),
            _ => Kind::Text,
        };
    }
    if let Some(c) = choices.filter(|_| !several) {
        kind = Kind::Choice(c);
    }
    e.kind = kind;
    e.help = help.join("\n");
}

/// End of the string that starts at the first byte (a quote), after its closing quote.
fn string_end(s: &str) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in s.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// The values of a JSON file (comments and trailing commas allowed, as in SMAPI's), with the
/// objects around them as the section.
fn json(text: &str) -> Vec<Entry> {
    struct Reader<'a> {
        s: &'a str,
        at: usize,
        out: Vec<Entry>,
    }
    impl Reader<'_> {
        fn rest(&self) -> &str {
            &self.s[self.at..]
        }
        /// Skips spaces, commas and comments; returns the last comment.
        fn blank(&mut self) -> String {
            let mut note = String::new();
            loop {
                let r = self.rest();
                let skip = r.len() - r.trim_start_matches([' ', '\t', '\r', '\n', ',', '\u{feff}']).len();
                self.at += skip;
                let r = self.rest();
                let len = if r.starts_with("//") {
                    r.find('\n').unwrap_or(r.len())
                } else if r.starts_with("/*") {
                    r.find("*/").map_or(r.len(), |i| i + 2)
                } else {
                    return note;
                };
                note = r[..len].trim_start_matches(['/', '*']).trim_end_matches(['/', '*']).trim().to_string();
                self.at += len;
            }
        }
        fn string(&mut self) -> Option<String> {
            let raw = &self.rest()[..string_end(self.rest())?];
            let v = serde_json::from_str(raw).unwrap_or_else(|_| raw.trim_matches('"').to_string());
            self.at += raw.len();
            Some(v)
        }
        /// Skips a list, whose text is the value.
        fn list(&mut self) -> Option<()> {
            let mut depth = 0;
            loop {
                self.blank();
                match self.rest().chars().next()? {
                    '"' => _ = self.string()?,
                    c => {
                        self.at += c.len_utf8();
                        match c {
                            '[' | '{' => depth += 1,
                            ']' | '}' => depth -= 1,
                            _ => {}
                        }
                    }
                }
                if depth == 0 {
                    return Some(());
                }
            }
        }
        fn object(&mut self, section: &str, depth: u32) -> Option<()> {
            self.at += 1;
            loop {
                let mut help = self.blank();
                match self.rest().chars().next()? {
                    '}' => {
                        self.at += 1;
                        return Some(());
                    }
                    '"' => {}
                    _ => return None,
                }
                let key = self.string()?;
                self.blank();
                self.at += self.rest().strip_prefix(':').map(|_| 1)?;
                let more = self.blank();
                if !more.is_empty() {
                    help = more;
                }
                let start = self.at;
                let (value, kind, quoted) = match self.rest().chars().next()? {
                    '{' if depth < 16 => {
                        let inner = if section.is_empty() { key } else { format!("{section} / {key}") };
                        self.object(&inner, depth + 1)?;
                        continue;
                    }
                    '[' => {
                        self.list()?;
                        (self.s[start..self.at].to_string(), Kind::Raw, false)
                    }
                    '"' => (self.string()?, Kind::Text, true),
                    _ => {
                        let r = self.rest();
                        let len = r.find([',', '}', '\n', '\r', '/', ' ']).unwrap_or(r.len());
                        let v = r[..len].to_string();
                        self.at += len.max(1);
                        let kind = if v == "null" { Kind::Raw } else { guess(&v) };
                        (v, kind, false)
                    }
                };
                self.out.push(Entry { section: section.into(), key, value, default: None, help, kind, span: start..self.at, quoted });
            }
        }
    }
    let mut r = Reader { s: text, at: 0, out: Vec::new() };
    r.blank();
    if r.rest().starts_with('{') {
        r.object("", 0);
    }
    r.out
}

/// Checks a new value and writes it as the file does.
fn encode(e: &Entry, value: &str, json: bool) -> Result<String> {
    let value = value.trim();
    if value.contains(['\n', '\r']) && !e.quoted && e.kind != Kind::Raw {
        bail!("{}", tr!("the value has to be a single line", "o valor precisa ter uma linha só"));
    }
    match &e.kind {
        Kind::Bool => {
            let on = match value.to_lowercase().as_str() {
                "true" => true,
                "false" => false,
                _ => bail!("{}", tr!("{} is true or false", "{} é true ou false", e.key)),
            };
            let capital = e.value.starts_with(['T', 'F']);
            return Ok(match (on, capital) {
                (true, true) => "True",
                (false, true) => "False",
                (true, false) => "true",
                (false, false) => "false",
            }
            .into());
        }
        Kind::Number(whole, range) => {
            let n = if *whole { value.parse::<i64>().ok().map(|n| n as f64) } else { value.parse::<f64>().ok().filter(|n| n.is_finite()) };
            let n = n.with_context(|| if *whole { tr!("{} is a whole number", "{} é um número inteiro", e.key) } else { tr!("{} is a number", "{} é um número", e.key) })?;
            if let Some((min, max)) = range.filter(|(a, b)| n < *a || n > *b) {
                bail!("{}", tr!("{} goes from {min} to {max}", "{} vai de {min} a {max}", e.key));
            }
            // JSON has no "+1" nor ".5".
            if json && serde_json::from_str::<f64>(value).is_err() {
                return Ok(n.to_string());
            }
        }
        Kind::Choice(all) => {
            if !all.iter().any(|a| a == value) {
                bail!("{}", tr!("{} is one of: {}", "{} é um destes: {}", e.key, all.join(", ")));
            }
        }
        Kind::Raw if json => {
            mods::lenient_json(&format!("{{\"x\":{value}}}")).with_context(|| tr!("this isn't valid JSON", "isto não é JSON válido"))?;
        }
        Kind::Text | Kind::Raw => {}
    }
    Ok(if e.quoted { serde_json::to_string(value)? } else { value.to_string() })
}

/// The text of the file with one value changed. `i`: its place in the list `read` returned.
fn change(text: &str, ext: &str, i: usize, section: &str, key: &str, value: &str) -> Result<String> {
    let e = parse(text, ext).into_iter().nth(i).filter(|e| e.section == section && e.key == key);
    let e = e.with_context(|| tr!("the file changed; open it again", "o arquivo mudou; abra de novo"))?;
    let new = encode(&e, value, ext == "json")?;
    let out = format!("{}{new}{}", &text[..e.span.start], &text[e.span.end..]);
    // An odd value ("#", " ;") could be read as something else.
    let after = parse(&out, ext).into_iter().nth(i);
    if !after.is_some_and(|a| a.key == e.key && (a.value == value.trim() || a.kind == Kind::Bool || matches!(a.kind, Kind::Number(..)))) {
        bail!("{}", tr!("this file can't hold that value", "este arquivo não aceita esse valor"));
    }
    Ok(out)
}

pub fn set(g: &Game, path: &str, i: usize, section: &str, key: &str, value: &str) -> Result<()> {
    if crate::proton::running(&g.steam) {
        bail!("{}", tr!("close {} first: it writes these files when it closes", "feche {} antes: ele grava estes arquivos ao fechar", g.steam.name));
    }
    let _lock = records::lock(g.steam.appid)?;
    let text = text_of(g, path)?;
    let new = change(&text, &ext(path), i, section, key, value)?;
    if new == text {
        return Ok(());
    }
    // A link would be replaced by a file of its own.
    let at = fs::canonicalize(g.dir().join(path))?;
    let root = fs::canonicalize(g.dir())?;
    if !at.starts_with(&root) {
        bail!("{}", tr!("{path} is a link to outside the game folder", "{path} é um link para fora da pasta do jogo"));
    }
    write(g.dir(), &at, &new)
}

fn write(dir: &Path, at: &Path, text: &str) -> Result<()> {
    let tmp = std::env::temp_dir().join(format!("lin-mods-setting-{}", std::process::id()));
    let result = (|| {
        fs::write(&tmp, text)?;
        let mut tx = Deploy::new(dir);
        tx.copy(&tmp, at)?;
        tx.commit();
        anyhow::ensure!(exists(at));
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEPINEX: &str = "## Settings file was created by plugin Better Cats v1.2.0\r\n## Plugin GUID: com.x.cats\r\n\r\n[General]\r\n\r\n## Turns the cats on.\r\n## Restart needed.\r\n# Setting type: Boolean\r\n# Default value: true\r\nEnabled = true\r\n\r\n# Setting type: Single\r\n# Default value: 1\r\n# Acceptable value range: From 0 to 10\r\nSpeed = 1.5\r\n\r\n[Look]\r\n# Setting type: CatColor\r\n# Default value: Black\r\n# Acceptable values: Black, White\r\nColor = Black\r\n\r\n# Setting type: String\r\n# Default value: \r\nName = \r\n";

    fn get<'a>(all: &'a [Entry], key: &str) -> (usize, &'a Entry) {
        all.iter().enumerate().find(|(_, e)| e.key == key).unwrap()
    }

    fn put(text: &str, ext: &str, key: &str, value: &str) -> Result<String> {
        let all = parse(text, ext);
        let (i, e) = get(&all, key);
        change(text, ext, i, &e.section, key, value)
    }

    #[test]
    fn bepinex_settings() {
        let all = parse(BEPINEX, "cfg");
        assert_eq!(all.len(), 4);
        assert_eq!((all[0].kind.clone(), all[0].help.as_str(), all[0].default.as_deref()), (Kind::Bool, "Turns the cats on.\nRestart needed.", Some("true")));
        assert_eq!(all[1].kind, Kind::Number(false, Some((0.0, 10.0))));
        assert_eq!((all[2].section.as_str(), all[2].kind.clone()), ("Look", Kind::Choice(vec!["Black".into(), "White".into()])));
        assert_eq!(put(BEPINEX, "cfg", "Enabled", "false").unwrap(), BEPINEX.replace("Enabled = true", "Enabled = false"));
        assert_eq!(put(BEPINEX, "cfg", "Name", "Tom = #1").unwrap(), BEPINEX.replace("Name = ", "Name = Tom = #1"));
        for (k, v) in [("Speed", "11"), ("Speed", "fast"), ("Color", "Red"), ("Enabled", "yes"), ("Name", "a\nb")] {
            assert!(put(BEPINEX, "cfg", k, v).is_err(), "{k} = {v}");
        }
    }

    #[test]
    fn json_settings() {
        let text = "{\n  // The key to press\n  \"Key\": \"F5\",\n  \"Speed\": 2,\n  \"On\": true, /* x */\n  \"Deep\": { \"List\": [1, \"a]\", 3], \"Path\": \"C:\\\\x\", },\n  \"None\": null\n}";
        let all = parse(text, "json");
        assert_eq!(all.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["Key", "Speed", "On", "List", "Path", "None"]);
        assert_eq!((all[0].help.as_str(), all[3].section.as_str(), all[3].value.as_str(), all[4].value.as_str()), ("The key to press", "Deep", "[1, \"a]\", 3]", "C:\\x"));
        assert_eq!(put(text, "json", "Path", "D:\\\"y\"").unwrap(), text.replace(r#""C:\\x""#, r#""D:\\\"y\"""#));
        assert_eq!(put(text, "json", "List", "[]").unwrap(), text.replace("[1, \"a]\", 3]", "[]"));
        assert!(put(text, "json", "List", "[1").is_err() && put(text, "json", "Speed", "x").is_err());
        assert_eq!(put(text, "json", "On", "false").unwrap(), text.replace("true", "false"));
        // Broken files don't stop the app.
        for bad in ["", "{", "{\"a\"", "{\"a\":", "{\"a\": [", "[1]", "{\"a\": \"", "{a: 1}"] {
            parse(bad, "json");
        }
    }

    #[test]
    fn toml_and_ini_settings() {
        let toml = "[Cats]\n# How many\nCount = 3\nName = \"Tom \\\"T\\\"\" # note\nList = [\n  1,\n  2 ]\nOn = false\nPos = [1, 2]\n";
        let all = parse(toml, "toml");
        assert_eq!(all.iter().map(|e| (e.key.as_str(), e.value.as_str())).collect::<Vec<_>>(), [("Count", "3"), ("Name", "Tom \"T\""), ("On", "false"), ("Pos", "[1, 2]")]);
        assert_eq!(put(toml, "toml", "Name", "Ana").unwrap(), toml.replace(r#""Tom \"T\"""#, "\"Ana\""));
        let ini = "[Main]\niSize=10 ; pixels\r\nbOn = True\r\nsName=a b\r\n";
        assert_eq!(put(ini, "ini", "iSize", "20").unwrap(), ini.replace("10", "20"));
        assert_eq!(put(ini, "ini", "bOn", "false").unwrap(), ini.replace("True", "False"));
        assert!(put(ini, "ini", "sName", "a ; b").is_err(), "the rest would be a comment");
    }
}
