<div align="center">

<img src="assets/lin-mods.svg" width="104" alt="lin-mods logo">

# lin-mods

**A native Linux mod manager for Steam, Heroic, Lutris, Bottles and Faugus games.**<br>
Installs mods in the right place, keeps a record of every file, and can undo all of it.

![Linux](https://img.shields.io/badge/platform-Linux-1d2026?style=flat-square&logo=linux&logoColor=white)
![Rust](https://img.shields.io/badge/made%20with-Rust-1d2026?style=flat-square&logo=rust&logoColor=white)
![Slint](https://img.shields.io/badge/UI-Slint-1d2026?style=flat-square)
![License](https://img.shields.io/badge/license-GPL--3.0-4d8eff?style=flat-square)
![Status](https://img.shields.io/badge/status-early%20but%20usable-e0b04a?style=flat-square)

<img src="docs/screenshots/main.png" alt="lin-mods showing Stardew Valley mods" width="860">

</div>

## Why

Modding a Windows game on Linux means unzipping archives, guessing which folder each file
goes to, and then finding out Proton silently ignored the mod loader. lin-mods does the
boring part: it finds your games, installs mods in the right place, keeps track of
what each mod put where, and tells you when something won't load.

It is a small native app (Rust + Slint): about 30 MB of RAM, no browser engine inside.

## Features

**Finding mods**
- **Browse** tab in every game: search the **Nexus**, **Thunderstore** or **GameBanana** without
  leaving the app. Results show what you already have, what has a newer version, and the same mod installed
  from another site. The Nexus can be filtered by date, category, language and tags.
- The website buttons, Nexus **"Mod Manager Download"** and Thunderstore **"Install with Mod
  Manager"**, open straight in lin-mods.
- **Updates** one by one or all at once. Mods of the Nexus come without opening the site for Premium
  accounts; with a free one, each page opens on the right file and one click brings the mod back.
- **Downloads** in a queue you can pause, resume and cancel, checked before they are used. The files
  are kept, to install again or go back to an older version.

**Mods**
- Install from `.zip`, `.7z` or `.rar`, by button or by **dragging files** onto the window. An
  install that fails partway is undone.
- Turn mods on and off without deleting them. Removing sends to the trash everything the mod
  installed, and keeps what other mods still use.
- When two mods have the same file, the app says so and asks. The other copy is kept, and the
  **Order** or **Conflicts** tab changes who wins without reinstalling.
- **FOMOD installers** open their own steps, with pictures.
- **Versions**: change to another version of a mod. Updating keeps the settings you edited.
- See the files of a mod and turn single ones off; select several mods at once; put them in groups and
  write notes.
- **Mod settings** tab: change the settings of BepInEx, MelonLoader and SMAPI mods, and other `.ini`
  files, without opening them.
- After the game closes, the app says **which mods didn't load and why**, from the log of SMAPI, BepInEx or
  MelonLoader.
- **Find a broken mod**: half of the mods go off at a time, you say whether the problem is still there,
  and the app narrows it down to one. Then everything goes back as it was.
- **Restore to vanilla** sends every mod the app installed, and the loader if the app installed it, to
  the trash, with the files that the mods created while you played. Mods you installed by hand stay.

**Lists of mods**
- **Profiles**: several lists of mods for one game, each with its order and, if you want, its own
  settings and saves. The mods are on disk once.
- **Share** a profile as a code or a file. Codes from r2modman and the Thunderstore app work here, and
  the ones made here work there.
- **Nexus collections** the way their author made them: options, order, patches and plugins. Premium
  accounts install everything at once; free ones get the pages one at a time, because the Nexus asks
  for a click.
- **Wabbajack** lists for Skyrim and Fallout, chosen from its gallery, without Mod Organizer. Merged patches are the exception,
  and the app says so before downloading.
- **Import an r2modman profile** into the game folder, so the game runs modded straight from Steam.

**Skyrim, Fallout, Oblivion and Starfield**
- **Plugins** turned on with their mod, in load order, with the ones that need a missing file marked,
  and sorted by LOOT's own library and lists.
- **Script extenders** (SKSE, F4SE, NVSE and the others) start with the game, from Steam too, and loose
  textures work with no .ini to edit.
- **Tools** tab: xEdit, DynDOLOD, BodySlide and others run in the game's prefix. The app downloads xEdit
  and Pandora for you. What they create
  becomes a mod.

**Knowing what you have**
- Icons, names, versions and authors, and a mark for where each mod came from.
- **Update check** for Nexus and Thunderstore mods. Thunderstore mods update in one click.
- **Missing dependencies**, with the pages to get them. Thunderstore's install by themselves.
- Warns when a mod is installed twice, or was made for a different loader.
- Warns when Proton will ignore the mod loader and **fixes it in one click**, in the game's own prefix.
  Installs the Visual C++ runtime through protontricks when it is missing (Steam games).
- Installs **MelonLoader** or **BepInEx** in Unity games.

**Updates**
- The AppImage and the binary from the releases page update themselves: once a day the app looks for a
  new version, checks its checksum and that it starts, and uses it from the next time you open it.
  There is a switch in Settings.

**Looks**
- Dark and minimal, with the game art from your Steam library.
- Optional colors from your wallpaper (wallust or pywal palette), updated live.
- Works with a **controller**, a finger or the keyboard alone, and with screen readers. Full screen in
  the Steam Deck's game mode.
- English, Brazilian Portuguese and Spanish, following the system language
  ([add yours](docs/translating.md)).

<div align="center">
<img src="docs/screenshots/wallust.png" alt="lin-mods with wallpaper colors" width="720">
<br><sub>Wallpaper colors (wallust).</sub>
</div>

## Supported games

Any game from Steam (native or Flatpak, every library folder), Heroic (Epic, GOG, Amazon,
sideloaded), Lutris, Bottles or Faugus Launcher that has, or can get, one of:

| Loader | Games | Install from the app |
| --- | --- | --- |
| SMAPI | Stardew Valley | yes |
| MelonLoader | Unity games (Mono and IL2CPP) | yes |
| BepInEx | Unity games (Mono and IL2CPP) | yes |

Games without a loader work too when the app knows where their mods go:

- **Skyrim**, **Fallout** 3, New Vegas and 4, **Morrowind**, **Oblivion** (and Remastered), **Starfield**
- **Mount & Blade II: Bannerlord**, **Blade and Sorcery**, **7 Days to Die**, **No Man's Sky**, **Dragon
  Age: Origins**, **Sekiro**, **Dark Souls III**
- **Baldur's Gate 3**, **Elden Ring**, **Cyberpunk 2077**, **The Witcher 3**, **Kingdom Come:
  Deliverance** I and II
- **Resident Evil** 2, 3, 4, 7, Village and Requiem, **Monster Hunter** Rise, Wilds and World, **Devil
  May Cry 5**, **Dragon's Dogma 2**, **Street Fighter 6**
- **Hogwarts Legacy**, **Palworld**, **S.T.A.L.K.E.R. 2**, **Clair Obscur: Expedition 33**, **Black Myth:
  Wukong**, **TEKKEN 8**, **Ready or Not**, **Stellar Blade**, **Final Fantasy VII** Remake and Rebirth, and other Unreal Engine games through **Add game**
- **Red Dead Redemption 2** (script mods, Lenny's Mod Loader, and loose textures)
- **RimWorld**, **The Sims 4**

Bannerlord mods also have to be ticked in the game's own launcher. Mods for Red Dead Redemption 2 are for the
story: take them out before going into Red Dead Online, where they can get you banned.

Most of these were tested with made-up games and mods, not with every real one: if something goes to the
wrong place, [say so](https://github.com/LinCastr/lincast-mods/issues). You can
[add a game with a few lines of TOML](docs/games.md).

Games that run through Proton need the loader DLL to be loaded from the game folder
(`WINEDLLOVERRIDES="winhttp=n,b"` for BepInEx, `version=n,b` for MelonLoader). lin-mods
checks for it and sets it in the prefix (`user.reg`, backed up first) when you press **Fix**.

What the app writes, keeps and undoes is in [docs/how-it-works.md](docs/how-it-works.md).

## Install

Download the AppImage from the [releases page](https://github.com/LinCastr/lincast-mods/releases/latest),
allow it to run and open it:

```sh
chmod +x lin-mods-x86_64.AppImage
./lin-mods-x86_64.AppImage
```

The same page has the program alone (`lin-mods-x86_64`). Both need glibc 2.35 or newer (Ubuntu
22.04, Debian 12, Fedora 36, Arch) and update themselves.

On Arch, [packaging/aur/PKGBUILD](packaging/aur/PKGBUILD) builds a package with `makepkg -si`. To build
it yourself anywhere, with Rust and the headers of dbus and fontconfig:

```sh
git clone https://github.com/LinCastr/lincast-mods lin-mods
cd lin-mods
cargo build --release
./target/release/lin-mods
```

New to modding? The [guide](docs/guide.md) goes from the first mod to profiles and lists, with pictures.

The first run adds lin-mods to your applications menu. To use the Nexus button, open
**Settings**, paste your API key (nexusmods.com → Settings → API Keys) and turn on
**website links**. The key is stored in the system keyring.

Optional: `7zip` or `libarchive` for `.7z`/`.rar` archives, `wl-copy` (or `xclip`) for
copying launch options.

## Command line

Without a command, `lin-mods` opens the window. The commands go after the name, as in `lin-mods games`:

```
update                          update the app itself (the builds from the releases page)
--version                       show the version

Mods
mods <game>                     list a game's mods
install [--replace] [--clean] [--option <group>=<option>]... <game> <file.zip|.7z|.rar>...
                                --replace: go ahead when it replaces another mod's files
                                (they come back when this mod is removed)
                                --clean: another version of a mod that is installed; the
                                files that only the installed one has go away
                                --option: answer a mod's installer (FOMOD); the options
                                you don't name are the ones it suggests
enable|disable <game> <mod>
remove <game> <mod>             send it to the trash
conflicts <game>                files that more than one mod has, and whose is in use
prefer <game> <mod> <other>     use the first mod's copies instead of the other's
config <game> [<file> [<setting> <value>]]
                                list or change the mods' settings
order <game> [<mod> <place>]    list who wins (the last one), or move a mod
files <game> <mod>              list a mod's files
files <game> <mod> on|off <file>
                                turn a single file on or off
versions <game> <mod> [version] list a mod's versions, or change to one of them
profiles <game>                 list the profiles; * is the one in use
profiles <game> new [--empty] <name>
                                start a profile with the mods that are on (or none)
profiles <game> use|delete <name>
profiles <game> rename <name> <new name>
plugins <game>                  list the plugins (.esp, .esm, .esl) in load order
plugins <game> on|off <plugin>  turn a plugin on or off
plugins <game> sort             put them in the order LOOT suggests
generated <game>                list the files that mods created while you played
restore <game>                  send everything the app installed to the trash
deps <game>                     list missing dependencies (SMAPI)
updates <game>                  check the game's mods for new versions
search <game> <site> [words]    search mods on a site: nexus, ts (Thunderstore) or gb (GameBanana)
gb install <game> <mod> [file]  install a mod from GameBanana (its address or number)
ts install <game> <package>     install a Thunderstore package and its dependencies
                                (Owner-Name[-1.2.3], a thunderstore.io page or ror2mm:// link)
tools <game> [get <name> | add <file> [options] | run <name> | remove <name>]
                                programs that run in the game's Windows (xEdit, DynDOLOD...)
collection <game> <address> [install]
                                list what is missing of a Nexus collection, or install it (Premium)
lists <game> [<name> get]       lists of Wabbajack's gallery for this game, or download one
wabbajack <game> <file.wabbajack> [install]
                                say what a list of Wabbajack has, or install it in a new profile
share <game> <file.r2z>         save the profile in use to a file for somebody else
profile <game> <code> [--new]   install the mods of a profile code or file (.r2z), here or in a
                                new profile
r2modman                        list r2modman profiles of installed games
r2modman import <game> [profile]
                                copy an r2modman profile (with BepInEx) into the game

Games
games                           list games with a mod loader
games update                    download the list of games the app knows
others                          list Heroic, Lutris, Bottles and Faugus games
unity                           list Unity games without a loader
add <game>                      add an Unreal Engine game that the app doesn't know
loader <game> melonloader|bepinex|smapi
                                install a mod loader
problems <game>                 mods that did not load in the last run, and why
hunt <game> [yes|no|stop]       find the mod that breaks the game, half of them at a time
diagnose [game]                 text about the system and a game, for bug reports
fix <game>                      make Proton load the game's mod loader
vcrun <game>                    install the Visual C++ runtime in the game's prefix
```

`<game>` is the number shown in the lists (the Steam AppID) or part of the name.

## Questions

Ask in the [discussions](https://github.com/LinCastr/lincast-mods/discussions). For something that doesn't
work, [open an issue](https://github.com/LinCastr/lincast-mods/issues/new/choose).

## Credits

[Amethyst Mod Manager](https://github.com/ChrisDKN/Amethyst-Mod-Manager) was a great
reference for how the Nexus links and loaders behave on Linux. Plugins are read and sorted by
[libloot](https://github.com/loot/libloot) and libloadorder, with the lists of the
[LOOT](https://loot.github.io) team.

## License

GPL-3.0-or-later.
