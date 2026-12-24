# Translating lincast-mods

A language is two files in `lang/<code>/LC_MESSAGES/`:

- `lincast-mods.po`: the texts of the window.
- `messages.po`: the messages the program builds (errors, notifications, the command line).

Portuguese has only the first one: its messages are in the code, next to the English ones.

## Fix a translation

Edit the `msgstr` line. Keep what is in braces (`{}`, `{name}`) and every `\n` and `\"`. Texts that
start with a space or a comma are joined to the text before them: keep that too.

## Add a language

1. Copy `lang/es` to `lang/<code>` (`fr`, `de`, …), change the `Language:` line and translate the
   `msgstr` lines.
2. Add the language at the end of `LANGS` in `src/i18n.rs`, and its folder at the end of `FILES` in
   `tr/src/lib.rs`, in the same order.
3. Run `cargo test`. It fails if a text is missing or a `{}` doesn't match.

A text without a translation shows up in English.
