# What people ask of mod managers

Read on 2026-12-25 in the public issue trackers and forums of other mod managers, on Windows and Linux, to choose what
to build. Votes are the thumbs up of the issue on that day. Reddit and nexusmods.com/news weren't read: neither opened
for the search.

## Built because of it, by priority

| # | What people say | Where | In lin-mods |
| --- | --- | --- | --- |
| 1 | An update of a mod broke my save and I can't go back | [Factorio](https://forums.factorio.com/viewtopic.php?p=692817), [r2modman guide](https://dev.to/andrewmarlow/game-update-broke-mods-rollback-profile-pin-versions-31hb) | Copies of the saves when the mods change |
| 2 | The game updated and the mods stopped, with no word why | [Vortex #5028](https://github.com/Nexus-Mods/Vortex/issues/5028) (9), [Valheim](https://www.lagzapper.com/blog/valheim-mods-not-working-after-1-0/) | Which mods lost files, and "Install again" |
| 3 | Let me keep one mod in an old version | [Vortex #23219](https://github.com/Nexus-Mods/Vortex/issues/23219) (5) | "Keep this version" |
| 4 | Show the changelog before updating | [Gale](https://github.com/Kesomannen/gale/issues) (2) | "What changed…" |
| 5 | Tell me what depends on a mod, and clean up what is left | [Gale #73](https://github.com/Kesomannen/gale/issues/73) (5) | Asked when turning off and removing |
| 6 | Open the game with a profile, from a shortcut | [r2modman #448](https://github.com/ebkr/r2modmanPlus/issues/448) (18) | "In the applications menu", `lin-mods play` |
| 7 | Mark the deprecated mods I have | [Gale #347](https://github.com/Kesomannen/gale/issues/347) (3) | In the list of mods |
| 8 | Copy my list of mods to show somebody | Vortex, Gale | In the profile menu |
| 9 | Hide mods I'll never want from the search | [Gale #509](https://github.com/Kesomannen/gale/issues/509) (5) | "Hide" in Browse |
| 10 | SMAPI from the Nexus isn't a mod like the others | found here | It installs SMAPI |
| 11 | A download fails and I have to start it again | [r2modman](https://github.com/ebkr/r2modmanPlus/issues) (2) | It tries again, from where it was |
| 12 | LOOT changed my order and I want the old one | [LOOT #735](https://github.com/loot/loot/issues/735), [#377](https://github.com/loot/loot/issues/377) | "Undo the sorting" |

## Asked a lot, and already here

A native Linux version ([the biggest request of Vortex](https://github.com/Nexus-Mods/Vortex/issues), 190 votes), profiles and copies of them,
groups and notes, single files off, games of GOG, Heroic and Lutris, collections, conflicts and order by dragging, missing
dependencies, finding the mod that breaks the game, going on with a download.

## Left out

| What | Why |
| --- | --- |
| Flatpak (34 and 35 votes in two of the trackers) | The sandbox gets in the way of the games' folders and of Proton: `packaging/README.md` |
| Hardlinks, symlinks or an overlay instead of copies | `docs/how-it-works.md`. The [complaints about hardlinks across drives](https://forums.nexusmods.com/topic/11142673-no-hardlink-deployment/) are about this too |
| Importing from Mod Organizer 2 and Vortex | Nothing to try it on yet; a wrong import can lose a setup of months |
| A version of the game per profile | Steam has no supported way to do it |
| The order of Kingdom Come: Deliverance II | Its list works another way: a mod that isn't in it doesn't load. It needs the game to be tried |
| A portable version | The AppImage already runs from any folder; its data stay in the user's folder |
