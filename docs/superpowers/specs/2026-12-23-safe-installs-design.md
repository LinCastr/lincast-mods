# Safe installs

## Why

People trust a mod manager with a game folder only if it never loses track of a file and can
always put the game back. Today it can't. Reproduced on 2026-12-23 with BepInEx mods in a fake
Steam library:

- Two mods ship the same file: installing the second erases the first one's record, and
  removing the second deletes the shared file.
- Reinstalling a mod from a zip resets its edited config.
- A zip with `bepinex/Plugins/` creates a second folder beside `BepInEx/`; the mod is
  "installed" but never listed.

From reading the code: a failed install is not undone, and loader files are not recorded.

## Goals

1. Folder and file names match what is already there, whatever the letter case.
2. A config that already exists is never overwritten (`BepInEx/config`, `UserData`, SMAPI
   `config.json`).
3. Before a mod replaces another mod's file, the app names the owner and asks. The replaced
   copy is kept and comes back when the newer mod is removed.
4. An install that fails partway leaves the game folder as it was.
5. The loader's files are recorded. **Restore to vanilla** sends everything the app installed
   to the trash and puts back any game file that was replaced.

Non-goals: profiles, load order, hardlink or overlay deployment, Heroic/Lutris installs, the
rest of the linex → lin-mods rename.

## Approaches

- **Direct copy with an undo log and kept copies (chosen).** Fits the current code and the
  "simple, for people who never modded" aim. Costs a little disk space for replaced files.
- Staging folder with hardlinks, like Amethyst: easier restore, but a rewrite of every install
  path, and it fails when the staging folder and the game are on different drives.
- Overlay file system: cleanest, but needs mounts and a wrapper around each game launch.

## Design

- One module, `src/deploy.rs`, does every write to a game folder. It keeps an undo log and
  rolls back unless the install is committed. `install.rs`, `loaders.rs` and `r2modman.rs` use it.
- Replaced files go to `<game>/.linex-replaced/<owner>/<path>`, on the same drive, so moving
  them is instant. A game file (or one installed by hand) is kept under the owner `original`.
- `Record` gains `replaced`: its files that another mod currently covers. `Records` gains
  `loader` (archive name and files) and `originals`. All default to empty, so old records load.
- "Same mod" means same name, same Nexus mod, same Thunderstore package, or exactly the same
  set of files. That is an update and never asks. A mod's own folder is always an update.
- No question for identical files or for libraries in `UserLibs/`; the kept copy still applies.
- Asking: the window uses its existing confirmation dialog (Replace / Cancel). The command line
  stops and lists the files; `install --replace` goes ahead.
- Restore to vanilla: a button in the game's page with a confirmation, and
  `linex-mods restore <game>`. Mods installed by hand stay and are named in the result. A
  loader installed before this change has no record, so it stays too, and the result says so.

## Limits

- Undo covers errors, not a power cut. After one, replaced files are still in `.linex-replaced`.
- SMAPI has its own installer, so the app never removes it.

## My calls, open to change

- The dialog offers Replace or Cancel, not a per-file choice.
- Config files left by a removed mod follow today's behaviour (trash, if the mod shipped them).
