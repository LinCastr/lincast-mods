<div align="center">

<img src="assets/linmods.svg" width="104" alt="linmods logo">

# linmods

**A native Linux mod manager for Steam, Heroic, Lutris, Bottles and Faugus games.**<br>
Installs mods in the right place, keeps a record of every file, and can undo all of it.

[![Release](https://img.shields.io/github/v/release/LinCastr/linmods?style=flat-square&color=4d8eff&label=release)](https://github.com/LinCastr/linmods/releases/latest)
[![Tests](https://img.shields.io/github/actions/workflow/status/LinCastr/linmods/ci.yml?branch=main&style=flat-square&label=tests)](https://github.com/LinCastr/linmods/actions/workflows/ci.yml)
![License](https://img.shields.io/badge/license-GPL--3.0-1d2026?style=flat-square)
![Rust and Slint](https://img.shields.io/badge/Rust%20%2B%20Slint-1d2026?style=flat-square&logo=rust&logoColor=white)

[**Download**](https://github.com/LinCastr/linmods/releases/latest) ·
[Guide](docs/guide.md) ·
[Supported games](#supported-games) ·
[Command line](docs/cli.md) ·
[Discussions](https://github.com/LinCastr/linmods/discussions)

<img src="docs/screenshots/main.png" alt="linmods with a list of Stardew Valley mods" width="860">

</div>

## Why

Modding a Windows game on Linux means unzipping archives, guessing which folder each file goes to, and then
finding out that Proton silently ignored the mod loader. linmods finds your games, puts each mod where it
belongs, remembers what came from where, and tells you when something won't load.

## Get started

1. Download the AppImage from the [releases page](https://github.com/LinCastr/linmods/releases/latest), allow
   it to run and open it:

   ```sh
   chmod +x linmods-x86_64.AppImage
   ./linmods-x86_64.AppImage
   ```

2. The first time, the app helps you get your **Nexus key**. It is free, and you do it once. Thunderstore and
   GameBanana need none.
3. Pick a game on the left, open **Browse**, choose mods, and press **Play**.

The [guide](docs/guide.md) goes on from there, with pictures: conflicts, profiles, collections, tools.

## What it does

<img src="docs/screenshots/browse.png" alt="The Browse tab, with mods of the Nexus filtered by category" width="860">

- **Find mods inside the app.** The Nexus, Thunderstore and GameBanana, with the filters of the Nexus (date,
  category, language, tags). Results show what you already have and what has a new version.
- **Undo anything.** Every file is recorded. Removing a mod brings back what it had replaced, and **Restore to
  vanilla** takes out everything the app installed.
- **Keep several lists.** Profiles for the same game, with their own order, settings and saves.
- **Install other people's lists.** Nexus collections, Wabbajack lists, r2modman profiles and codes.
- **Find out what is wrong.** Which mods didn't load and why, which one breaks the game, which files clash, what is
  missing.
- **Make Proton cooperate.** Mod loaders installed and fixed in one click, script extenders that start from
  Steam, tools like xEdit in the game's own prefix.

### Everything, by subject

<details>
<summary><b>Finding and updating mods</b></summary>

- **Browse** tab in every game: search the **Nexus**, **Thunderstore** or **GameBanana** without
  leaving the app. Results show what you already have, what has a newer version, and the same mod installed
  from another site. The Nexus can be filtered by date, category, language and tags.
- The website buttons, Nexus **"Mod Manager Download"** and Thunderstore **"Install with Mod
  Manager"**, open straight in linmods.
- **Updates** one by one or all at once. Mods of the Nexus come without opening the site for Premium
  accounts; with a free one, each page opens on the right file and one click brings the mod back.
- **Several at once**: mark mods and press **Download selected**, or press **Update all**. With a free account their pages follow
  one another in a window of the app, and what you don't click today waits in the list.
- **What changed** in the new version, in the author's words, before you update. **Keep this version** leaves a mod
  as it is, without notices.
- **Downloads** in a queue you can pause, resume and cancel, checked before they are used. The files
  are kept, to install again or go back to an older version.

</details>

<details>
<summary><b>Installing and organizing</b></summary>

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
- **The Witcher 3**: the scripts that several mods change are joined, without Script Merger. Mods made for another version
  of the game are pointed out as soon as they are installed.
- **ELDEN RING** (experimental): the game starts with me3, and the tables, texts and events that several mods change are
  joined. Tables made for an older version of the game are brought up to date.
- **Find a broken mod**: half of the mods go off at a time, you say whether the problem is still there,
  and the app narrows it down to one. Then everything goes back as it was.
- **Restore to vanilla** sends every mod the app installed, and the loader if the app installed it, to
  the trash, with the files that the mods created while you played. Mods you installed by hand stay.

</details>

<details>
<summary><b>Profiles, collections and other lists</b></summary>

- **Profiles**: several lists of mods for one game, each with its order and, if you want, its own
  settings and saves. The mods are on disk once.
- **A profile in the applications menu**: an entry that opens the game with it. `linmods play <game> [profile]`
  does the same.
- **Copies of the saves** every time the mods change, to go back to when a mod breaks one. Almost 10,000 games of
  Steam, with the places from [Ludusavi](https://github.com/mtkennerly/ludusavi-manifest) and PCGamingWiki.
- **Share** a profile as a code or a file. Codes from r2modman and the Thunderstore app work here, and
  the ones made here work there.
- **Nexus collections** the way their author made them: options, order, patches and plugins. Premium
  accounts install everything at once; free ones get the pages one at a time, because the Nexus asks
  for a click.
- **Wabbajack** lists for Skyrim and Fallout, chosen from its gallery, without Mod Organizer. Merged patches are the exception,
  and the app says so before downloading.
- **Import an r2modman profile** into the game folder, so the game runs modded straight from Steam.

</details>

<details>
<summary><b>Skyrim, Fallout, Oblivion and Starfield</b></summary>

- **Plugins** turned on with their mod, in load order, with the ones that need a missing file marked,
  and sorted by LOOT's own library and lists.
- **Script extenders** (SKSE, F4SE, NVSE and the others) start with the game, from Steam too, and loose
  textures work with no .ini to edit.
- **Tools** tab: xEdit, DynDOLOD, BodySlide and others run in the game's prefix. The app downloads xEdit
  and Pandora for you. What they create
  becomes a mod.

</details>

<details>
<summary><b>Problems, loaders and dependencies</b></summary>

- Icons, names, versions and authors, and a mark for where each mod came from.
- **Update check** for the mods of the Nexus, Thunderstore and GameBanana. On the Nexus it goes by the file you have, so a
  change of number on the page alone is not an update.
- **Missing dependencies**, with the pages to get them, or downloaded with the mod. Thunderstore's install by themselves.
- **Turning off or removing** a mod that others need says which ones stop working, and which mods nobody needs any more.
- Warns when a mod is installed twice, or was made for a different loader.
- Warns when Proton will ignore the mod loader and **fixes it in one click**, in the game's own prefix.
  Installs the Visual C++ runtime through protontricks when it is missing (Steam games).
- Installs **MelonLoader** or **BepInEx** in Unity games.

</details>

<details>
<summary><b>Looks, controller and languages</b></summary>

- Dark and minimal, with the game art from your Steam library.
- Optional colors from your wallpaper (wallust or pywal palette), updated live.
- Works with a **controller**, a finger or the keyboard alone, and with screen readers. Full screen in
  the Steam Deck's game mode.
- English, Brazilian Portuguese and Spanish, following the system language
  ([add yours](docs/translating.md)).

<img src="docs/screenshots/wallust.png" alt="linmods with the colors of the wallpaper" width="720">

</details>

<details>
<summary><b>Updates of the app</b></summary>

- The AppImage and the binary from the releases page update themselves: once a day the app looks for a
  new version, checks its checksum and that it starts, and uses it from the next time you open it.
  There is a switch in Settings.

</details>

### With a free Nexus account

The Nexus lets an app download by itself only for Premium accounts. With a free one, each file needs a click
on the site, and linmods doesn't go around that. It keeps it short: choose everything first, press **Download selected**, and
the pages come one after the other, already on the right file.

| | Free | Premium |
| --- | --- | --- |
| Search, filters, update check | yes | yes |
| Download and update mods | one click on each page | in one go |
| Nexus collections | one click on each page | in one go |
| Thunderstore and GameBanana | in one go | in one go |

## Supported games

Any game from Steam (native or Flatpak, every library folder), Heroic (Epic, GOG, Amazon,
sideloaded), Lutris, Bottles or Faugus Launcher that has, or can get, one of:

| Loader | Games | Install from the app |
| --- | --- | --- |
| SMAPI | Stardew Valley | yes |
| MelonLoader | Unity games (Mono and IL2CPP) | yes |
| BepInEx | Unity games (Mono and IL2CPP) | yes |

Games without a loader work too when the app knows where their mods go:

- **Skyrim** (and VR), **Enderal**, **Fallout** 3, New Vegas and 4 (and VR), **Morrowind**, **Oblivion** (and
  Remastered), **Starfield**
- **Mount & Blade II: Bannerlord**, **Blade and Sorcery**, **7 Days to Die**, **No Man's Sky**, **Dragon
  Age: Origins**, **Sekiro**, **Dark Souls III**
- **Baldur's Gate 3**, **Elden Ring** and **Nightreign** (through [me3](https://github.com/garyttierney/me3),
  experimental), **Cyberpunk 2077**, **The Witcher 3**, **Kingdom Come:
  Deliverance** I and II
- **Resident Evil** 2, 3, 4, 7, Village and Requiem, **Monster Hunter** Rise, Wilds and World, **Devil
  May Cry 5**, **Dragon's Dogma 2**, **Street Fighter 6**
- **Hogwarts Legacy**, **Palworld**, **S.T.A.L.K.E.R. 2**, **Clair Obscur: Expedition 33**, **Black Myth:
  Wukong**, **TEKKEN 8**, **Persona 3 Reload** (with Reloaded-II), **Ready or Not**, **Stellar Blade**, **Final Fantasy VII** Remake and Rebirth, and other Unreal Engine games through **Add game**
- **Red Dead Redemption 2** (script mods, Lenny's Mod Loader, and loose textures)
- **Pathfinder: Kingmaker** and **Wrath of the Righteous**, **Warhammer 40,000: Rogue Trader** and **Darktide**,
  **Jagged Alliance 3**, **Daggerfall Unity**
- **Hades** and **Hades II** (mods with a `modfile.txt`, without Mod Importer; not the ones for Hell2Modding)
- **Balatro**, **Project Zomboid**, **Slay the Spire 2**, **RimWorld**, **The Sims 4**

Mods of Bannerlord also have to be ticked in the game's own launcher, and the ones of Project Zomboid, Jagged Alliance 3
and Daggerfall Unity in the game's menu of mods. Mods for Red Dead Redemption 2 are for the
story: take them out before going into Red Dead Online, where they can get you banned.

Most of these were tested with made-up games and mods, not with every real one: if something goes to the
wrong place, [say so](https://github.com/LinCastr/linmods/issues). You can
[add a game with a few lines of TOML](docs/games.md).

<details>
<summary><b>What happens with Proton</b></summary>

Games that run through Proton need the loader DLL to be loaded from the game folder
(`WINEDLLOVERRIDES="winhttp=n,b"` for BepInEx, `version=n,b` for MelonLoader). linmods
checks for it and sets it in the prefix (`user.reg`, backed up first) when you press **Fix**.

</details>

What the app writes, keeps and undoes is in [docs/how-it-works.md](docs/how-it-works.md).

## Other ways to install

The releases page also has the program alone (`linmods-x86_64`). Both need glibc 2.35 or newer (Ubuntu 22.04, Debian 12,
Fedora 36, Arch) and update themselves.

On Arch, [packaging/aur/PKGBUILD](packaging/aur/PKGBUILD) builds a package with `makepkg -si`. To build
it yourself anywhere, with Rust and the headers of dbus and fontconfig:

```sh
git clone https://github.com/LinCastr/linmods
cd linmods
cargo build --release
./target/release/linmods
```

Optional: `7zip` or `libarchive` for `.7z` and `.rar` archives; `webkit2gtk-4.1` to open the pages of the Nexus in a
window of the app instead of your browser; `wl-copy` or `xclip` for copying launch options.

The first run adds linmods to your applications menu. The key of the Nexus is kept in the system keyring.

## Command line

Most of it works without the window too:

```sh
linmods games
linmods install skyrim SomeMod.7z
linmods updates witcher
```

The other commands are in [docs/cli.md](docs/cli.md).

## Help out

The app is young. Most games were tested with made-up mods, so a report from a real one is worth a lot:

- Something doesn't work: [open an issue](https://github.com/LinCastr/linmods/issues/new/choose). **Copy
  report**, in Settings, writes the technical part, without personal data.
- A question or an idea: [discussions](https://github.com/LinCastr/linmods/discussions).
- A game that is missing: [a few lines of TOML](docs/games.md).
- A language: [how to translate](docs/translating.md).

## Credits

[Amethyst Mod Manager](https://github.com/ChrisDKN/Amethyst-Mod-Manager) was a great
reference for how the Nexus links and loaders behave on Linux. Plugins are read and sorted by
[libloot](https://github.com/loot/libloot) and libloadorder, with the lists of the
[LOOT](https://loot.github.io) team. The tables of ELDEN RING are joined after the way of
[Smithbox](https://github.com/vawser/Smithbox), with its definitions, its list of what changed in each version of the
game and its keys of the archives (GPL-3.0). The formats of the game's files were learned from
[SoulsFormats](https://github.com/JKAnderson/SoulsFormats) and [fstools-rs](https://github.com/soulsmods/fstools-rs),
and [oozextract](https://crates.io/crates/oozextract) opens the ones in Kraken.

## License

GPL-3.0-or-later.
