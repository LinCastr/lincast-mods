# Changelog

## Unreleased

- **The app is now called linmods** (it was lin-mods). Settings, mods, profiles and downloads move
  over the first time it opens.
- The Witcher 3: the app says when a mod was made for another version of the game, or changes the same script as
  another mod, as soon as it is installed and on the game's page. The game only said so when it opened.
- The Witcher 3: when two mods change different parts of the same script, the app makes one with the changes of both,
  so there is no need for Script Merger. In the same place, the mod higher in the Order tab wins, and the app says so.
  The Order tab shows what was joined and turns it off; `linmods scripts` does the same. A mod that the game itself
  turned off is pointed out, and a new version of it starts turned on.
- "Show adult mods" and "Show deprecated" are two buttons in the Browse tab.
- The button that starts the downloads of the mods you marked is "Download selected" for everyone. It was "Finish"
  without Premium.
- "Manual Download" works in linmods' window for the pages of the Nexus: the file downloads, installs, and the next page
  opens. Nothing happened before, and some files have no other button. Files that don't come from the Nexus are refused.
- In the Order tab, and in `linmods order`, the mod at the top of the list wins. It was the one at the bottom.
  Nothing changes in the game: the lists you already have are shown the other way around.
- The Order tab now also decides in The Witcher 3 and Kingdom Come: Deliverance, whose mods have a folder each: the app
  writes the order to the list that the game reads.
- And in Red Dead Redemption 2, for the mods of Lenny's Mod Loader (`lml/mods.xml`).
- The saves are copied when the mods change, and the last 5 copies are kept: profile menu › "Copies of the saves…" goes
  back to one, or makes one now. `linmods saves <game>` does the same.
- The app knows where almost 10,000 games of Steam keep their saves, from the list of Ludusavi: it copies them, and
  profiles can have their own.
- An update of the game, or "Verify integrity" in Steam, puts the game's files back over the ones of the mods and says
  nothing. The game's page now says which mods lost files, with a link to install them again.
- "Keep this version", in the menu of a mod: no notice of a new one, and "Update all" skips it.
- "What changed…", in the menu of a mod with an update: what its author wrote about the versions that came after yours
  (Nexus and Thunderstore).
- Turning off or removing a mod that others need says which ones stop working, and can turn them off too. Removing one
  also says which mods no other needs any more, and can remove them.
- "In the applications menu", in the profile menu: an entry that opens the game with that profile, going to it first.
  `linmods play <game> [profile]` does the same.
- "Copy the list of mods", in the profile menu: names, versions and pages, to paste somewhere.
- Mods that their authors marked as deprecated on Thunderstore show it in the list.
- Clicking the name of a mod in the list opens its page in linmods' window, also for Thunderstore and GameBanana.
- "Hide", in the results of Browse, for mods you don't want to see again; "Show hidden" brings them back.
- "Undo the sorting", in the Plugins tab: the order from before LOOT.
- A download whose connection drops, or whose server is busy, tries again by itself, from where it was.
- Unreal games: mods that are an `Engine.ini`, or another file of settings, go to the game's folder in the prefix. Yours
  comes back when the mod is removed.
- Big mods are extracted on a disk with room for them, not in `/tmp`, which is in memory. An archive that can't be
  extracted says why.
- Mods for Reloaded-II (Persona 3 Reload and others): linmods installs them, and offers to download the loader, .NET for
  the game's prefix, the mods that they need, and the last version of the mod itself when your file is an older one.
  `linmods install --get` does the same. Only 64-bit games. A problem of Reloaded-II that made the games crash in
  Proton is fixed as it is installed.
- More games: Balatro, Project Zomboid, Slay the Spire 2, Pathfinder: Kingmaker and Wrath of the Righteous, Warhammer
  40,000: Rogue Trader and Darktide, Jagged Alliance 3, Daggerfall Unity, Skyrim VR, Fallout 4 VR and Enderal (both
  editions). In Darktide the app writes the list of mods that the loader reads, and makes the game load them again after
  its updates.
- Hades and Hades II: the app installs the mods and makes the changes that they ask for in the game's files, without Mod
  Importer. Every change is undone when no mod needs it.
- ELDEN RING, experimental: "Play" starts the game with me3, which the app downloads when you ask, instead of ModEngine 2 and
  Elden Mod Loader. When several mods change the tables (`regulation.bin`), the texts or the events, the app makes files
  with the changes of all of them, and says which values two mods change. Tables made for an older version of the game are
  brought to yours with only what the mod changed. The game with mods has a save of its own. Nobody has tried it in the game
  yet: tell us if something is wrong.
- ELDEN RING NIGHTREIGN, in the same way, without joining the files.
- "Include dependencies", next to the button of each mod of the Nexus in Browse: downloads what its page says that it
  needs too, and what those need. It is off, and can't be marked when the page lists nothing that you don't have. The
  Nexus doesn't say which ones are optional: the app goes by the notes of the author, also when it asks after an install.
- Fixed: games whose program isn't in the first folder of the game, like Persona 3 Reload, weren't seen as Proton games.
- Fixed: long notices were cut, and went under the scrollbar.
- Fixed: SMAPI downloaded from the Nexus said that it had no manifest.json. Now it installs SMAPI.
- Fixed: removing a mod after an update of the game brought back the old version of the game's files.

## 0.2.4

- The download pages of the Nexus open in a window of linmods. You click the site's button; the window goes on
  to the next mod and closes after the last one. It needs WebKitGTK (`webkit2gtk-4.1`). Without it, or if you
  choose so in Settings ("Website links"), they open in the browser as before.
- Without Premium, "Download" and "Update" on mods of the Nexus gather them instead of opening each page at once.
  "Finish", at the bottom of the Mods and Browse tabs, opens the pages one after the other.
- The first time it opens, the app helps to get the API key of the Nexus and to save it, in three steps. A download
  without the key opens the same help.
- Mods whose page wasn't clicked yet stay in a list, also after closing the window or the app: "Continue", at the
  bottom of the Mods and Browse tabs, goes on with them. In linmods' window, the next two pages load ahead.
- Updates of the Nexus go by the file you have, not by the number on the page: no more notices when only the page
  changed, and each file of a page with several is looked at by itself.
- The Browse tab filters the Nexus as the site does: when a mod was added, category, language and tags, and nine ways
  to sort.
- Updates of mods from the Nexus are found without an API key, and "Update all" is in the Browse tab too.
- The page where the key is made opens in linmods' window too.
- Fixed: in Hyprland and other tiling window managers the window opened floating, in a corner of the screen,
  instead of taking its place.
- Fixed: pages of the Nexus didn't open when the browser is a Flatpak and Flatpak's documents folder had
  stopped working. When no browser opens, the app now says so.

## 0.2.3

- **The app is now called linmods** (it was lincast-mods). Settings, mods, profiles, downloads, the
  Nexus key and the menu entry move over by themselves the first time it opens. The command is
  `linmods`.
- Fixed: the app closed when a mod came back from the site while the Browse tab was open.
- Red Dead Redemption 2. Each part of an archive goes to its place: scripts (.asi) beside the game,
  Lenny's Mod Loader folders in `lml`, loose textures in `lml/stream`. When the same file comes in several
  versions the app asks which, and it says when ScriptHookRDR2 or Lenny's Mod Loader is missing.
- The app reads what SMAPI, BepInEx and MelonLoader wrote about the last run, and says on the game's page
  which mods didn't load and why.
- "Find a broken mod" turns half of the mods off at a time until the one behind a problem is left, and then
  puts everything back.
- With a Premium account, mods of the Nexus download and update without opening the site: in the search, in
  "Update all" and when a mod needs another. With a free account the page opens on the right file, and
  "Update all" opens the next page when a mod arrives.
- Select several mods in the Browse tab, across searches and sites, and download them together. With a free
  Nexus account their pages open one after another.
- GameBanana, in the Browse tab of the games that have mods there: search, install, updates and versions,
  without an account.
- Wabbajack's gallery: "Import a list" shows the lists that exist for the game, with their size, and
  downloads the one you choose.
- The Tools tab downloads xEdit and Pandora.
- Games from Faugus Launcher show up too, next to the ones from Heroic, Lutris and Bottles.
- SMAPI installs with one click, like the other loaders, and "Restore to vanilla" takes it out.
- More games: Morrowind (with its plugins), Mount & Blade II: Bannerlord, Blade and Sorcery, 7 Days to Die,
  No Man's Sky, Dragon Age: Origins (.dazip add-ins too), Sekiro, Dark Souls III, Stellar Blade, and Final
  Fantasy VII Remake and Rebirth.
- Resident Evil, Monster Hunter and the other RE Engine games take mods that are a .pak file. The app
  gives them the right numbers, and again when the game updates.
- Games now say which loader their mods still need (REFramework, UE4SS, SKSE, Elden Mod Loader, Cyber
  Engine Tweaks…), with a link to its page.
- Mods packed in unusual ways go to the right place: Witcher 3 mods that also change the game's settings,
  Elden Ring's Seamless Co-op (with its own way to start the game), ENB and ReShade, old .pak mods of
  Kingdom Come, an archive inside another, and archives with one folder per version. Saved games and
  .omod files are refused with the reason.
- A [guide](docs/guide.md) with pictures, from the first mod to profiles, lists and the Steam Deck.
- Spanish. Adding a language is now a matter of two files: see `docs/translating.md`.
- On a Steam Deck: full screen in the game mode, bigger text, and holding a finger on a mod opens its
  menu. "Size" in Settings makes everything bigger on any screen.
- Everything works without a mouse: Tab and the arrows walk, Enter or Space presses, Shift+F10 opens a
  mod's menu, Ctrl+F searches, Ctrl+Page Up and Down change the tab, Escape goes back. In Order and
  Plugins, Enter takes a row and the arrows move it. A controller does the same, and screen readers say
  what everything is.
- Lists of Wabbajack for Skyrim and Fallout: drop the `.wabbajack` file on the window. It becomes a new
  profile with the list's mods, order, plugins and settings, without Mod Organizer. What the app can't
  make (merged patches) is said before anything is downloaded.
- A "Tools" tab: run xEdit, DynDOLOD, Pandora, BodySlide and others in the game's own prefix, with its
  Proton. What they create becomes a mod you can turn off.
- Collections of the Nexus come whole: the author's options in the installers, which mod wins, patches,
  their own files and the plugin order. "Collections…" in the profile menu updates or finishes one.
- The game page fits in a narrow window: "Play" and the profile menu no longer leave the screen.
- Downloads are checked before they are used (size, SHA-256 when the site gives it, and the zip itself),
  and one that stops halfway continues from where it was.
- "Copy report" in Settings, and `diagnose`: a text about the system, the game and its mods for bug reports.
- Signing in to the Nexus through the browser is ready, and shows up once the Nexus registers the app.
- Downloads page: a queue you can pause, resume and cancel. The files are kept (you choose where, or
  turn it off), so a mod can be installed again without downloading it.
- "Versions…" in a mod's menu: go to another version from its page or from the files kept. `versions` on
  the command line; `install --clean` does it with a file of yours.
- Select several mods (Ctrl or Shift + click, or "Select" in the menu) and enable, disable or remove them
  together.
- The list of games the app knows updates by itself, once a day.
- BepInEx in Unity games made for Linux.
- Oblivion Remastered, with its plugins, .pak mods, UE4SS and OBSE64.
- Unreal Engine games: Hogwarts Legacy, Palworld, S.T.A.L.K.E.R. 2, Clair Obscur: Expedition 33,
  Black Myth: Wukong, TEKKEN 8 and Ready or Not; any other can be added in "Add game".
- The Sims 4: mods go to its folder in Documents.
- RimWorld (the game's own Mods menu turns them on).
- Resident Evil 2, 3, 4, 7, Village and Requiem, Monster Hunter Rise, Wilds and World, Devil May
  Cry 5, Dragon's Dogma 2 and Street Fighter 6. An archive with several versions of a mod asks which.
- Elden Ring, with Elden Mod Loader or ModEngine 2.
- Baldur's Gate 3: mods go to its folder and to its list, in the order you choose.
- The mods of a profile can be added to another.
- "Share…" in the profile menu: a code that also works in r2modman, or a file.
- Lists and collections can go straight into a new profile. Profile files (.r2z) are read too.
- A profile can have settings and saves of its own.
- A "Mod settings" tab: change the settings of BepInEx, MelonLoader and SMAPI mods, and the .ini
  files of others, without opening the files.
- An "Order" tab for games whose mods share a folder: drag to say which mod wins. Plugins can be
  dragged too.
- "Files…" in a mod's menu shows its files, whose copy is in use, and turns single files off.
- Groups that fold, and notes, in the list of mods (right click).

## 0.2.2

- Profiles: several lists of mods for one game, changed in the menu above "Play" or with `profiles`.
  Each keeps which mods are on, whose copy of a shared file is used, and the plugin order.

## 0.2.1

The AppImage and the binary of 0.2.0 update to this version by themselves.

- SKSE, SKSE64, F4SE, NVSE, FOSE and OBSE start with the game, from Steam too: the extender's loader
  takes the place of the game's launcher, which comes back when the extender is turned off or removed.
  Starfield has no launcher, so the app shows the launch option SFSE needs.
- Fallout 3, New Vegas and 4, Oblivion and Starfield now use the loose files of mods (textures, meshes).
  The app sets it in the game's .ini and puts back what was there when no mod needs it.
- Script extenders without a Data folder, like SFSE, install in the right place.

Tested with made-up copies of these games, not yet with the real ones.

## 0.2.0

The first release. It runs on x86_64 systems with glibc 2.35 or newer (Ubuntu 22.04, Debian 12,
Fedora 36, Arch and so on).

- `lincast-mods-x86_64.AppImage`: allow it to run and open it.
- `lincast-mods-x86_64`: the program alone.

Both update themselves; there is a switch in Settings.

**Games**
- Steam, Heroic, Lutris and Bottles games, with SMAPI, MelonLoader or BepInEx.
- Games without a loader: The Witcher 3, Kingdom Come: Deliverance I and II, Cyberpunk 2077, Skyrim,
  Fallout 3, New Vegas and 4, Oblivion and Starfield. Others can be added with a few lines of TOML.
- Proton: the loader's DLL override is set in one click, and Visual C++ installed through protontricks.

**Mods**
- Installs from the Nexus and Thunderstore buttons, from the Browse tab and from files.
- FOMOD installers, Nexus collections, Thunderstore profile codes and r2modman profiles.
- Conflicts tab: which mod wins when two have the same files.
- Plugins tab: load order, missing masters and sorting with LOOT's library and lists.

**Safety**
- Failed installs are undone, replaced files are kept and come back, and "Restore to vanilla" also
  takes the files that mods created while you played.

Known limits: the Bethesda games, FOMOD, collections with a Premium account and profile codes were
tested with made-up files, not yet with the real thing. If something goes wrong,
[open an issue](https://github.com/LinCastr/linmods/issues).
