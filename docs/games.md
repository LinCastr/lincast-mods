# Adding a game

linmods knows the games in [`assets/games.toml`](../assets/games.toml). To add one, or to
change how one of those works, put a `.toml` file in `~/.config/linmods/games/` and open the
app again. Your definitions win over the built-in ones. `linmods games` says what is wrong
with a file it can't read.

A game with a mod loader needs four lines:

```toml
[[game]]
name = "Slime Rancher 2"
steam = [1657630]
loader = "melonloader"     # or "smapi", "bepinex", "files"
nexus = "slimerancher2"    # the game's name in Nexus addresses
# gamebanana = 1234        # its number on GameBanana, when the name there is another one
```

`steam` lists the AppIDs. Without it, and for games from other launchers, the name has to match
(capital letters and punctuation don't count).

The app downloads the list of this repository once a day (the switch for updates in the settings
turns it off too), so a game added here works without a new version of the app. Add one to `revision`, at the top of the
list, when you change it: the app leaves out a list older than the one it came with.

## Games without a loader

With `loader = "files"`, mods are files copied into the game folder. The app looks in the archive
for the first of these that it finds:

| Key | Meaning |
| --- | --- |
| `roots` | Folders that exist in the game folder. An archive that has one is laid over the game folder; when several of its folders have one, the app asks which to install. |
| `unreal` | `true` for Unreal Engine games: fills in `.pak` mods in `Content/Paks/~mods`, `LogicMods`, UE4SS and its Lua mods, and settings like `Engine.ini` in the prefix. The other keys can still change or add to it. |
| `marker` | A file or folder every mod has. The folder holding it is the mod, and goes to `mods`. |
| `markers` | The same for games whose kinds of mod go to different folders: a list of `{ has = "Info.json", to = "Mods" }`. `has` can be `"*.ext"`. The first that a folder has says where it goes. `versions = true`: it may be in a folder of the mod named as a version of the game (`42`). `all = true`: folders with the same name are different mods, not versions to choose from. |
| `inside` | What a mod puts directly in `mods`: folder names, or `"*.ext"`. |
| `beside` | A file, a folder (`"Name/"`) or `"*.ext"`, and where the folder of the archive that has it goes. Names come before `"*.ext"`. |
| `loose` | Loose files by extension (`pak`, or a longer `"partsbnd.dcx"`), and the folder each goes to. When they come in several folders, the app asks which. |

And these say where things go:

| Key | Meaning |
| --- | --- |
| `mods` | Where mods go. `""` is the game folder itself. |
| `wrap` | `true` when the game wants each mod in a folder of its own in `mods`: the one that has something of `inside`, or one with the archive's name. |
| `prefix` | Put before a mod folder's name when the archive doesn't name it. |
| `folders` | Mod folders whose name starts with the key go to another folder. |
| `user` | A folder of the Windows user where the game reads mods. The other keys call it `.linmods-user`, the name of the link that the app makes to it in the game folder. In a Linux game it is the same folder in your home, or in `~/.config/unity3d/` when it starts with `AppData/LocalLow/`. |
| `plugins` | The game has plugins with a load order: `skyrimse`, `skyrimvr`, `skyrim`, `enderal`, `enderalse`, `fallout4`, `fallout4vr`, `falloutnv`, `fallout3`, `oblivion`, `oblivionremastered`, `morrowind` or `starfield`. |
| `saves` | The game's saves, for profiles with their own: paths in the Windows user's folder (`"Documents/My Games/X/Saves"`), or `"~/..."` for a Linux game. |
| `settings` | The game's settings files, in the same way. |
| `launch` | Programs that have to start in the place of the game's: `{ name, has, program, with, args }`. When the file `has` is in the game folder, the app shows the launch option that starts `with` instead of `program`. |
| `needs` | What some mods don't work without: `{ name, mods, has, page }`. When a mod that is on has files like `mods` (`"folder/"` or `"*.ext"`) and none of the files of `has` is in the game folder, the app says so, with a link to `page`. |
| `lml` | `true` for Red Dead Redemption 2, whose archives mix several kinds of mod. The other keys about where files go aren't used. |
| `me3` | The name that [me3](https://github.com/garyttierney/me3) gives the game (`eldenring`, `nightreign`). The app offers to install it and starts the game with it: `Game/mod` is its package, and the `.dll` files in `Game/mods` its natives. |
| `patches` | `true` for the RE Engine: a mod's `.pak` files are linked in the game folder as the next patches of the game. |
| `addins` | Dragon Age: Origins' `AddIns.xml`, in the Windows user's folder. |
| `dlls` | DLLs that Proton has to load from the game folder, when a mod brings them. |

```toml
[[game]]
name = "The Witcher 3: Wild Hunt"
steam = [292030]
loader = "files"
nexus = "witcher3"
mods = "Mods"
roots = ["Mods", "DLC", "bin"]
marker = "content"
prefix = "mod"
folders = { dlc = "DLC" }
```

Every path has to stay inside the game folder. The app lists the mods it installed; in these games
it can't tell the ones you copied by hand from the game's own files.
