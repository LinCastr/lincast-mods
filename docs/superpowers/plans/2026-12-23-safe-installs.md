# Safe installs: implementation plan

**Goal:** no install or removal ever loses track of a file, and a game can go back to vanilla.

**Spec:** [safe-installs-design](../specs/2026-12-23-safe-installs-design.md). Built inline, test first.

## Constraints

- Old `<appid>.json` records must load unchanged (every new field has a serde default).
- Every visible string: `tr!(en, pt)` in Rust; `@tr` plus a `.po` entry in Slint.
- Record paths are used only when they stay inside the game folder.
- Tests run only against a temporary HOME. Clippy clean with `-D warnings`.

## Task 1: `src/deploy.rs`

- `Names::new(base)`, `fit(&mut self, rel: &Path) -> PathBuf`: spells each part as it is on disk,
  or as an earlier path of the same archive spelled it.
- `Deploy::new(dir)`, `copy(src, dst)`, `move_to(from, to)`, `commit(self)`. Dropping it without
  `commit` undoes everything in reverse. Moves fall back to copy + delete across drives.
- Tests: `names_follow_the_disk`, `rollback_restores_everything`, `commit_keeps_the_new_files`.

## Task 2: records

- `Record.replaced: BTreeMap<String, String>` (file → kept copy); `Records.originals` (same
  shape); `Records.loader: Option<LoaderRecord { name, files, dirs }>`; `Records.kept: u64`,
  the counter behind `.linmods-replaced/<n>/<path>`. The highest n is the copy to bring back.
- `Records::same_mod(&Record)`: same Nexus mod, else same Thunderstore package, else same name,
  or the same set of files. Same mod → files are merged, so an optional file from the same
  Nexus page never drops the main one.

## Task 3: installs, removal, command line

- `install_archive(.., replace: bool)`; returns `Conflict { files: Vec<(file, owner)> }` before
  writing anything when `replace` is false.
- `mods::uninstall` brings back the covered copy. `mods::restore(game) -> Restored`.
- `install --replace`, `restore <game>`.
- Tests in `tests/cli.rs`: `shared_file_asks_and_comes_back`, `edited_config_survives_reinstall`,
  `letter_case_follows_the_game_folder`, `failed_install_leaves_no_trace`,
  `optional_file_keeps_the_main_mod`, `restore_puts_the_game_back`,
  `restore_leaves_mods_installed_by_hand`.

## Task 4: loader and r2modman import

- `loaders::install` extracts to a temporary folder, then places files through `Deploy` and
  saves `LoaderRecord`. The network-free half is `loaders::place`, so it can be tested.
- `r2modman::import` goes through `Deploy` too.

## Task 5: window

- Conflicts open the existing dialog (Replace / Cancel) from all three install paths.
- "Restore to vanilla" on the game page, with a confirmation.

## Review focus

- Removing the older of two mods that share a file must not touch the newer one's copy.
- Updating a mod while another mod covers one of its files.
- A mod that is disabled while it is updated stays disabled.
- Records written by the previous version, where two mods list the same `UserLibs` file.
- A game file that existed before the loader (`version.dll`) returns on restore.
