//! What the author says that changed since the version of a mod that is installed.

use crate::mods::Mod;
use crate::{gamebanana, nexus, thunderstore};
use anyhow::{Result, bail};

/// How much of it fits in a dialog.
const LINES: usize = 16;
const LONG: usize = 220;

/// The lines, the newest version first. Empty: the author wrote nothing.
pub fn since(m: &Mod, newest: Option<&str>) -> Result<Vec<String>> {
    let lines = match (&m.ts_key, &m.nexus) {
        (Some((ns, name)), _) => {
            let version = match newest {
                Some(v) => v.to_string(),
                None => thunderstore::latest(ns, name)?,
            };
            thunderstore::changelog(ns, name, &version)?.map(|t| from_text(&t, m.version.as_deref().unwrap_or_default())).unwrap_or_default()
        }
        (_, Some(s)) if !gamebanana::is(&s.domain) => nexus::changes(&s.domain, s.mod_id, s.file_id)?,
        _ => bail!("{}", tr!("the site of this mod doesn't say", "o site deste mod não diz")),
    };
    Ok(cut(lines))
}

fn cut(lines: Vec<String>) -> Vec<String> {
    let more = lines.len() > LINES;
    let mut out: Vec<String> = lines.into_iter().take(LINES).map(|l| if l.chars().count() > LONG { l.chars().take(LONG).collect::<String>() + "…" } else { l }).collect();
    if more {
        out.push(tr!("… the rest is on its page.", "… o resto está na página dele."));
    }
    out
}

/// A CHANGELOG.md down to the title of the installed version.
fn from_text(text: &str, installed: &str) -> Vec<String> {
    let has = |line: &str, v: &str| !v.is_empty() && line.split(|c: char| !c.is_ascii_alphanumeric() && c != '.').any(|w| w.trim_start_matches(['v', 'V']).trim_matches('.') == v);
    let title = |l: &str| l.starts_with('#') || l.starts_with("**");
    let mut out = Vec::new();
    for l in text.lines().map(str::trim) {
        if title(l) && has(l, installed) {
            break;
        }
        let heading = l.starts_with('#');
        let plain = l.trim_start_matches('#').trim().replace("**", "").replace('`', "");
        let plain = plain.strip_prefix(['-', '*', '+']).map_or(plain.clone(), |l| format!("• {}", l.trim()));
        if plain.is_empty() || heading && plain.to_lowercase().trim_end_matches(':') == "changelog" {
            continue;
        }
        out.push(plain);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_new() {
        let text = "# Changelog\n\n## 1.3.0\n- **Fixed** the `door`\n* More\n## v1.2.10\n- Not 1.2.1\n\n## [1.2.1] - 2026-01-01\n- Old\n";
        assert_eq!(from_text(text, "1.2.1"), ["1.3.0", "• Fixed the door", "• More", "v1.2.10", "• Not 1.2.1"]);
        assert_eq!(from_text(text, "1.2.10").len(), 3);
        assert_eq!(from_text(text, "").len(), 7);
        assert_eq!(cut(vec!["a".repeat(500); 40]).len(), LINES + 1);
        assert_eq!(cut(vec!["a".repeat(500)])[0].chars().count(), LONG + 1);
    }
}
