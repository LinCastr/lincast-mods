<div align="center">

<img src="assets/lin-mods.svg" width="104" alt="lin-mods logo">

# lin-mods

**A native Linux mod manager for Steam, Heroic, Lutris and Bottles games.**<br>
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
- **Browse** tab in every game: search the **Nexus** or **Thunderstore** without leaving the
  app, sorted by popular, recently updated or name. Results show what you already have,
  what has a newer version, and the same mod installed from the other site.
- Thunderstore installs in one click, with its dependencies listed first. Free Nexus
  accounts download through the site's button, which sends the file back to the app.
- The website buttons, Nexus **"Mod Manager Download"** and Thunderstore **"Install with Mod
  Manager"**, open straight in lin-mods.

**Mods**
- Install from `.zip`, `.7z` or `.rar` with the **Add mod** button or by **dragging files**
  onto the window.
- **Files the mods create** while you play (settings, caches, logs), when the game is started from the
  app: `Restore to vanilla` takes them too. Saves are never touched.
- **Plugins** (Skyrim, Fallout, Oblivion, Starfield): turned on with their mod, listed in load order, with
  the ones that need a missing file marked, and sorted by LOOT's own library and lists.
- **Script extenders** (SKSE, F4SE, NVSE and the others) start with the game, from Steam too, and
  Fallout, Oblivion and Starfield use the mods' loose textures with no .ini to edit.
- **Profile codes** from r2modman and the Thunderstore app: installs the same mods in the same versions,
  with their settings.
- **Nexus collections**, from the site's button or by address: skips what you already have. Premium accounts
  install everything at once; free ones get the pages one at a time, because the Nexus asks for a click.
- **FOMOD installers**: mods that ask what to install open their own steps, with pictures.
- Turn mods on and off without deleting them; remove sends everything the mod installed to
  the trash, keeping shared libraries other mods still use.
- Thunderstore packages go in r2modman's folder layout; a package zip downloaded by hand
  can be dropped on the window too.
- **Import an r2modman profile** into the game folder (BepInEx included), so the game runs
  modded straight from Steam.
- Reinstalling or updating a mod keeps the settings you edited.
- When a mod would replace another mod's file, the app says whose it is and asks. The replaced
  copy is kept and comes back when you remove the newer mod.
- **Profiles**: several lists of mods for one game, changed in the menu above "Play". Each keeps which
  mods are on, whose copy of a shared file is used, and the plugin order. The mods are on disk once.
- The **Conflicts** tab shows mods with the same files and switches which one's copies the game
  uses, without reinstalling.
- An install that fails partway is undone.
- **Restore to vanilla** sends every mod the app installed, and the loader if the app installed
  it, to the trash. Mods you installed by hand stay.
- Right-click a mod: enable/disable, show in folder, open its page, properties, remove.

**Knowing what you have**
- Icons, names, versions and authors from SMAPI and Thunderstore manifests and from the Nexus,
  and a mark for where each mod came from (Nexus, Thunderstore or unknown).
- **Update check** for Nexus and Thunderstore mods, including SMAPI mods matched through
  their `UpdateKeys`. Thunderstore mods update in one click, or all at once.
- **Missing dependencies**: SMAPI mods are checked against their manifests (smapi.io says
  where to get each one) and Nexus mods against their requirements; the app offers the
  download pages. Thunderstore dependencies install by themselves.
- Warns when the same mod is installed twice from different sites.
- Warns when a mod was built for a different loader (a MelonLoader mod in a BepInEx game).
- Warns when Proton will ignore the loader DLL and **fixes it in one click**, in the game's own
  prefix. If you prefer the launch option, it copies that instead.
- Installs the Visual C++ runtime through protontricks when the prefix doesn't have it (Steam games).

**Loaders**
- Detects **SMAPI**, **MelonLoader** and **BepInEx**.
- Installs MelonLoader or BepInEx in Unity games with one click (BepInEx 5 for Mono games,
  BepInEx 6 bleeding edge for IL2CPP games).

**Updates**
- The AppImage and the binary from the releases page update themselves: once a day the app looks for a
  new version, checks its checksum and that it starts, and uses it from the next time you open it.
  There is a switch in Settings.

**Looks**
- Dark and minimal, with the game art from your Steam library.
- Optional colors from your wallpaper (wallust or pywal palette), updated live.
- English, Brazilian Portuguese and Spanish, following the system language
  ([add yours](docs/translating.md)).

<div align="center">
<img src="docs/screenshots/wallust.png" alt="lin-mods with wallpaper colors" width="720">
<br><sub>Wallpaper colors (wallust).</sub>
</div>

## Supported games

Any game from Steam (native or Flatpak, every library folder), Heroic (Epic, GOG, Amazon,
sideloaded), Lutris or Bottles that has, or can get, one of:

| Loader | Games | Install from the app |
| --- | --- | --- |
| SMAPI | Stardew Valley | links to smapi.io |
| MelonLoader | Unity games (Mono and IL2CPP) | yes |
| BepInEx | Unity games (Mono and IL2CPP) | yes |

Games without a loader work too when the app knows where their mods go: **The Witcher 3**,
**Kingdom Come: Deliverance** (I and II), **Cyberpunk 2077**, **Skyrim**, **Fallout**, **Oblivion**
and **Starfield**. You can [add a game with a few lines of TOML](docs/games.md).

Games that run through Proton need the loader DLL to be loaded from the game folder
(`WINEDLLOVERRIDES="winhttp=n,b"` for BepInEx, `version=n,b` for MelonLoader). lin-mods
checks for it and sets it in the prefix (`user.reg`, backed up first) when you press **Fix**.

What the app writes, keeps and undoes is in [docs/how-it-works.md](docs/how-it-works.md).

## Install

Download the AppImage from the [releases page](https://github.com/LinCastr/lin-mods/releases/latest),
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
git clone https://github.com/LinCastr/lin-mods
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

```
lin-mods                          open the window
lin-mods games                list games with a mod loader
lin-mods mods <game>          list a game's mods
lin-mods install [--replace] [--option <group>=<option>]... <game> <file>...
lin-mods enable|disable|remove <game> <mod>
lin-mods restore <game>       send everything the app installed to the trash
lin-mods conflicts <game>     files that more than one mod has, and whose is in use
lin-mods plugins <game> [sort | on <plugin> | off <plugin>]
lin-mods profile <game> <code>
lin-mods collection <game> <address>
lin-mods prefer <game> <mod> <other>
lin-mods profiles <game>      list the profiles
lin-mods profiles <game> new [--empty] <name>
lin-mods profiles <game> use|delete <name>
lin-mods profiles <game> rename <name> <new name>
lin-mods unity                list Unity games without a loader
lin-mods loader <game> melonloader|bepinex
lin-mods updates <game>       check Nexus mods for new versions
lin-mods search <game> nexus|ts [words]
lin-mods deps <game>          missing dependencies (SMAPI)
lin-mods r2modman [import <game> [profile]]
lin-mods fix <game>           make Proton load the game's mod loader
lin-mods vcrun <game>         install the Visual C++ runtime in the game's prefix
lin-mods others               list Heroic, Lutris and Bottles games
lin-mods ts install <game> <package>
                                Thunderstore package + dependencies
                                (Owner-Name[-1.2.3], a thunderstore.io page or ror2mm:// link)
```

`<game>` is the number shown in the lists (the Steam AppID) or part of the name.

## Questions

Ask in the [discussions](https://github.com/LinCastr/lin-mods/discussions). For something that doesn't
work, [open an issue](https://github.com/LinCastr/lin-mods/issues/new/choose).

## Credits

[Amethyst Mod Manager](https://github.com/ChrisDKN/Amethyst-Mod-Manager) was a great
reference for how the Nexus links and loaders behave on Linux. Plugins are read and sorted by
[libloot](https://github.com/loot/libloot) and libloadorder, with the lists of the
[LOOT](https://loot.github.io) team.

## License

GPL-3.0-or-later.
