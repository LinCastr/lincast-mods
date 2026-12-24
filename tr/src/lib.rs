//! `tr!`: a text in the language of the interface. English and Portuguese are written in the
//! code; the other languages come from `lang/<language>/LC_MESSAGES/messages.po` when the app is
//! compiled, so a wrong `{}` in a translation is an error of the build. A text without a
//! translation stays in English.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};
use std::collections::HashMap;
use std::sync::OnceLock;

/// The languages that come from a file, in the order of `i18n::Lang`, after English and Portuguese.
const FILES: [&str; 1] = ["es"];

/// msgid → msgstr, both as they are written between the quotes. In a .po file and in Rust a quote,
/// a backslash and a new line are written the same way.
fn table(lang: &str) -> HashMap<String, String> {
    let path = format!("{}/lang/{lang}/LC_MESSAGES/messages.po", std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let (mut out, mut id) = (HashMap::new(), String::new());
    for l in text.lines() {
        let quoted = |start: &str| l.strip_prefix(start)?.trim().strip_prefix('"')?.strip_suffix('"').map(String::from);
        if let Some(v) = quoted("msgid ") {
            id = v;
        } else if let Some(v) = quoted("msgstr ").filter(|v| !v.is_empty()) {
            out.insert(std::mem::take(&mut id), v);
        }
    }
    out
}

fn tables() -> &'static Vec<HashMap<String, String>> {
    static T: OnceLock<Vec<HashMap<String, String>>> = OnceLock::new();
    T.get_or_init(|| FILES.iter().map(|l| table(l)).collect())
}

fn is(t: &TokenTree, c: char) -> bool {
    matches!(t, TokenTree::Punct(p) if p.as_char() == c)
}

/// `tr!("Installed: {name}", "Instalado: {name}")`, with arguments after them like `format!`.
#[proc_macro]
pub fn tr(input: TokenStream) -> TokenStream {
    let all: Vec<TokenTree> = input.into_iter().collect();
    let (en, pt) = match all.as_slice() {
        [TokenTree::Literal(en), c, TokenTree::Literal(pt), ..] if is(c, ',') => (en, pt),
        _ => panic!("tr!(\"English\", \"Português\", arguments...)"),
    };
    let args = &all[3..];
    let raw = en.to_string();
    let key = raw.trim_start_matches('"').strip_suffix('"').unwrap_or(&raw);

    // match crate::i18n::index() { 1 => format!(pt), 2 => format!(es), _ => format!(en) }
    let mut arms = TokenStream::new();
    let mut arm = |pattern: TokenTree, text: Literal| {
        let inner: TokenStream = std::iter::once(TokenTree::Literal(text)).chain(args.iter().cloned()).collect();
        arms.extend([pattern, punct('=', true), punct('>', false), ident("format"), punct('!', false), TokenTree::Group(Group::new(Delimiter::Parenthesis, inner)), punct(',', false)]);
    };
    arm(TokenTree::Literal(Literal::u8_unsuffixed(1)), pt.clone());
    for (i, t) in tables().iter().enumerate() {
        if let Some(text) = t.get(key) {
            let mut l: Literal = format!("\"{text}\"").parse().unwrap_or_else(|_| panic!("translation: {text}"));
            // Variables named in the text are looked up where the text is.
            l.set_span(en.span());
            arm(TokenTree::Literal(Literal::u8_unsuffixed(i as u8 + 2)), l);
        }
    }
    arm(ident("_"), en.clone());

    let mut out: TokenStream = "match crate::i18n::index()".parse().unwrap();
    out.extend([TokenTree::Group(Group::new(Delimiter::Brace, arms))]);
    // In braces, so it can be used anywhere an expression can.
    TokenTree::Group(Group::new(Delimiter::Brace, out)).into()
}

fn ident(s: &str) -> TokenTree {
    if s == "_" { "_".parse::<TokenStream>().unwrap().into_iter().next().unwrap() } else { TokenTree::Ident(Ident::new(s, Span::call_site())) }
}

fn punct(c: char, joint: bool) -> TokenTree {
    TokenTree::Punct(Punct::new(c, if joint { Spacing::Joint } else { Spacing::Alone }))
}
