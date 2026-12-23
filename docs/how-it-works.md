# What the app does to your game folder

Mods go straight into the game folder, so the game runs modded from Steam, from its launcher or
from the app, with nothing mounted and nothing running in the background. In exchange, the app
keeps a record of every file it puts there, and this page says what that record is good for.

## Installing

- An install is one operation: if anything fails halfway, what was already copied is undone.
- An archive can only write inside the game folder. Paths that leave it, symbolic links and special
  files are refused.
- When a file is already there and belongs to another mod, the app asks. The other mod's copy is
  moved to `.lincast-replaced/`, not deleted, and comes back when the newer mod is removed.
- In games without a mod loader, the game's own files that a mod replaces are kept the same way.
- Settings you edited stay when a mod is reinstalled or updated.
- A script extender (SKSE and its siblings) has to start the game, so its loader takes the place of the
  game's launcher. The launcher is kept, and comes back when the extender is turned off or removed. To
  change the graphics settings in it, turn the extender off for a moment.

## Turning off and removing

- A mod that is off is out of the folders that the game reads (`.lincast-disabled/`), with its files
  intact.
- Removing sends the files to the system's trash. Files that another mod also installed stay.
- **Restore to vanilla** removes every mod the app installed, the loader if the app installed it, the
  settings and caches that the mods created in games started from the app, and puts the game's files
  back. It never takes mods you copied by hand, and it names them.
- Saves are never touched. A mod can still write things into a save that the game doesn't like without
  the mod: back them up before removing mods from a game in progress.

## Profiles

- A profile is a list, not a copy: which mods are on, whose copy is used when several have the same
  file, and the order of the plugins. Changing profile turns mods on and off, as you would by hand.
- The change is one operation: if a file can't be moved, the ones already moved go back and the profile
  stays the same. It is refused while the game is open.
- Installing, turning on and turning off only change the profile in use. Removing a mod takes it out of
  all of them, and the app asks first.
- The mods' settings, their versions and your saves are the same in every profile.

## Outside the game folder

| Where | What |
| --- | --- |
| `~/.local/share/lincast-mods/` | The records, one file per game. |
| `~/.config/lincast-mods/` | Preferences, and the games you define. |
| `~/.cache/lincast-mods/` | Icons, lists and downloads. Can be deleted. |
| System keyring | The Nexus API key. |
| The game's Wine prefix | The loader's DLL override (**Fix**) and, in Skyrim, Fallout, Oblivion and Starfield, the plugin list. `user.reg` is backed up first. |
| The game's `.ini`, in "My Games" | Permission to use loose files, in Fallout, Oblivion and Starfield. The old values are recorded and come back when no mod needs it. |

## Why no hardlinks, symlinks or overlay

Other managers keep every mod in a folder of their own and link it into the game. Here the installed
copy is the only one, so links would save no space. An overlay would leave the folder untouched, but
the game would only be modded when started by the app, and not from Steam.

## Updates of the app

The AppImage and the binary of the releases page look for a new version once a day, on GitHub. The
new file has to match the checksum GitHub publishes and has to start on your system before it replaces
the old one. Settings has a switch to turn this off. Every file is built by the repository's own
workflow, and you can check that:

```sh
gh attestation verify lincast-mods-x86_64.AppImage --repo LinCastr/lincast-mods
```
