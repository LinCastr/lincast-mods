//! Interface language: the system's, or the one chosen in Settings. The .slint texts use Slint's
//! bundled translations (lang/<language>/LC_MESSAGES/lincast-mods.po). Messages built in Rust use
//! `tr!`: English and Portuguese in the code, the other languages in `messages.po`, beside it
//! (see tr/src/lib.rs). How to add a language: docs/translating.md.

use std::sync::atomic::{AtomicU8, Ordering};

/// Code in the settings and in the system, folder in `lang/`, and name. The position is the one
/// `tr!` uses.
pub const LANGS: [(&str, &str, &str); 3] = [("en", "en", "English"), ("pt", "pt_BR", "Português"), ("es", "es", "Español")];

static NOW: AtomicU8 = AtomicU8::new(0);

/// For `tr!`.
pub fn index() -> u8 {
    NOW.load(Ordering::Relaxed)
}

fn find(code: &str) -> Option<usize> {
    LANGS.iter().position(|(c, ..)| code.to_lowercase().starts_with(c))
}

fn of_system() -> usize {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).and_then(|v| find(&v)).unwrap_or(0)
}

/// `choice`: "auto", or a code of `LANGS`. Must run after the first window exists (Slint).
pub fn apply(choice: &str) {
    apply_without_ui(choice);
    let _ = slint::select_bundled_translation(LANGS[index() as usize].1);
}

/// Only for code that runs without a window (command line).
pub fn apply_without_ui(choice: &str) {
    let i = LANGS.iter().position(|(c, ..)| *c == choice).unwrap_or_else(of_system);
    NOW.store(i as u8, Ordering::Relaxed);
}

/// `tr!("Installed: {name}", "Instalado: {name}")`: picks the text for the current
/// language and formats it like `format!`.
#[macro_export]
macro_rules! tr {
    ($($t:tt)*) => { ::lincast_tr::tr!($($t)*) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// The text of the first quotes after each `start`.
    fn quoted(text: &str, start: &str) -> Vec<String> {
        let one = |t: &str| {
            let t = t.trim_start().strip_prefix('"')?;
            let mut escaped = false;
            let end = t.find(|c| {
                let end = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                end
            })?;
            Some(t[..end].to_string())
        };
        text.split(start).skip(1).filter_map(one).collect()
    }

    fn rust_texts(dir: &Path, out: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rust_texts(&p, out);
            } else if !p.ends_with("i18n.rs") {
                // `include_str!(` ends the same way.
                out.extend(quoted(&std::fs::read_to_string(p).unwrap().replace("_str!(", ""), "tr!("));
            }
        }
    }

    #[test]
    fn every_text_is_translated() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ids = |folder: &str, file: &str| {
            let text = std::fs::read_to_string(root.join("lang").join(folder).join("LC_MESSAGES").join(file)).unwrap();
            quoted(&text, "\nmsgid ").into_iter().filter(|t| !t.is_empty()).collect::<BTreeSet<_>>()
        };
        let window: BTreeSet<String> = quoted(&std::fs::read_to_string(root.join("ui/app.slint")).unwrap(), "@tr(").into_iter().collect();
        let mut messages = BTreeSet::new();
        rust_texts(&root.join("src"), &mut messages);
        assert!(window.len() > 100 && messages.len() > 400);
        for (_, folder, name) in &LANGS[1..] {
            assert_eq!(window.difference(&ids(folder, "lincast-mods.po")).collect::<Vec<_>>(), Vec::<&String>::new(), "{name}: window");
            if *folder != "pt_BR" {
                let have = ids(folder, "messages.po");
                assert_eq!(messages.difference(&have).collect::<Vec<_>>(), Vec::<&String>::new(), "{name}: messages");
                assert_eq!(have.difference(&messages).collect::<Vec<_>>(), Vec::<&String>::new(), "{name}: no longer used");
            }
        }
    }

    #[test]
    fn finds_the_language_of_the_system() {
        assert_eq!((find("pt_BR.UTF-8"), find("es_MX"), find("C")), (Some(1), Some(2), None));
    }
}
