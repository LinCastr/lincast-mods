# Guide

From an unmodded game to a list of mods you can change your mind about.

1. [Install the app](#install-the-app)
2. [Connect the Nexus](#connect-the-nexus)
3. [Install a mod](#install-a-mod)
4. [Turn off, update, remove](#turn-off-update-remove)
5. [When two mods want the same file](#when-two-mods-want-the-same-file)
6. [Profiles](#profiles)
7. [Install somebody else's list](#install-somebody-elses-list)
8. [Tools like xEdit and BodySlide](#tools-like-xedit-and-bodyslide)
9. [Steam Deck, controller and keyboard](#steam-deck-controller-and-keyboard)
10. [The game opens without mods](#the-game-opens-without-mods)
11. [Games with something of their own](#games-with-something-of-their-own)

## Install the app

Download `lin-mods-x86_64.AppImage` from the
[releases page](https://github.com/LinCastr/lin-mods/releases/latest), allow it to run and open it:

```sh
chmod +x lin-mods-x86_64.AppImage
./lin-mods-x86_64.AppImage
```

It adds itself to the applications menu. Keep the file somewhere it can stay: it updates itself there.

The games it can mod are on the left. A Unity or Unreal Engine game that isn't there may be under
**Add game**: Unity games need a mod loader, and the app installs it. Open the game once before
modding it, so it creates its folders.

## Connect the Nexus

![The help with the key, the first time the app opens](screenshots/setup.png)

The first time it opens, the app takes you through it:

1. **Open the page of the key** shows it on nexusmods.com. Sign in, or create an account; a free one will do.
2. At the bottom of the page, ask for a **Personal API Key** and copy it.
3. Paste it in lin-mods and press **Save**.

The last step turns on the website links: the site's **Mod Manager Download** button then opens lin-mods in your
browser too. If the browser asks which program to use, pick lin-mods. Both are in **Settings** if you skip them.

Thunderstore and GameBanana need no account.

## Install a mod

Any of these:

- The **Browse** tab: search the Nexus, Thunderstore or GameBanana, and install. With a free Nexus account the
  app opens the page of the file, and you click **Mod Manager Download** there. That is the site's
  rule; Premium accounts download at once, without the site.
  Some files only have **Manual Download**: in lin-mods' own window it works the same way.
  To get several, mark them and use **Download selected**. The marks stay while you search
  for others. The pages come one after the other; if you stop halfway, **Continue** goes on with the rest.
  **Include dependencies**, next to the button, also gets what the mod's page says that it needs.
- The download button on the site.
- A `.zip`, `.7z` or `.rar` you already have: drop it on the window, or use **Add mod**.

Some mods ask what to install, and their steps open in the window. If a mod needs another one, the app
says which.

![A list of mods](screenshots/main.png)

Then press **Play**, or start the game from Steam as always.

## Turn off, update, remove

- The switch turns a mod off and keeps it installed.
- **Check for updates** looks at the Nexus and Thunderstore. The new version shows up in the list.
- Right-click a mod (or hold it, on a touch screen) for the rest: older versions, its files one by
  one, a note, a group, its page. Ctrl and Shift select several.
- **Remove** sends the mod to the trash, and brings back what it had replaced.
- **Restore to vanilla** removes everything the app installed in that game.

What was downloaded stays in **Downloads**, to install again without downloading.

## When two mods want the same file

![The question before replacing files](screenshots/replace.png)

The app asks before a mod replaces another mod's file. Nothing is lost: the other copy is kept.

![The Order tab](screenshots/order.png)

You can change your mind in the **Order** tab (**Conflicts**, in games with a mod loader). The mod
higher in the list wins. Skyrim, Fallout, Oblivion and Starfield also have the **Plugins** tab, with
**Sort with LOOT**.

In The Witcher 3 the app also joins the scripts that several mods change, as Script Merger does. The
**Order** tab lists them.

In Project Zomboid, Jagged Alliance 3 and Daggerfall Unity, installing isn't enough: turn the mods on in the
game's own menu of mods.

## Profiles

![The profile menu](screenshots/profiles.png)

A profile is a list of the mods that are on. Make one in the menu above **Play**, for instance one for
playing with friends and one for playing alone. The mods are installed only once. A profile can also
have settings and saves of its own.

## Install somebody else's list

**Import a list** takes:

- a profile code from r2modman or the Thunderstore app;
- the address of a Nexus collection;
- for Skyrim and Fallout, one of Wabbajack's lists: **Browse the lists of Wabbajack** shows them all, or
  drop a `.wabbajack` file on the window. The app says what it can't
  make before it starts.

**Share…**, in the profile menu, makes a code or a file of yours.

## Tools like xEdit and BodySlide

The **Tools** tab runs Windows programs inside the game's prefix, so they find the game. Those that come
with a mod are already there, and xEdit and Pandora have a **Download** button. What they create becomes a mod, which you can turn off.

The "4 GB patch" for Fallout 3, New Vegas and Oblivion isn't needed: Proton already lets every 32-bit game use
that much memory.

## Steam Deck, controller and keyboard

In the game mode, add lin-mods to Steam as a non-Steam game. It opens in full screen.

| | Controller | Keyboard |
| --- | --- | --- |
| Walk | D-pad or left stick | Arrows, Tab |
| Press | A | Enter, Space |
| Back | B | Escape |
| Menu of a mod | X | Shift+F10 |
| Search | Y | Ctrl+F |
| Change tab | LB, RB | Ctrl+Page Up, Ctrl+Page Down |

In **Order** and **Plugins**, press on a row to take it, walk to move it, and press again to drop it.
**Settings › Size** makes everything bigger.

## The game opens without mods

1. If there is a warning at the top of the game's page, press **Fix**. Proton ignores mod loaders
   until it is told not to.
2. Check on the mod's page that it is for your version of the game, and for the loader you have.
3. Mods that need the Visual C++ runtime: the app offers to install it when it is missing.
4. Turn mods off by halves until the game works: the culprit is in the last half you turned off.

Still stuck? **Settings › Copy report** makes a text about your system and the game, without your name
or keys. Post it in the [discussions](https://github.com/LinCastr/lin-mods/discussions), or in an
[issue](https://github.com/LinCastr/lin-mods/issues) if it looks like a bug.

## Games with something of their own

- **RimWorld**: turn the mods on in the game's own menu, too.
- **The Sims 4**: allow script mods in the game's options.
- **Baldur's Gate 3**: open the game once before, so the list of mods exists. Press **Play** in the app
  after installing.
- **Resident Evil, Monster Hunter and other RE Engine games**: mods made of loose files need
  REFramework. Numbered `.pak` patches aren't supported.
- **Unreal Engine games**: mods for UE4SS need UE4SS installed, and an `enabled.txt` in their folder.

What the app writes, keeps and undoes is in [how-it-works.md](how-it-works.md).
