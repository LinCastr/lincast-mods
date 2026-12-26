# Research: mods of ELDEN RING

Read on 2026-12-26 in the source of the tools and the documentation of the mods. Nothing here was tried in the game:
there was no copy of it to try on.

## How it works today

| What | Loaded by | Where people put it |
| --- | --- | --- |
| Files of the game (`parts/`, `chr/`, `event/`, `msg/`, `menu/`, `script/`, `regulation.bin`) | Mod Engine 2 or me3 | `Game/mod/` |
| `.dll` mods | Elden Mod Loader (`dinput8.dll`), or Mod Engine 2 and me3 through their list | `Game/mods/` |
| Seamless Co-op (`ersc.dll`) | Its own launcher, or the list of Mod Engine 2. [Its documentation](https://ersc-docs.github.io/seamless-modding/) has the settings | `Game/SeamlessCoop/` |

- **Mod Engine 2 is over**: [the repository](https://github.com/soulsmods/ModEngine2) is archived, last change in 2024.
- **[me3](https://github.com/garyttierney/me3)** took its place (MIT or Apache-2.0, Rust, v0.14.0 of 2026-12-22). It has a
  native Linux program that starts the game through Proton, loads files *and* `.dll` mods, and also does Nightreign, Sekiro,
  Dark Souls III and Armored Core VI. One `.toml` profile says it all:
  - `[[packages]]` with a `path` for each mod, so each one keeps its own folder, anywhere. Nothing goes into the game's folder.
    When two have the same file the **last** wins (`mapping.rs`: a later insert takes the key).
  - `[[natives]]` with the `path` of each `.dll`, `load_early`, `load_before`/`load_after`.
  - `savefile`: another save for the game with mods.
  - It keeps the game off the official servers unless `start_online` is set.
- Open problems of me3 on Linux: it can pick the wrong Proton prefix when the game is on another drive
  ([#844](https://github.com/garyttierney/me3/issues/844)), and a window that doesn't show on CachyOS
  ([#854](https://github.com/garyttierney/me3/issues/854)).

## The conflicts

Neither loader merges anything: one file wins whole. What clashes, from the easiest to merge to the hardest:

| File | What it is | Merge |
| --- | --- | --- |
| `regulation.bin` | All the params: tables of weapons, enemies, items, prices | By field, against the game's own. Well understood |
| `msg/**/*.msgbnd.dcx` | Texts: FMG lists of ID → text | By ID. Simple once the container is read |
| `event/*.emevd.dcx` | Event scripts: events by ID | By event. The same event changed twice is a real conflict |
| `param/drawparam/*.gparam.dcx` | Lights and colours, a param of another kind | By field, later |
| `menu/`, `script/`, `action/*.hks`, `chr/*.anibnd.dcx` | Interface, AI, behaviour, animations | No safe automatic way: show who wins, let the user choose |

### regulation.bin

AES-256-CBC (key known, the IV is the first 16 bytes) → DCX (ZSTD since Shadow of the Erdtree, Kraken before) → BND4 with about
200 `.param` files. A param has rows with an ID; what is inside a row comes from
[Paramdex](https://github.com/soulsmods/Paramdex) (no licence stated).

The merge is what git does: the game's file is the base, what each mod changed is found by row and field, and all changes go over the
base. Only a field that two mods set to different values is a conflict, and there the order of the mods decides.

- [Smithbox](https://github.com/vawser/Smithbox) (GPL-3.0, like this project) does it in `ParamRegulationAutoMerge.cs`, and brings
  mods of older versions of the game up to date with the differences between the versions, which it ships.
- Its "Full Mod" merge (`ParamFullModAutoMerge.cs`) goes over two whole mod folders: containers entry by entry, events line by line, `.gparam`,
  animations (`.tae`), effects and dialogue (`.esd`), each against the game's own copy. It only works through its window, on Windows.
- The table definitions of ELDEN RING and the differences between all versions from 1.00.0 on are in its repository, under the same licence, so
  Paramdex isn't needed.
- [Auto Mod Merger](https://www.nexusmods.com/eldenring/mods/2963) (2023) only writes a `.bat` for DSMSPortable, and needs the `.csv` or
  `.massedit` sources of each mod, which most authors don't give.
- [ERRT](https://github.com/retr0gr4d3/ERRT) (GPL-3.0) is a small one to compare results with.
- [Ringward](https://github.com/marlonmarcello/ringward) is a new manager that does this on Windows, with Smithbox and me3.

The game's own `regulation.bin` is a loose file. Its texts and events are inside `Data*.bdt`, so merging those needs a reader of
these archives first, and of Kraken (`oozextract`, MIT, in Rust).

A mod made for an older version of the game carries all of the older tables. Compared with today's file, everything the game changed
since looks like a change of the mod, and the merge would undo the update. The version is in the BND4 header: without the base of
that version the mod must be refused or marked, never merged in silence.

## What is done

1 to 4 of the proposal below, as experimental, with what `packaging/eldenring.py` takes from Smithbox: `src/me3.rs`,
`src/regulation.rs`, `src/regulation/upgrade.rs`, `src/texts.rs`, `src/events.rs` and `src/archive.rs`. Nightreign starts with
me3 too, without joining. The mods stay in `Game/mod` and `Game/mods`, as before, and me3 reads them from there. Seamless Co-op
alone keeps its own launcher.

- An event belongs to the mod that changed it, whole. Only events 0 and 50, where every mod adds a line to start its own, are
  joined line by line.
- 185 of the 194 tables of 1.16.1 (in the file of a real mod, which changes the other 9) were taken back to 1.00 step by step, and
  every hash of Smithbox that was checked on the way matched.
  A mod made for 1.10.1 and brought back to 1.16.1 differs from the game's file only in what it changed.
- Texts and events have no version in them. Between tools, events also differ in numbers that the game doesn't use, which are
  ignored.

Tested with files made for it, with the files of real mods, and with the real me3 up to the point where it calls Proton. **Not
tested in the game**: the four questions at the end are still open. Nor were the archives of the game (`Data*.bhd`) read yet: the
reader was tested with one made for it.

## Proposal for linmods

1. **me3 instead of the two loaders.** The app downloads it, keeps each mod in its own folder and writes the profile. Files, `.dll`
   and Seamless Co-op in the same list; Mod Engine 2 and Elden Mod Loader stop being needed. A setup made by hand is found and
   left alone. A save of its own for the game with mods, on by default.
2. **`regulation.bin` merged at "Play"**, in Rust, into a folder of the app's that goes last in the profile. Conflicts by field, with the name of the
   mods. Mods of another version are refused with the reason, until 4.
3. **Texts and events**, by ID, in the same folder.
4. **Mods of older versions**, with Smithbox's differences.
5. The same for Nightreign, Sekiro, Dark Souls III and Armored Core VI.

To know before writing it: whether me3 starts the game on this app's Proton, whether Seamless Co-op loads as a `[[natives]]`, whether the game
reads a `regulation.bin` written by us, and the size limit that
[one post](https://www.bilibili.com/opus/989601374578671625) says exists since 1.16. All four need the game.

Left out: anything that unlocks DLC or touches Easy Anti-Cheat to play on the official servers.
