//! End-to-end tests of the command line against a fake Steam library in a temporary
//! HOME: install, list, disable, enable and remove for each loader.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("linmods-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join(".local/share/Steam/steamapps/common")).unwrap();
        Home(p)
    }

    fn steamapps(&self) -> PathBuf {
        self.0.join(".local/share/Steam/steamapps")
    }

    /// Adds a game to the fake library and returns its folder.
    fn game(&self, appid: u32, name: &str, files: &[&str]) -> PathBuf {
        let dir = self.steamapps().join("common").join(name);
        fs::create_dir_all(&dir).unwrap();
        for f in files {
            let p = dir.join(f);
            if f.ends_with('/') {
                fs::create_dir_all(&p).unwrap();
            } else {
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(&p, "").unwrap();
            }
        }
        fs::write(
            self.steamapps().join(format!("appmanifest_{appid}.acf")),
            format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{name}\"\n}}\n"),
        )
        .unwrap();
        dir
    }

    fn zip(&self, name: &str, entries: &[(&str, &str)]) -> PathBuf {
        let p = self.0.join(name);
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        for (path, data) in entries {
            z.start_file(*path, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        p
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_linmods"))
            .args(args)
            .env_clear()
            .env("HOME", &self.0)
            .env("PATH", format!("{}:{}", self.0.join("bin").display(), std::env::var("PATH").unwrap_or_default()))
            .env("LANG", "C")
            // Nothing here talks to the real site.
            .env("LINMODS_THUNDERSTORE", "http://127.0.0.1:9")
            .env("LINMODS_GITHUB", "http://127.0.0.1:9")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (ok, text) = self.run(args);
        assert!(ok, "linmods {args:?} failed:\n{text}");
        text
    }

    fn records(&self, appid: u32) -> serde_json::Value {
        let p = self.0.join(format!(".local/share/linmods/{appid}.json"));
        serde_json::from_str(&fs::read_to_string(p).unwrap_or_else(|_| "{}".into())).unwrap()
    }

    fn trash_has(&self, name: &str) -> bool {
        self.0.join(".local/share/Trash/files").join(name).exists()
    }
}

fn record_names(v: &serde_json::Value) -> Vec<String> {
    v["mods"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(String::from)).collect()
}

#[test]
fn smapi_mod_lifecycle() {
    let h = Home::new("smapi");
    let game = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "Mods/"]);
    let manifest = r#"{ "Name": "Cool Mod", "Author": "Someone", "Version": "1.2.0", "UniqueID": "a.b", }"#;
    let zip = h.zip("Cool Mod-123-1-2-0-1700000000.zip", &[("CoolMod/manifest.json", manifest), ("CoolMod/a.dll", "x")]);

    let out = h.ok(&["games"]);
    assert!(out.contains("413150") && out.contains("SMAPI"), "{out}");

    h.ok(&["install", "413150", zip.to_str().unwrap()]);
    assert!(game.join("Mods/CoolMod/manifest.json").is_file());
    assert_eq!(record_names(&h.records(413150)), ["Cool Mod"]);
    let out = h.ok(&["mods", "stardew"]);
    assert!(out.contains("on   Cool Mod 1.2.0 — Someone"), "{out}");

    // The user's config.json survives a reinstall.
    fs::write(game.join("Mods/CoolMod/config.json"), "{\"mine\":1}").unwrap();
    h.ok(&["install", "413150", zip.to_str().unwrap()]);
    assert_eq!(fs::read_to_string(game.join("Mods/CoolMod/config.json")).unwrap(), "{\"mine\":1}");
    assert_eq!(record_names(&h.records(413150)), ["Cool Mod"]);

    h.ok(&["disable", "413150", "CoolMod"]);
    assert!(!game.join("Mods/CoolMod").exists());
    assert!(game.join(".linmods-disabled/Mods/CoolMod/manifest.json").is_file());
    assert!(h.ok(&["mods", "413150"]).contains("off  Cool Mod"));

    // Reinstalling a disabled mod keeps it disabled.
    h.ok(&["install", "413150", zip.to_str().unwrap()]);
    assert!(!game.join("Mods/CoolMod").exists());

    h.ok(&["enable", "413150", "CoolMod"]);
    assert!(game.join("Mods/CoolMod/manifest.json").is_file());

    h.ok(&["remove", "413150", "CoolMod"]);
    assert!(!game.join("Mods/CoolMod").exists());
    assert!(h.trash_has("CoolMod"));
    assert!(record_names(&h.records(413150)).is_empty());
}

#[test]
fn smapi_package_with_several_mods_installs_the_parent_folder() {
    let h = Home::new("smapi-pack");
    let game = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "Mods/"]);
    let zip = h.zip(
        "Big.zip",
        &[
            ("Big Pack/[CP] Big/manifest.json", r#"{"Name":"Big CP"}"#),
            ("Big Pack/[CC] Big/manifest.json", r#"{"Name":"Big CC"}"#),
        ],
    );
    h.ok(&["install", "413150", zip.to_str().unwrap()]);
    assert!(game.join("Mods/Big Pack/[CP] Big/manifest.json").is_file());
    assert!(game.join("Mods/Big Pack/[CC] Big/manifest.json").is_file());
}

#[test]
fn melonloader_shared_library_outlives_the_first_mod() {
    let h = Home::new("melon");
    let game = h.game(1657630, "Slime Rancher 2", &["MelonLoader/", "Mods/", "SlimeRancher2.exe"]);
    let a = h.zip("ModA.zip", &[("ModA.dll", "MelonLoader"), ("UserLibs/Shared.dll", "x")]);
    let b = h.zip("ModB.zip", &[("ModB.dll", "MelonLoader"), ("UserLibs/Shared.dll", "x")]);
    h.ok(&["install", "1657630", a.to_str().unwrap()]);
    h.ok(&["install", "1657630", b.to_str().unwrap()]);
    assert!(game.join("Mods/ModA.dll").is_file() && game.join("Mods/ModB.dll").is_file());
    assert_eq!(record_names(&h.records(1657630)), ["ModA", "ModB"]);

    h.ok(&["remove", "1657630", "ModA.dll"]);
    assert!(!game.join("Mods/ModA.dll").exists());
    assert!(game.join("UserLibs/Shared.dll").is_file(), "ModB still needs it");

    h.ok(&["remove", "1657630", "ModB.dll"]);
    assert!(!game.join("UserLibs/Shared.dll").exists());
    assert!(game.join("UserLibs").is_dir() || !game.join("UserLibs").exists());
}

#[test]
fn bepinex_loose_dll_gets_its_own_folder_and_a_warning_for_the_wrong_loader() {
    let h = Home::new("bepinex");
    let game = h.game(3405340, "Megabonk", &["BepInEx/core/", "Megabonk.exe", "UnityPlayer.dll"]);
    let zip = h.zip("FastRun-1-0.zip", &[("FastRun.dll", "uses BepInEx"), ("README.md", "docs")]);
    h.ok(&["install", "megabonk", zip.to_str().unwrap()]);
    assert!(game.join("BepInEx/plugins/FastRun/FastRun.dll").is_file());
    assert!(!game.join("BepInEx/plugins/FastRun/README.md").exists());
    assert!(h.ok(&["mods", "megabonk"]).contains("FastRun"));

    let melon = h.zip("Wrong.zip", &[("Wrong.dll", "MelonLoader")]);
    let out = h.ok(&["install", "megabonk", melon.to_str().unwrap()]);
    assert!(out.contains("warning: this mod was made for MelonLoader"), "{out}");

    h.ok(&["remove", "megabonk", "FastRun"]);
    assert!(!game.join("BepInEx/plugins/FastRun").exists());
}

#[test]
fn unity_games_without_a_loader_are_listed() {
    let h = Home::new("unity");
    h.game(100, "Mono Game", &["Game.exe", "UnityPlayer.dll"]);
    h.game(200, "Native Game", &["game.x86_64"]);
    let out = h.ok(&["unity"]);
    assert!(out.contains("Mono Game") && out.contains("[Mono]"), "{out}");
    assert!(!out.contains("Native Game"));
    // Without a loader it is not a "moddable" game yet.
    assert!(!h.ok(&["games"]).contains("Mono Game"));
}

#[test]
fn bad_input_is_rejected() {
    let h = Home::new("bad");
    h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "Mods/"]);
    for args in [
        &["remove", "413150", "../x"][..],
        &["disable", "413150", ".."],
        &["enable", "413150", "missing"],
        &["mods", "no such game"],
        &["frobnicate"],
    ] {
        let (ok, text) = h.run(args);
        assert!(!ok, "{args:?} should fail:\n{text}");
    }
    let not_a_mod = h.zip("Empty.zip", &[("readme.txt", "hi")]);
    let (ok, text) = h.run(&["install", "413150", not_a_mod.to_str().unwrap()]);
    assert!(!ok && text.contains("manifest.json"), "{text}");
}

#[test]
fn archive_named_dots_does_not_replace_the_game_folder() {
    let h = Home::new("dots");
    let game = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "StardewValley.exe", "Mods/OtherMod/manifest.json"]);
    for name in ["..zip", "...zip", ". -123-1-0-1700000000.zip"] {
        let zip = h.zip(name, &[("manifest.json", r#"{"Name":"X"}"#)]);
        let (ok, text) = h.run(&["install", "413150", zip.to_str().unwrap()]);
        assert!(!ok, "{name} should be rejected:\n{text}");
        assert!(game.join("Mods/OtherMod/manifest.json").is_file(), "{name} deleted the other mods");
        assert!(game.join("StardewValley.exe").is_file(), "{name} deleted the game");
    }
}

#[test]
fn remove_ignores_record_paths_outside_the_game() {
    let h = Home::new("record-escape");
    let game = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "StardewValley.exe", "Mods/Bad/manifest.json"]);
    // The absolute path points inside the test's own HOME, never at a real system
    // folder: if the guard ever regresses, this test must not trash anything real.
    let outside = h.0.join("outside");
    fs::write(&outside, "keep").unwrap();
    let files = serde_json::json!(["Mods/Bad", "..", "../Stardew Valley", outside, ""]);
    let rec = serde_json::json!({"mods": [{"name": "Bad", "files": files, "archive": "bad.zip"}]});
    fs::create_dir_all(h.0.join(".local/share/linmods")).unwrap();
    fs::write(h.0.join(".local/share/linmods/413150.json"), rec.to_string()).unwrap();
    h.ok(&["remove", "413150", "Bad"]);
    assert!(!game.join("Mods/Bad").exists());
    assert!(game.join("StardewValley.exe").is_file(), "the game folder went to the trash");
    assert!(outside.is_file(), "a file outside the game went to the trash");
}

#[test]
fn help_and_missing_steam() {
    let h = Home::new("help");
    assert!(h.ok(&["--help"]).contains("usage:"));
    assert!(h.ok(&["games"]).contains("No game with a mod loader"));
    fs::remove_dir_all(h.0.join(".local/share/Steam")).unwrap();
    let (ok, text) = h.run(&["games"]);
    assert!(!ok && text.contains("Steam not found"), "{text}");
    let (ok, text) = h.run(&["frobnicate"]);
    assert!(!ok && text.contains("unknown command"), "{text}");
}

#[test]
fn thunderstore_package_uses_the_r2modman_layout() {
    let h = Home::new("thunderstore");
    let game = h.game(3527290, "PEAK", &["BepInEx/core/", "BepInEx/plugins/", "PEAK.exe", "UnityPlayer.dll"]);
    fs::create_dir_all(game.join("BepInEx/config")).unwrap();
    fs::write(game.join("BepInEx/config/mine.cfg"), "user").unwrap();
    let manifest = r#"{"name":"Cool_Mod","version_number":"1.2.0","dependencies":["BepInEx-BepInExPack-5.4.2100"]}"#;
    let zip = h.zip(
        "Owner-Cool_Mod-1.2.0.zip",
        &[
            ("manifest.json", manifest),
            ("icon.png", ""),
            ("README.md", "docs"),
            ("plugins/Cool.dll", "BepInEx"),
            ("patchers/CoolPatch.dll", "BepInEx"),
            ("core/CoolCore.dll", "BepInEx"),
            ("config/mine.cfg", "package default"),
            ("config/cool.cfg", "package default"),
        ],
    );
    h.ok(&["install", "peak", zip.to_str().unwrap()]);
    let unit = game.join("BepInEx/plugins/Owner-Cool_Mod");
    assert!(unit.join("Cool.dll").is_file() && unit.join("manifest.json").is_file());
    assert!(!unit.join("README.md").exists());
    assert!(game.join("BepInEx/patchers/Owner-Cool_Mod/CoolPatch.dll").is_file());
    assert!(game.join("BepInEx/core/Owner-Cool_Mod/CoolCore.dll").is_file());
    assert_eq!(fs::read_to_string(game.join("BepInEx/config/mine.cfg")).unwrap(), "user", "the user's config was overwritten");
    assert!(game.join("BepInEx/config/cool.cfg").is_file());
    assert!(h.ok(&["mods", "peak"]).contains("on   Cool Mod 1.2.0 — Owner"));

    h.ok(&["disable", "peak", "Owner-Cool_Mod"]);
    for sub in ["plugins", "patchers", "core"] {
        assert!(!game.join(format!("BepInEx/{sub}/Owner-Cool_Mod")).exists(), "{sub} still active");
    }
    h.ok(&["enable", "peak", "Owner-Cool_Mod"]);
    assert!(game.join("BepInEx/patchers/Owner-Cool_Mod/CoolPatch.dll").is_file());

    h.ok(&["remove", "peak", "Owner-Cool_Mod"]);
    for sub in ["plugins", "patchers", "core"] {
        assert!(!game.join(format!("BepInEx/{sub}/Owner-Cool_Mod")).exists(), "{sub} left behind");
    }
}

/// A BepInEx game with the loader folders in place.
fn peak(h: &Home) -> PathBuf {
    h.game(3527290, "PEAK", &["BepInEx/core/", "BepInEx/plugins/", "BepInEx/config/", "PEAK.exe", "UnityPlayer.dll"])
}

fn read(p: PathBuf) -> String {
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn shared_file_asks_and_comes_back() {
    let h = Home::new("shared");
    let game = peak(&h);
    let shared = game.join("BepInEx/plugins/Shared.dll");
    let a = h.zip("ModA.zip", &[("BepInEx/plugins/A.dll", "a"), ("BepInEx/plugins/Shared.dll", "from A")]);
    let b = h.zip("ModB.zip", &[("BepInEx/plugins/B.dll", "b"), ("BepInEx/plugins/Shared.dll", "from B")]);
    h.ok(&["install", "peak", a.to_str().unwrap()]);

    // Without --replace nothing is written, and the message names the file and its owner.
    let (ok, text) = h.run(&["install", "peak", b.to_str().unwrap()]);
    assert!(!ok && text.contains("Shared.dll") && text.contains("ModA") && text.contains("--replace"), "{text}");
    assert!(!game.join("BepInEx/plugins/B.dll").exists());
    assert_eq!(read(shared.clone()), "from A");

    h.ok(&["install", "--replace", "peak", b.to_str().unwrap()]);
    assert_eq!(read(shared.clone()), "from B");
    assert_eq!(record_names(&h.records(3527290)), ["ModA", "ModB"]);

    // Updating A while B covers the file: B's copy stays in use, A's new one is kept.
    let a2 = h.zip("ModA.zip", &[("BepInEx/plugins/A.dll", "a2"), ("BepInEx/plugins/Shared.dll", "from A2")]);
    h.ok(&["install", "peak", a2.to_str().unwrap()]);
    assert_eq!(read(game.join("BepInEx/plugins/A.dll")), "a2");
    assert_eq!(read(shared.clone()), "from B");

    h.ok(&["remove", "peak", "B.dll"]);
    assert_eq!(read(shared.clone()), "from A2");
    assert!(game.join("BepInEx/plugins/A.dll").is_file());

    h.ok(&["remove", "peak", "A.dll"]);
    assert!(!shared.exists());
    assert!(!game.join(".linmods-replaced").exists(), "kept copies left behind");
}

#[test]
fn removing_the_older_mod_leaves_the_newer_copy() {
    let h = Home::new("older");
    let game = peak(&h);
    let a = h.zip("ModA.zip", &[("BepInEx/plugins/A.dll", "a"), ("BepInEx/plugins/Shared.dll", "from A")]);
    let b = h.zip("ModB.zip", &[("BepInEx/plugins/B.dll", "b"), ("BepInEx/plugins/Shared.dll", "from B")]);
    h.ok(&["install", "peak", a.to_str().unwrap()]);
    h.ok(&["install", "--replace", "peak", b.to_str().unwrap()]);
    h.ok(&["remove", "peak", "A.dll"]);
    assert_eq!(read(game.join("BepInEx/plugins/Shared.dll")), "from B");
    h.ok(&["remove", "peak", "B.dll"]);
    assert!(!game.join("BepInEx/plugins/Shared.dll").exists());
}

#[test]
fn a_file_replaced_inside_another_mods_folder() {
    let h = Home::new("inside");
    let game = peak(&h);
    let a = h.zip("Pack.zip", &[("Pack.dll", "BepInEx"), ("skin.png", "original")]);
    let b = h.zip("Skin.zip", &[("BepInEx/plugins/Pack/skin.png", "new skin"), ("BepInEx/plugins/Skin.dll", "s")]);
    let skin = game.join("BepInEx/plugins/Pack/skin.png");
    h.ok(&["install", "peak", a.to_str().unwrap()]);
    h.ok(&["install", "--replace", "peak", b.to_str().unwrap()]);
    assert_eq!(read(skin.clone()), "new skin");
    h.ok(&["remove", "peak", "Skin.dll"]);
    assert_eq!(read(skin.clone()), "original");
    // The other way round: removing the pack leaves the skin mod's file alone.
    h.ok(&["install", "--replace", "peak", b.to_str().unwrap()]);
    h.ok(&["remove", "peak", "Pack"]);
    assert_eq!(read(skin), "new skin");
    assert!(!game.join("BepInEx/plugins/Pack/Pack.dll").exists());
}

#[test]
fn edited_config_survives_reinstall() {
    let h = Home::new("config");
    let game = peak(&h);
    let zip = h.zip("ModA.zip", &[("BepInEx/plugins/A.dll", "a"), ("BepInEx/config/a.cfg", "default")]);
    h.ok(&["install", "peak", zip.to_str().unwrap()]);
    assert_eq!(read(game.join("BepInEx/config/a.cfg")), "default");
    fs::write(game.join("BepInEx/config/a.cfg"), "mine").unwrap();
    h.ok(&["install", "peak", zip.to_str().unwrap()]);
    assert_eq!(read(game.join("BepInEx/config/a.cfg")), "mine");
}

#[test]
fn letter_case_follows_the_game_folder() {
    let h = Home::new("case");
    let game = peak(&h);
    let zip = h.zip("ModA.zip", &[("bepinex/Plugins/A.dll", "a"), ("bepinex/plugins/Data/x.txt", "x"), ("bepinex/plugins/data/y.txt", "y")]);
    h.ok(&["install", "peak", zip.to_str().unwrap()]);
    assert!(!game.join("bepinex").exists());
    assert!(game.join("BepInEx/plugins/A.dll").is_file());
    let data = fs::read_dir(game.join("BepInEx/plugins")).unwrap().flatten().filter(|e| e.path().is_dir()).count();
    assert_eq!(data, 1, "Data and data must be one folder");
    assert!(h.ok(&["mods", "peak"]).contains("A.dll"));
    // The same file spelled differently replaces the old one instead of sitting beside it.
    let zip = h.zip("ModA.zip", &[("BepInEx/plugins/a.DLL", "a2")]);
    h.ok(&["install", "peak", zip.to_str().unwrap()]);
    assert_eq!(read(game.join("BepInEx/plugins/A.dll")), "a2");
    assert!(!game.join("BepInEx/plugins/a.DLL").exists());
}

#[test]
fn failed_install_leaves_no_trace() {
    let h = Home::new("undo");
    let game = peak(&h);
    fs::write(game.join("BepInEx/plugins/A.dll"), "old").unwrap();
    // A file sits where the archive needs a folder. Configs are copied last, so the other
    // files are already in place when this fails.
    fs::write(game.join("BepInEx/config/zz"), "in the way").unwrap();
    let zip = h.zip("ModA.zip", &[("BepInEx/plugins/A.dll", "new"), ("BepInEx/plugins/N/n.dll", "n"), ("BepInEx/config/zz/b.cfg", "b")]);
    let (ok, text) = h.run(&["install", "peak", zip.to_str().unwrap()]);
    assert!(!ok, "{text}");
    assert_eq!(read(game.join("BepInEx/plugins/A.dll")), "old");
    assert_eq!(read(game.join("BepInEx/config/zz")), "in the way");
    assert!(!game.join("BepInEx/plugins/N").exists());
    assert!(!game.join(".linmods-replaced").exists());
    assert!(record_names(&h.records(3527290)).is_empty());
}

#[test]
fn optional_file_keeps_the_main_mod() {
    let h = Home::new("optional");
    let game = peak(&h);
    // Same clean name, different files: like a main and an optional file of one mod page.
    let main = h.zip("Mod-12-1-0-1700000000.zip", &[("BepInEx/plugins/Main.dll", "m")]);
    let extra = h.zip("Mod-12-1-0-1700000001.zip", &[("BepInEx/plugins/Extra.dll", "e")]);
    h.ok(&["install", "peak", main.to_str().unwrap()]);
    h.ok(&["install", "peak", extra.to_str().unwrap()]);
    h.ok(&["remove", "peak", "Main.dll"]);
    assert!(!game.join("BepInEx/plugins/Main.dll").exists() && !game.join("BepInEx/plugins/Extra.dll").exists());
}

#[test]
fn disabled_mod_stays_disabled_when_updated() {
    let h = Home::new("off-update");
    let game = peak(&h);
    let v1 = h.zip("Fast.zip", &[("Fast.dll", "v1")]);
    h.ok(&["install", "peak", v1.to_str().unwrap()]);
    h.ok(&["disable", "peak", "Fast"]);
    let v2 = h.zip("Fast.zip", &[("Fast.dll", "v2"), ("New.dll", "n")]);
    h.ok(&["install", "peak", v2.to_str().unwrap()]);
    assert!(!game.join("BepInEx/plugins/Fast").exists(), "part of a disabled mod was enabled");
    assert_eq!(read(game.join(".linmods-disabled/BepInEx/plugins/Fast/Fast.dll")), "v2");
    assert!(game.join(".linmods-disabled/BepInEx/plugins/Fast/New.dll").is_file());
}

#[test]
fn restore_removes_installed_mods_and_names_the_rest() {
    let h = Home::new("restore");
    let game = peak(&h);
    fs::write(game.join("BepInEx/plugins/ByHand.dll"), "x").unwrap();
    let a = h.zip("ModA.zip", &[("BepInEx/plugins/A.dll", "a"), ("BepInEx/plugins/Shared.dll", "1")]);
    let b = h.zip("ModB.zip", &[("BepInEx/plugins/B.dll", "b"), ("BepInEx/plugins/Shared.dll", "2")]);
    h.ok(&["install", "peak", a.to_str().unwrap()]);
    h.ok(&["install", "--replace", "peak", b.to_str().unwrap()]);
    h.ok(&["disable", "peak", "A.dll"]);
    let out = h.ok(&["restore", "peak"]);
    assert!(out.contains("2 mods") && out.contains("By Hand") && out.contains("BepInEx"), "{out}");
    for f in ["A.dll", "B.dll", "Shared.dll"] {
        assert!(!game.join("BepInEx/plugins").join(f).exists(), "{f} left behind");
    }
    assert!(!game.join(".linmods-disabled").exists() && !game.join(".linmods-replaced").exists());
    assert!(game.join("BepInEx/plugins/ByHand.dll").is_file(), "a mod installed by hand was removed");
    assert!(game.join("PEAK.exe").is_file());
    assert!(record_names(&h.records(3527290)).is_empty());
}

#[test]
fn restore_puts_the_game_back() {
    let h = Home::new("vanilla");
    let game = h.game(3527290, "PEAK", &["PEAK.exe", "UnityPlayer.dll", "winhttp.dll", "BepInEx/core/b.dll", "BepInEx/LogOutput.log", "BepInEx/config/x.cfg"]);
    // As the loader install leaves it: its files, the folders it brought and the game's own dll.
    fs::write(game.join("winhttp.dll"), "loader").unwrap();
    fs::create_dir_all(game.join(".linmods-replaced/000001")).unwrap();
    fs::write(game.join(".linmods-replaced/000001/winhttp.dll"), "game").unwrap();
    let rec = serde_json::json!({
        "mods": [],
        "loader": {"name": "BepInEx_win_x64_5.zip", "files": ["winhttp.dll", "BepInEx/core/b.dll", "../PEAK/PEAK.exe"], "dirs": ["BepInEx", ".."]},
        "originals": {"winhttp.dll": ".linmods-replaced/000001/winhttp.dll"}, "kept": 1
    });
    fs::create_dir_all(h.0.join(".local/share/linmods")).unwrap();
    fs::write(h.0.join(".local/share/linmods/3527290.json"), rec.to_string()).unwrap();
    let a = h.zip("ModA.zip", &[("A.dll", "BepInEx")]);
    h.ok(&["install", "peak", a.to_str().unwrap()]);
    let out = h.ok(&["restore", "peak"]);
    assert!(out.contains("1 mod and the loader (BepInEx_win_x64_5.zip)") && !out.contains("still there"), "{out}");
    let mut left: Vec<String> = fs::read_dir(&game).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    left.sort();
    assert_eq!(left, ["PEAK.exe", "UnityPlayer.dll", "winhttp.dll"]);
    assert_eq!(read(game.join("winhttp.dll")), "game");
}

#[test]
fn r2modman_import_is_recorded_and_can_be_restored() {
    let h = Home::new("r2");
    let game = h.game(3527290, "PEAK", &["PEAK.exe", "UnityPlayer.dll"]);
    let schema = serde_json::json!({"games": {"peak": {"r2modman": [{"internalFolderName": "PEAK", "distributions": [{"platform": "steam", "identifier": "3527290"}]}]}}});
    // Fresh cache: the import doesn't go to the network.
    let find_cache = h.0.join(".cache/linmods/thunderstore");
    fs::create_dir_all(&find_cache).unwrap();
    fs::write(find_cache.join("schema.json"), schema.to_string()).unwrap();
    let prof = h.0.join(".config/r2modmanPlus-local/PEAK/profiles/Default");
    for (f, data) in [
        ("winhttp.dll", "loader"),
        ("BepInEx/core/BepInEx.dll", "core"),
        ("BepInEx/config/a.cfg", "cfg"),
        ("BepInEx/plugins/Own-On/On.dll", "on"),
        ("BepInEx/plugins/Own-Off/Off.dll.old", "off"),
        ("mods.yml", "- manifestVersion: 1\n  name: Own-On\n  enabled: true\n- manifestVersion: 1\n  name: Own-Off\n  enabled: false\n"),
    ] {
        fs::create_dir_all(prof.join(f).parent().unwrap()).unwrap();
        fs::write(prof.join(f), data).unwrap();
    }
    let out = h.ok(&["r2modman", "import", "peak"]);
    assert!(out.contains("2 mods imported") && out.contains("BepInEx was installed too"), "{out}");
    assert!(game.join("BepInEx/plugins/Own-On/On.dll").is_file());
    assert_eq!(read(game.join(".linmods-disabled/BepInEx/plugins/Own-Off/Off.dll")), "off");
    assert!(!game.join(".linmods-replaced").exists());
    h.ok(&["restore", "peak"]);
    let mut left: Vec<String> = fs::read_dir(&game).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    left.sort();
    assert_eq!(left, ["PEAK.exe", "UnityPlayer.dll"]);
}

#[test]
fn renamed_archive_of_the_same_mod_is_an_update() {
    let h = Home::new("renamed");
    let game = peak(&h);
    let files = |v: &'static str| [("BepInEx/plugins/A.dll", v), ("BepInEx/config/a.cfg", "default")];
    let v1 = h.zip("Mod v1.zip", &files("1"));
    let v2 = h.zip("Mod v2.zip", &files("2"));
    h.ok(&["install", "peak", v1.to_str().unwrap()]);
    h.ok(&["install", "peak", v2.to_str().unwrap()]);
    assert_eq!(read(game.join("BepInEx/plugins/A.dll")), "2");
    assert_eq!(record_names(&h.records(3527290)), ["Mod v2"]);
    // A config that belongs to the user, not to the mod, is never the mod's to remove.
    fs::write(game.join("BepInEx/config/mine.cfg"), "mine").unwrap();
    let other = h.zip("Other.zip", &[("BepInEx/plugins/O.dll", "o"), ("BepInEx/config/mine.cfg", "default")]);
    h.ok(&["install", "peak", other.to_str().unwrap()]);
    h.ok(&["remove", "peak", "O.dll"]);
    assert_eq!(read(game.join("BepInEx/config/mine.cfg")), "mine");
}

#[test]
fn data_from_the_old_name_moves_over() {
    let h = Home::new("migrate");
    let game = peak(&h);
    let file = |p: PathBuf, data: &str| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    };
    file(game.join(".linex-disabled/BepInEx/plugins/Off.dll"), "off");
    file(game.join(".linex-replaced/000001/BepInEx/plugins/S.dll"), "from A");
    file(game.join("BepInEx/plugins/S.dll"), "from B");
    let rec = serde_json::json!({"mods": [
        {"name": "A", "files": ["BepInEx/plugins/S.dll"], "archive": "", "replaced": {"BepInEx/plugins/S.dll": ".linex-replaced/000001/BepInEx/plugins/S.dll"}},
        {"name": "B", "files": ["BepInEx/plugins/S.dll"], "archive": ""}], "kept": 1});
    file(h.0.join(".local/share/linex-mods/3527290.json"), &rec.to_string());
    file(h.0.join(".config/linex-mods/config.json"), r#"{"lang":"en"}"#);
    assert!(h.ok(&["mods", "peak"]).contains("Off"));
    assert!(h.0.join(".config/linmods/config.json").is_file() && !h.0.join(".config/linex-mods").exists());
    h.ok(&["remove", "peak", "S.dll"]);
    assert_eq!(read(game.join("BepInEx/plugins/S.dll")), "from A");
    // A second run changes nothing, and existing data is never overwritten.
    file(h.0.join(".local/share/linex-mods/3527290.json"), "{}");
    assert_eq!(record_names(&h.records(3527290)), ["A"]);
    h.ok(&["games"]);
    assert_eq!(record_names(&h.records(3527290)), ["A"]);
}

/// Data as 0.2.2 left it, with a mod that is off and lives in the Windows user's folder, the list
/// of downloads and a window of that version still open.
#[test]
fn data_of_lincast_mods_moves_over() {
    let h = Home::new("migrate2");
    let game = peak(&h);
    let file = |p: PathBuf, data: &str| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    };
    file(game.join(".lincast-disabled/000002/.lincast-user/Mods/C.pak"), "c");
    file(game.join(".lincast-replaced/000001/BepInEx/plugins/S.dll"), "from A");
    file(game.join(".lincast-profiles/1/a.cfg"), "mine");
    file(game.join("BepInEx/plugins/S.dll"), "from B");
    // Something the new version already made isn't in the way.
    file(game.join(".linmods-disabled/000009/x"), "new");
    std::os::unix::fs::symlink("/nowhere", game.join(".lincast-user")).unwrap();
    let rec = serde_json::json!({"mods": [
        {"name": "A", "files": ["BepInEx/plugins/S.dll"], "archive": "", "replaced": {"BepInEx/plugins/S.dll": ".lincast-replaced/000001/BepInEx/plugins/S.dll"}},
        {"name": "B", "files": ["BepInEx/plugins/S.dll"], "archive": ""},
        {"name": "C", "files": [".lincast-user/Mods/C.pak"], "archive": "", "off": ".lincast-disabled/000002"}], "kept": 2});
    let data = h.0.join(".local/share/lincast-mods");
    file(data.join("3527290.json"), &rec.to_string());
    file(data.join("99.json"), r#"{"mods":[{"name":"Z","files":[".lincast-user/z"],"archive":""}]}"#);
    file(data.join("downloads.json"), &serde_json::json!({"items": [{"path": data.join("downloads/a.zip")}]}).to_string());
    file(h.0.join(".local/state/lincast-mods/lincast-mods.log"), "before\n");
    let run = h.0.join("run");
    fs::create_dir_all(&run).unwrap();

    // No desktop: the notice about the open window would show up on the real one.
    let games = || {
        let bin = env!("CARGO_BIN_EXE_linmods");
        Command::new(bin).arg("games").env_clear().envs([("HOME", h.0.as_path()), ("XDG_RUNTIME_DIR", run.as_path())]).env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent").output().unwrap()
    };
    let window = std::os::unix::net::UnixListener::bind(run.join("lincast-mods.sock")).unwrap();
    let out = games();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("Close its window"), "{out:?}");
    assert!(data.join("3527290.json").is_file(), "nothing moves with the window open");
    drop(window);

    let out = games();
    assert!(out.status.success(), "{out:?}");
    assert!(!data.exists());
    let data = h.0.join(".local/share/linmods");
    let text = read(data.join("3527290.json"));
    assert!(!text.contains("lincast") && text.contains("\".linmods-disabled/000002\"") && text.contains("\".linmods-user/Mods/C.pak\""), "{text}");
    assert_eq!(read(game.join(".linmods-disabled/000002/.linmods-user/Mods/C.pak")), "c");
    assert_eq!(read(game.join(".linmods-disabled/000009/x")), "new");
    assert_eq!(read(game.join(".linmods-profiles/1/a.cfg")), "mine");
    assert!(game.join(".linmods-user").is_symlink());
    assert!(fs::read_dir(&game).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains("lincast")));
    assert!(read(data.join("downloads.json")).contains(".local/share/linmods/downloads/a.zip"));
    // The new log already exists here: the notice that couldn't be shown is in it.
    assert_eq!(read(h.0.join(".local/state/linmods/lincast-mods.log")), "before\n");
    // This game isn't here now: its record waits for its folder.
    assert!(read(data.join("99.json")).contains(".lincast-user/z"));
    h.ok(&["remove", "peak", "S.dll"]);
    assert_eq!(read(game.join("BepInEx/plugins/S.dll")), "from A");
}

#[test]
fn the_updater_of_0_2_2_takes_this_version() {
    let h = Home::new("oldname");
    let new = h.0.join(".lincast-mods-x86_64.AppImage.new");
    fs::copy(env!("CARGO_BIN_EXE_linmods"), &new).unwrap();
    // A process that another test starts during the copy holds the file open until its own exec.
    let says = |p: &std::path::Path| {
        for _ in 0..100 {
            match Command::new(p).arg("--version").output() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(std::time::Duration::from_millis(20)),
                out => return String::from_utf8(out.unwrap().stdout).unwrap(),
            }
        }
        panic!("{} is still busy", p.display());
    };
    assert_eq!(says(&new).trim(), format!("lincast-mods {}", env!("CARGO_PKG_VERSION")));
    assert_eq!(says(std::path::Path::new(env!("CARGO_BIN_EXE_linmods"))).trim(), format!("linmods {}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn data_of_lin_mods_and_lincastr_mods_moves_over() {
    let h = Home::new("migrate3");
    let game = peak(&h);
    let file = |p: PathBuf, data: &str| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    };
    file(game.join(".lin-mods-paks/A.pak"), "a");
    std::os::unix::fs::symlink(".lin-mods-paks/A.pak", game.join("re_chunk_000.pak.patch_001.pak")).unwrap();
    file(h.0.join(".local/share/lin-mods/3527290.json"), r#"{"mods":[{"name":"A","files":[".lin-mods-paks/A.pak"],"archive":""}]}"#);
    file(h.0.join(".config/lincastr-mods/config.json"), r#"{"lang":"en"}"#);
    h.ok(&["games"]);
    assert!(h.0.join(".config/linmods/config.json").is_file());
    assert!(read(h.0.join(".local/share/linmods/3527290.json")).contains(".linmods-paks/A.pak"));
    assert_eq!(read(game.join("re_chunk_000.pak.patch_001.pak")), "a");
    let new = h.0.join(".lin-mods-x86_64.new");
    fs::copy(env!("CARGO_BIN_EXE_linmods"), &new).unwrap();
    let out = loop {
        match Command::new(&new).arg("--version").output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(std::time::Duration::from_millis(20)),
            out => break out.unwrap(),
        }
    };
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), format!("lin-mods {}", env!("CARGO_PKG_VERSION")));
}

/// Creates the game's Proton prefix, as the first run does.
fn prefix(h: &Home, appid: u32) -> PathBuf {
    let p = h.steamapps().join(format!("compatdata/{appid}/pfx"));
    fs::create_dir_all(p.join("drive_c/windows/system32")).unwrap();
    fs::write(p.join("user.reg"), "WINE REGISTRY Version 2\n\n[Software\\\\Wine\\\\DllOverrides] 2\n\"atiadlxx\"=\"disabled\"\n\n[Z] 3\n").unwrap();
    p
}

#[test]
fn proton_fix_edits_the_prefix_and_restore_undoes_it() {
    let h = Home::new("proton");
    let game = peak(&h);
    let (ok, text) = h.run(&["fix", "peak"]);
    assert!(!ok && text.contains("open PEAK once"), "{text}");
    let p = prefix(&h, 3527290);
    let before = read(p.join("user.reg"));
    h.ok(&["fix", "peak"]);
    let reg = read(p.join("user.reg"));
    assert!(reg.contains("\"winhttp\"=\"native,builtin\"\n\"atiadlxx\"=\"disabled\""), "{reg}");
    assert_eq!(read(p.join("user.reg.linmods-backup")), before);
    // With the loader recorded as the app's, restoring takes the setting back too.
    let rec = serde_json::json!({"loader": {"name": "b.zip", "files": [], "dirs": ["BepInEx"]}});
    fs::create_dir_all(h.0.join(".local/share/linmods")).unwrap();
    fs::write(h.0.join(".local/share/linmods/3527290.json"), rec.to_string()).unwrap();
    h.ok(&["restore", "peak"]);
    assert_eq!(read(p.join("user.reg")), before);
    assert!(!game.join("BepInEx").exists());
}

#[test]
fn vcrun_goes_through_protontricks_and_is_checked() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("vcrun");
    peak(&h);
    let dll = prefix(&h, 3527290).join("drive_c/windows/system32/vcruntime140.dll");
    fs::write(&dll, "MZ................................Wine builtin DLL").unwrap();
    let tool = h.0.join("bin/protontricks");
    fs::create_dir_all(tool.parent().unwrap()).unwrap();
    let script = |body: &str| {
        fs::write(&tool, format!("#!/bin/sh\necho \"$@\" > '{}'\n{body}\n", h.0.join("args").display())).unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    };
    // Says it worked but installed nothing: that is a failure.
    script("exit 0");
    assert!(!h.run(&["vcrun", "peak"]).0);
    script(&format!("printf 'MZ microsoft' > '{}'", dll.display()));
    h.ok(&["vcrun", "peak"]);
    assert_eq!(read(h.0.join("args")).trim(), "3527290 -q vcrun2022");
}

/// Mods, the record and the Wine setting of a game that isn't from Steam.
#[test]
fn games_from_other_launchers_get_mods_too() {
    let h = Home::new("others");
    let write = |p: PathBuf, data: String| {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    };
    let unity = |rel: &str| {
        let d = h.0.join(rel);
        fs::create_dir_all(d.join("BepInEx/core")).unwrap();
        for f in ["Game.exe", "UnityPlayer.dll"] {
            fs::write(d.join(f), "").unwrap();
        }
        d
    };
    let reg = "WINE REGISTRY Version 2\n".to_string();
    let heroic = h.0.join(".config/heroic");
    let epic = unity("Games/Heroic/EpicOne");
    write(heroic.join("legendaryConfig/legendary/installed.json"), serde_json::json!({"abc": {"title": "Epic One", "install_path": epic}}).to_string());
    write(heroic.join("GamesConfig/abc.json"), serde_json::json!({"abc": {"winePrefix": h.0.join("pfx-epic")}}).to_string());
    write(h.0.join("pfx-epic/pfx/user.reg"), reg.clone());
    let gog = unity("Games/Heroic/gogdir");
    write(heroic.join("gog_store/installed.json"), serde_json::json!({"installed": [{"appName": "77", "install_path": gog}]}).to_string());
    write(heroic.join("store_cache/gog_library.json"), serde_json::json!({"games": [{"app_name": "77", "title": "Gog Two"}]}).to_string());
    let bottle = h.0.join(".local/share/bottles/bottles/Gaming");
    let inside = unity(".local/share/bottles/bottles/Gaming/drive_c/Three");
    write(bottle.join("bottle.yml"), "External_Programs:\n  a:\n    name: Bottle Three\n    path: C:\\\\Three\\\\Game.exe\nName: Gaming\n".replace("\\\\", "\\"));
    write(bottle.join("user.reg"), reg);
    // Already in Steam: shown once, as Steam's.
    let game = peak(&h);
    write(h.0.join(".local/share/lutris/games/peak-1.yml"), format!("game:\n  exe: {}/PEAK.exe\nname: PEAK lutris\n", game.display()));

    let list = h.ok(&["games"]);
    for n in ["Epic One", "Gog Two", "Bottle Three", "PEAK"] {
        assert!(list.contains(n), "{n} missing: {list}");
    }
    assert!(!list.contains("PEAK lutris"), "{list}");

    let z = h.zip("Cool.zip", &[("BepInEx/plugins/Cool.dll", "x")]);
    for (name, dir, prefix) in [("epic one", &epic, h.0.join("pfx-epic/pfx")), ("bottle three", &inside, bottle.clone())] {
        h.ok(&["install", name, z.to_str().unwrap()]);
        assert!(dir.join("BepInEx/plugins/Cool.dll").is_file(), "{name}");
        h.ok(&["fix", name]);
        assert!(read(prefix.join("user.reg")).contains("\"winhttp\"=\"native,builtin\""), "{name}");
        h.ok(&["remove", name, "Cool.dll"]);
        assert!(!dir.join("BepInEx/plugins/Cool.dll").exists(), "{name}");
    }
    let (ok, text) = h.run(&["vcrun", "epic one"]);
    assert!(!ok && text.contains("Heroic"), "{text}");
}

/// Files of a game without a loader (Skyrim's Data folder): order, disabling and restoring.
#[test]
fn files_mixed_with_the_games_come_apart_again() {
    let h = Home::new("files");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    fs::create_dir_all(game.join("Data/Textures")).unwrap();
    fs::write(game.join("Data/Textures/sky.dds"), "vanilla").unwrap();
    let before = tree(&game);
    let sky = game.join("Data/Textures/sky.dds");
    let a = h.zip("Blue.zip", &[("Blue Sky/textures/SKY.dds", "blue"), ("Blue Sky/Blue.esp", "a"), ("readme.txt", "x")]);
    let b = h.zip("Red.zip", &[("Data/textures/sky.dds", "red"), ("Data/Red.esp", "b"), ("red_loader.exe", "exe")]);
    h.ok(&["install", "skyrim", a.to_str().unwrap()]);
    assert_eq!(read(sky.clone()), "blue");
    assert!(game.join("Data/Blue.esp").is_file() && !game.join("Data/readme.txt").exists());
    let (ok, text) = h.run(&["install", "skyrim", b.to_str().unwrap()]);
    assert!(!ok && text.contains("Blue"), "{text}");
    h.ok(&["install", "--replace", "skyrim", b.to_str().unwrap()]);
    assert_eq!(read(sky.clone()), "red");
    assert!(game.join("red_loader.exe").is_file(), "files beside Data go beside Data");

    let text = h.ok(&["conflicts", "skyrim"]);
    assert!(text.contains("Red wins over Blue") && text.contains("Data/Textures/sky.dds"), "{text}");
    h.ok(&["prefer", "skyrim", "Blue", "Red"]);
    assert_eq!(read(sky.clone()), "blue");
    assert!(!h.run(&["prefer", "skyrim", "Blue", "Red"]).0, "nothing left to change");

    h.ok(&["disable", "skyrim", "Blue"]);
    assert_eq!(read(sky.clone()), "red");
    assert!(!game.join("Data/Blue.esp").exists() && h.ok(&["mods", "skyrim"]).contains("off  Blue"));
    h.ok(&["disable", "skyrim", "Red"]);
    assert_eq!(read(sky.clone()), "vanilla");
    h.ok(&["enable", "skyrim", "Blue"]);
    assert_eq!(read(sky.clone()), "blue");
    // Updating a disabled mod turns it on.
    h.ok(&["install", "--replace", "skyrim", b.to_str().unwrap()]);
    assert_eq!(read(sky.clone()), "red");
    h.ok(&["remove", "skyrim", "Red"]);
    assert_eq!(read(sky.clone()), "blue");
    h.ok(&["restore", "skyrim"]);
    assert_eq!(tree(&game), before);
}

#[test]
fn games_can_be_defined_by_the_user() {
    let h = Home::new("defs");
    let game = h.game(777, "My Game", &["Game.exe"]);
    assert!(!h.ok(&["games"]).contains("My Game"));
    let dir = h.0.join(".config/linmods/games");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("mine.toml"), "[[game]]\nname = \"My Game\"\nsteam = [777]\nloader = \"files\"\nmods = \"Mods\"\nmarker = \"mod.info\"\n").unwrap();
    fs::write(dir.join("bad.toml"), "[[game]]\nname = \"Bad\"\nloader = \"files\"\nmods = \"../..\"\n").unwrap();
    let text = h.ok(&["games"]);
    assert!(text.contains("My Game  [Mods folder") && text.contains("bad.toml"), "{text}");
    let z = h.zip("Pack.zip", &[("wrap/One/mod.info", ""), ("wrap/One/a.txt", "1"), ("wrap/Two/mod.info", "")]);
    h.ok(&["install", "my game", z.to_str().unwrap()]);
    assert!(game.join("Mods/One/a.txt").is_file() && game.join("Mods/Two/mod.info").is_file());
    let odd = h.zip("Odd.zip", &[("picture.png", "")]);
    assert!(!h.run(&["install", "my game", odd.to_str().unwrap()]).0);
}

/// Every file under a folder, with its content.
fn tree(dir: &std::path::Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() { out.extend(tree(&e.path())) } else { out.push((e.path(), read(e.path()))) }
    }
    out.sort();
    out
}

#[test]
fn installers_ask_what_to_install() {
    let h = Home::new("fomod");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let xml = r#"<config><moduleName>Sky</moduleName>
      <requiredInstallFiles><file source="core.esp" destination="core.esp"/></requiredInstallFiles>
      <installSteps><installStep name="S"><optionalFileGroups><group name="Size" type="SelectExactlyOne"><plugins order="Explicit">
        <plugin name="Small"><files><folder source="small" destination="Textures"/></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
        <plugin name="Big"><files><folder source="big" destination="Textures"/></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
      </plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
    let z = h.zip("Sky.zip", &[("Sky/FOMOD/moduleconfig.xml", xml), ("Sky/core.esp", "c"), ("Sky/small/sky.dds", "small"), ("Sky/big/sky.dds", "big")]);
    let file = z.to_str().unwrap();
    let text = h.ok(&["install", "skyrim", file]);
    assert!(text.contains("Size=Small"), "{text}");
    assert_eq!(read(game.join("Data/Textures/sky.dds")), "small");
    h.ok(&["install", "--option", "size=big", "skyrim", file]);
    assert_eq!(read(game.join("Data/Textures/sky.dds")), "big");
    assert!(game.join("Data/core.esp").is_file() && !game.join("Data/FOMOD").exists());
    assert!(!h.run(&["install", "--option", "size=huge", "skyrim", file]).0);
    h.ok(&["remove", "skyrim", "Sky"]);
    assert!(!game.join("Data/core.esp").exists() && !game.join("Data/Textures").exists());
}

/// A plugin file with nothing but its header, like the ones of these games. `master`: .esm flag.
fn plugin(master: bool, needs: &[&str]) -> String {
    let mut data = String::from("HEDR\u{c}\0\0\0\0?\0\0\0\0\0\u{8}\0\0");
    for n in needs {
        data += &format!("MAST{}\0{n}\0DATA\u{8}\0\0\0\0\0\0\0\0\0", char::from(n.len() as u8 + 1));
    }
    assert!(data.is_ascii() && data.len() < 128);
    format!("TES4{}\0\0\0{}\0\0\0\0\0\0\0\0\0\0\0\u{2c}\0\0\0{data}", char::from(data.len() as u8), char::from(master as u8))
}

#[test]
fn plugins_are_turned_on_and_sorted() {
    let h = Home::new("plugins");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/"]);
    fs::write(game.join("Data/Skyrim.esm"), plugin(true, &[])).unwrap();
    let a = h.zip("Alpha.zip", &[("Alpha.esp", &plugin(false, &["Skyrim.esm"]))]);
    // The game was never opened: the mod goes in and the app says why its plugin is off.
    let text = h.ok(&["install", "skyrim", a.to_str().unwrap()]);
    assert!(text.contains("plugins are off") && text.contains("once"), "{text}");
    h.ok(&["remove", "skyrim", "Alpha"]);

    let pfx = h.steamapps().join("compatdata/489830/pfx");
    let local = pfx.join("drive_c/users/steamuser/AppData/Local/Skyrim Special Edition");
    fs::create_dir_all(&local).unwrap();
    fs::write(pfx.join("user.reg"), "WINE REGISTRY Version 2\n").unwrap();
    // As the launcher writes it: another letter case.
    fs::write(local.join("plugins.txt"), "").unwrap();
    let b = h.zip("Beta.zip", &[("Beta.esp", &plugin(false, &["Skyrim.esm", "Gone.esm"]))]);
    for z in [&a, &b] {
        h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    }
    assert_eq!(read(local.join("Plugins.txt")).replace('\r', ""), "*Alpha.esp\n*Beta.esp\n");
    assert!(!local.join("plugins.txt").exists());
    let text = h.ok(&["plugins", "skyrim"]);
    assert!(text.contains("[x] Skyrim.esm\n[x] Alpha.esp\n[x] Beta.esp  (needs Gone.esm)"), "{text}");

    // LOOT's list, as if downloaded today.
    let loot = h.0.join(".cache/linmods/loot");
    for (f, text) in [("skyrimse/masterlist.yaml", "plugins:\n  - name: 'Alpha.esp'\n    after: ['Beta.esp']\n"), ("prelude/prelude.yaml", "common: []\n")] {
        fs::create_dir_all(loot.join(f).parent().unwrap()).unwrap();
        fs::write(loot.join(f), text).unwrap();
    }
    h.ok(&["plugins", "skyrim", "sort"]);
    assert_eq!(read(local.join("Plugins.txt")).replace('\r', ""), "*Beta.esp\n*Alpha.esp\n");
    // Back, but for what was turned off meanwhile; only once.
    h.ok(&["plugins", "skyrim", "off", "Beta.esp"]);
    h.ok(&["plugins", "skyrim", "undo"]);
    assert_eq!(read(local.join("Plugins.txt")).replace('\r', ""), "*Alpha.esp\nBeta.esp\n");
    assert!(!h.run(&["plugins", "skyrim", "undo"]).0);
    h.ok(&["plugins", "skyrim", "on", "Beta.esp"]);
    h.ok(&["plugins", "skyrim", "sort"]);

    h.ok(&["plugins", "skyrim", "move", "alpha.esp", "2"]);
    assert_eq!(read(local.join("Plugins.txt")).replace('\r', ""), "*Alpha.esp\n*Beta.esp\n");
    // Not before the game's own master.
    assert!(!h.run(&["plugins", "skyrim", "move", "alpha.esp", "1"]).0);
    h.ok(&["plugins", "skyrim", "move", "Alpha.esp", "3"]);

    // A plugin turned off by hand stays off when its mod is updated.
    h.ok(&["plugins", "skyrim", "off", "alpha.esp"]);
    h.ok(&["install", "skyrim", a.to_str().unwrap()]);
    assert_eq!(read(local.join("Plugins.txt")).replace('\r', ""), "*Beta.esp\nAlpha.esp\n");
    h.ok(&["disable", "skyrim", "Beta"]);
    assert_eq!(read(local.join("Plugins.txt")).replace('\r', ""), "Alpha.esp\n");
    h.ok(&["enable", "skyrim", "Beta"]);
    assert!(read(local.join("Plugins.txt")).contains("*Beta.esp"));
    h.ok(&["restore", "skyrim"]);
    assert_eq!(read(local.join("Plugins.txt")), "");
}

#[test]
fn restore_takes_what_the_mods_created() {
    let h = Home::new("generated");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let z = h.zip("Blue.zip", &[("textures/sky.dds", "b")]);
    h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    fs::create_dir_all(game.join("Data/SKSE")).unwrap();
    fs::write(game.join("Data/SKSE/a.ini"), "").unwrap();
    // As the window records it after the game closes. A path outside the game is ignored.
    let p = h.0.join(".local/share/linmods/489830.json");
    let mut recs = h.records(489830);
    recs["generated"] = serde_json::json!(["Data/SKSE/a.ini", "Data/gone.ini", "../../../keep.txt"]);
    fs::write(&p, recs.to_string()).unwrap();
    let keep = game.join("../../../keep.txt");
    fs::write(&keep, "").unwrap();
    assert_eq!(h.ok(&["generated", "skyrim"]).trim(), "Data/SKSE/a.ini");
    let out = h.ok(&["restore", "skyrim"]);
    assert!(out.contains("created, also in the trash: 1."), "{out}");
    assert!(!game.join("Data/SKSE").exists() && game.join("Data/Skyrim.esm").is_file() && keep.is_file());
    assert_eq!(h.ok(&["generated", "skyrim"]).trim(), "");
}

/// Answers every request with one of the files, until the test ends.
fn serve(files: Vec<(String, Vec<u8>)>) -> String {
    use std::io::{BufRead, BufReader};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", l.local_addr().unwrap());
    let base = addr.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
            let path = lines.next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
            lines.for_each(drop);
            let text = |b: &Vec<u8>| std::str::from_utf8(b).map_or_else(|_| b.clone(), |t| t.replace("BASE", &base).into_bytes());
            let body = files.iter().find(|(p, _)| *p == path).map(|(_, b)| text(b)).unwrap_or_default();
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
            let _ = s.write_all(&body);
        }
    });
    addr
}

#[test]
fn the_app_replaces_itself_only_with_what_it_can_verify() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("update");
    let exe = h.0.join("linmods");
    let asset = format!("linmods-{}", std::env::consts::ARCH);
    let update = |new: &str, sum: &str| -> (bool, String) {
        fs::copy(env!("CARGO_BIN_EXE_linmods"), &exe).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let latest = format!(r#"{{"tag_name":"v9.9.9","assets":[{{"name":"{asset}","browser_download_url":"BASE/file","digest":"sha256:{sum}"}}]}}"#);
        let server = serve(vec![("/latest".into(), latest.into_bytes()), ("/file".into(), new.as_bytes().to_vec())]);
        let mut cmd = Command::new(&exe);
        cmd.arg("update").env_clear().env("HOME", &h.0).env("LANG", "C").env("PATH", std::env::var("PATH").unwrap()).env("LINMODS_UPDATE_SERVER", server);
        // "Text file busy": a program started by another test may hold the copy open for an instant.
        let out = loop {
            match cmd.output() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(std::time::Duration::from_millis(20)),
                r => break r.unwrap(),
            }
        };
        (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr))
    };
    let sum = |s: &str| {
        let p = h.0.join("sum");
        fs::write(&p, s).unwrap();
        String::from_utf8(Command::new("sha256sum").arg(p).output().unwrap().stdout).unwrap()[..64].to_string()
    };
    let same = |exe: &Path| fs::read(exe).unwrap() == fs::read(env!("CARGO_BIN_EXE_linmods")).unwrap();
    let good = "#!/bin/sh\necho linmods 9.9.9\n";

    let (ok, text) = update(good, &"0".repeat(64));
    assert!(!ok && text.contains("damaged") && same(&exe), "{text}");
    let broken = "#!/bin/sh\nexit 1\n";
    let (ok, text) = update(broken, &sum(broken));
    assert!(!ok && text.contains("doesn't start") && same(&exe), "{text}");
    let (ok, text) = update(good, &sum(good));
    assert!(ok && text.contains("9.9.9 was installed"), "{text}");
    assert_eq!(read(exe.clone()), good);
    assert!(!h.0.join(".linmods.new").exists());
}

#[test]
fn the_script_extender_takes_the_launchers_place() {
    let h = Home::new("skse");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "SkyrimSELauncher.exe", "Data/Skyrim.esm"]);
    let launcher = game.join("SkyrimSELauncher.exe");
    fs::write(&launcher, "bethesda").unwrap();
    let before = tree(&game);
    let skse = |v: &str| h.zip(&format!("skse64_{v}.zip"), &[("skse64/SKSE64_loader.exe", v), ("skse64/skse64_1_6.dll", v), ("skse64/Data/Scripts/a.pex", v), ("skse64/src/main.cpp", v)]);
    let (one, two) = (skse("1"), skse("2"));

    // Never opened: the game's own launcher has to run first.
    let text = h.ok(&["install", "skyrim", one.to_str().unwrap()]);
    assert!(text.contains("open Skyrim Special Edition once"), "{text}");
    assert_eq!(read(launcher.clone()), "bethesda");
    assert!(game.join("Data/Scripts/a.pex").is_file() && !game.join("src").exists());
    let p = prefix(&h, 489830);
    fs::create_dir_all(p.join("drive_c/users/steamuser/Documents/My Games/Skyrim Special Edition")).unwrap();
    h.ok(&["fix", "skyrim"]);
    assert_eq!(read(launcher.clone()), "1");

    // An update of the extender, and then one of the game, which brings its launcher back.
    h.ok(&["install", "--replace", "skyrim", two.to_str().unwrap()]);
    assert_eq!(read(launcher.clone()), "2");
    fs::write(&launcher, "bethesda 2").unwrap();
    h.ok(&["fix", "skyrim"]);
    assert_eq!(read(launcher.clone()), "2");

    let name = h.records(489830)["mods"][0]["name"].as_str().unwrap().to_string();
    h.ok(&["disable", "skyrim", &name]);
    assert_eq!(read(launcher.clone()), "bethesda 2");
    h.ok(&["enable", "skyrim", &name]);
    assert_eq!(read(launcher.clone()), "2");
    h.ok(&["restore", "skyrim"]);
    assert_eq!(read(launcher.clone()), "bethesda 2");
    fs::write(&launcher, "bethesda").unwrap();
    assert_eq!(tree(&game), before, "nothing is left behind");
}

#[test]
fn loose_files_are_allowed_while_a_mod_needs_them() {
    let h = Home::new("loose");
    let docs = |id: u32, dir: &str| {
        let d = prefix(&h, id).join("drive_c/users/steamuser/Documents/My Games").join(dir);
        fs::create_dir_all(&d).unwrap();
        d
    };
    let z = h.zip("Tex.zip", &[("textures/a.dds", "x")]);
    let z = z.to_str().unwrap();

    let game = h.game(22380, "Fallout New Vegas", &["FalloutNV.exe", "Data/FalloutNV.esm"]);
    let before = tree(&game);
    let ini = docs(22380, "FalloutNV").join("FALLOUT.INI");
    // "é" in Windows' encoding: not valid UTF-8.
    let text = b"[General]\r\nsName=\xe9\r\n[Archive]\r\nSArchiveList=Fallout - Textures.bsa, Fallout - Meshes.bsa\r\nSInvalidationFile=ArchiveInvalidation.txt\r\n[Z]\r\na=1\r\n";
    fs::write(&ini, text).unwrap();
    h.ok(&["install", "vegas", z]);
    let now = String::from_utf8_lossy(&fs::read(&ini).unwrap()).to_string();
    assert!(now.contains("SArchiveList=Fallout - Invalidation.bsa, Fallout - Textures.bsa, Fallout - Meshes.bsa\r\n"), "{now}");
    assert!(now.contains("bInvalidateOlderFiles=1\r\n") && now.contains("SInvalidationFile=\r\n"), "{now}");
    assert!(game.join("Data/Fallout - Invalidation.bsa").is_file());
    h.ok(&["fix", "vegas"]);
    assert_eq!(String::from_utf8_lossy(&fs::read(&ini).unwrap()), now, "twice changes nothing");
    h.ok(&["disable", "vegas", "Tex"]);
    assert_eq!(fs::read(&ini).unwrap(), text);
    h.ok(&["enable", "vegas", "Tex"]);
    h.ok(&["restore", "vegas"]);
    assert_eq!(fs::read(&ini).unwrap(), text);
    assert_eq!(tree(&game), before);

    // Fallout 4 has an .ini for this; what the user had there stays.
    h.game(377160, "Fallout 4", &["Fallout4.exe", "Data/Fallout4.esm"]);
    let ini = docs(377160, "Fallout4").join("Fallout4Custom.ini");
    h.ok(&["install", "fallout 4", z]);
    assert_eq!(read(ini.clone()), "[Archive]\r\nsResourceDataDirsFinal=\r\nbInvalidateOlderFiles=1\r\n");
    h.ok(&["remove", "fallout 4", "Tex"]);
    assert!(!ini.exists());
    fs::write(&ini, "[Display]\niSize=1\n[Archive]\nbInvalidateOlderFiles=1\n").unwrap();
    h.ok(&["install", "fallout 4", z]);
    h.ok(&["remove", "fallout 4", "Tex"]);
    assert_eq!(read(ini), "[Display]\niSize=1\n[Archive]\nbInvalidateOlderFiles=1\n");

    // Starfield has no launcher to replace: the option goes in Steam.
    let game = h.game(1716740, "Starfield", &["Starfield.exe", "Data/Starfield.esm"]);
    let sfse = h.zip("sfse.zip", &[("sfse/sfse_loader.exe", "x"), ("sfse/sfse_1_16.dll", "x")]);
    let text = h.ok(&["install", "starfield", sfse.to_str().unwrap()]);
    assert!(text.contains(r#"bash -c 'exec "${@/%Starfield.exe/sfse_loader.exe}"' -- %command%"#), "{text}");
    assert!(game.join("sfse_loader.exe").is_file() && game.join("sfse_1_16.dll").is_file());
}

/// The folder without the copies kept aside, which get new numbers.
fn in_use(dir: &Path) -> Vec<(PathBuf, String)> {
    tree(dir).into_iter().filter(|(p, _)| !p.to_string_lossy().contains(".linmods-")).collect()
}

#[test]
fn profiles_come_back_as_they_were() {
    let h = Home::new("profiles");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm", "Data/textures/shared.dds"]);
    let vanilla = tree(&game);
    for m in ["A", "B", "C"] {
        let z = h.zip(&format!("{m}.zip"), &[("textures/shared.dds", m), (&format!("textures/{m}.dds"), m)]);
        h.ok(&["install", "--replace", "skyrim", z.to_str().unwrap()]);
    }
    // Not the order they were installed in: A, C, B from the bottom up.
    h.ok(&["prefer", "skyrim", "B", "C"]);
    let shared = game.join("Data/textures/shared.dds");
    let first = in_use(&game);
    assert_eq!(read(shared.clone()), "B");

    assert!(h.ok(&["profiles", "skyrim"]).contains("* Default"));
    h.ok(&["profiles", "skyrim", "new", "--empty", "Clean"]);
    assert_eq!(in_use(&game), vanilla, "nothing on");
    h.ok(&["enable", "skyrim", "C"]);
    h.ok(&["enable", "skyrim", "A"]);
    assert_eq!(read(shared.clone()), "C", "A comes before C");
    h.ok(&["order", "skyrim", "A", "1"]);
    let second = in_use(&game);
    assert_eq!(read(shared.clone()), "A");
    for _ in 0..2 {
        h.ok(&["profiles", "skyrim", "use", "default"]);
        assert_eq!(in_use(&game), first);
        h.ok(&["profiles", "skyrim", "use", "Clean"]);
        assert_eq!(in_use(&game), second);
    }

    // The copies under the one in use are in their order too.
    h.ok(&["profiles", "skyrim", "use", "Default"]);
    h.ok(&["disable", "skyrim", "B"]);
    assert_eq!(read(shared.clone()), "C");

    // An update keeps its place in the profiles, whatever the archive is called.
    let z = h.zip("C v2.zip", &[("textures/shared.dds", "C2"), ("textures/C.dds", "C2")]);
    h.ok(&["install", "--replace", "skyrim", z.to_str().unwrap()]);
    h.ok(&["profiles", "skyrim", "use", "Clean"]);
    assert_eq!(read(game.join("Data/textures/C.dds")), "C2");
    assert_eq!(read(shared.clone()), "A");

    // A removed mod leaves every profile.
    assert!(h.ok(&["remove", "skyrim", "A"]).contains("profiles: Default"));
    h.ok(&["profiles", "skyrim", "rename", "Default", "Main"]);
    h.ok(&["profiles", "skyrim", "use", "main"]);
    assert!(!game.join("Data/textures/A.dds").exists());
    assert!(!h.run(&["profiles", "skyrim", "new", "CLEAN"]).0, "the name is taken");
    assert!(h.ok(&["profiles", "skyrim", "delete", "Main"]).contains("in use: Clean"));
    assert!(!h.run(&["profiles", "skyrim", "delete", "Clean"]).0, "the last one stays");
    h.ok(&["restore", "skyrim"]);
    assert_eq!(tree(&game), vanilla);
}

/// The search turns mods off and on, and leaves the folder as it was.
#[test]
fn the_mod_that_breaks_the_game_is_found() {
    let h = Home::new("hunt");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm", "Data/textures/shared.dds"]);
    let names = ["A", "B", "C", "D", "E", "F"];
    for m in names {
        let z = h.zip(&format!("{m}.zip"), &[("textures/shared.dds", m), (&format!("textures/{m}.dds"), m)]);
        h.ok(&["install", "--replace", "skyrim", z.to_str().unwrap()]);
    }
    h.ok(&["prefer", "skyrim", "B", "F"]);
    h.ok(&["disable", "skyrim", "E"]);
    let before = in_use(&game);
    let on = |m: &str| game.join(format!("Data/textures/{m}.dds")).exists();
    for bad in names.iter().filter(|m| **m != "E") {
        let mut text = h.ok(&["hunt", "skyrim"]);
        for _ in 0..6 {
            if !text.contains("Suspects") {
                break;
            }
            assert!(!on("E"), "one that was off stays off");
            text = h.ok(&["hunt", "skyrim", if on(bad) { "yes" } else { "no" }]);
        }
        assert!(text.contains(&format!("goes away without {bad}.")), "{bad}: {text}");
        assert_eq!(in_use(&game), before);
    }
    // Stopping halfway, with a mod installed and another removed meanwhile.
    h.ok(&["hunt", "skyrim"]);
    assert!(!h.run(&["hunt", "skyrim", "maybe"]).0);
    let z = h.zip("New.zip", &[("textures/New.dds", "New")]);
    h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    h.ok(&["remove", "skyrim", "C"]);
    h.ok(&["hunt", "skyrim", "stop"]);
    assert!(on("New") && on("A") && on("B") && on("D") && on("F") && !on("C") && !on("E"));
    assert!(!h.run(&["hunt", "skyrim", "yes"]).0, "nothing to answer");

    // In another profile the list of the first one still goes back.
    h.ok(&["hunt", "skyrim"]);
    h.ok(&["profiles", "skyrim", "new", "--empty", "Clean"]);
    assert!(!h.run(&["hunt", "skyrim", "yes"]).0);
    h.ok(&["hunt", "skyrim", "stop"]);
    assert!(!on("A"));
    h.ok(&["profiles", "skyrim", "use", "Default"]);
    assert!(on("New") && on("A") && on("B") && on("D") && on("F"));
}

/// A library goes off only with the mods that need it.
#[test]
fn the_search_knows_what_mods_need() {
    let h = Home::new("huntsmapi");
    let game = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "StardewValley"]);
    for (n, deps) in [("Lib", ""), ("Uses", r#"{"UniqueID":"x.Lib"}"#), ("Other", ""), ("More", "")] {
        fs::create_dir_all(game.join("Mods").join(n)).unwrap();
        fs::write(game.join("Mods").join(n).join("manifest.json"), format!(r#"{{"Name":"{n}","UniqueID":"x.{n}","Version":"1.0.0","Dependencies":[{deps}]}}"#)).unwrap();
    }
    let on = |m: &str| game.join("Mods").join(m).exists();
    assert!(h.ok(&["disable", "stardew", "Lib"]).contains("stop working: Uses"));
    h.ok(&["enable", "stardew", "Lib"]);
    assert!(!h.ok(&["disable", "stardew", "Uses"]).contains("Lib"));
    h.ok(&["enable", "stardew", "Uses"]);
    for bad in ["Lib", "Uses", "Other", "More"] {
        let mut text = h.ok(&["hunt", "stardew"]);
        while text.contains("Suspects") {
            assert!(on("Lib") || !on("Uses"), "{text}");
            text = h.ok(&["hunt", "stardew", if on(bad) { "yes" } else { "no" }]);
        }
        assert!(text.contains(&format!("goes away without {bad}.")), "{bad}: {text}");
        assert!(["Lib", "Uses", "Other", "More"].iter().all(|m| on(m)));
    }
}

#[test]
fn a_profile_change_that_fails_changes_nothing() {
    let h = Home::new("profiles-undo");
    let game = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll"]);
    for m in ["A", "B", "C"] {
        fs::create_dir_all(game.join("Mods").join(m)).unwrap();
        fs::write(game.join("Mods").join(m).join("manifest.json"), format!(r#"{{"Name":"{m}","UniqueID":"x.{m}"}}"#)).unwrap();
    }
    let all = tree(&game);
    h.ok(&["profiles", "stardew", "new", "--empty", "None"]);
    assert!(!game.join("Mods/A").exists() && game.join(".linmods-disabled/Mods/C").is_dir());
    h.ok(&["profiles", "stardew", "use", "Default"]);
    assert_eq!(tree(&game), all);

    // Something with C's name is already where it would go.
    fs::create_dir_all(game.join(".linmods-disabled/Mods/C")).unwrap();
    fs::write(game.join(".linmods-disabled/Mods/C/x"), "").unwrap();
    let before = tree(&game);
    let out = h.run(&["profiles", "stardew", "use", "None"]);
    assert!(!out.0);
    assert_eq!(tree(&game), before);
    assert!(h.ok(&["profiles", "stardew"]).contains("* Default"));
}

#[test]
fn profiles_keep_the_plugin_order() {
    let h = Home::new("profiles-plugins");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe"]);
    fs::create_dir_all(game.join("Data")).unwrap();
    fs::write(game.join("Data/Skyrim.esm"), plugin(true, &[])).unwrap();
    let local = prefix(&h, 489830).join("drive_c/users/steamuser/AppData/Local/Skyrim Special Edition");
    fs::create_dir_all(&local).unwrap();
    let list = || read(local.join("Plugins.txt")).replace('\r', "");
    for (m, master) in [("A", false), ("B", false), ("C", false)] {
        let z = h.zip(&format!("{m}.zip"), &[(&format!("{m}.esp"), &plugin(master, &["Skyrim.esm"]))]);
        h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    }
    h.ok(&["plugins", "skyrim", "off", "B.esp"]);
    assert_eq!(list(), "*A.esp\nB.esp\n*C.esp\n");

    h.ok(&["profiles", "skyrim", "new", "Other"]);
    assert_eq!(list(), "*A.esp\nB.esp\n*C.esp\n", "a copy changes nothing");
    // A comes back last, B is on, and D is only here.
    for a in [["disable", "skyrim", "A"], ["enable", "skyrim", "A"]] {
        h.ok(&a);
    }
    h.ok(&["plugins", "skyrim", "on", "B.esp"]);
    let z = h.zip("D.zip", &[("D.esm", &plugin(true, &[])), ("D.esp", &plugin(false, &["D.esm"]))]);
    h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    let other = list();
    assert_eq!(other, "*D.esm\n*B.esp\n*C.esp\n*A.esp\n*D.esp\n");
    for _ in 0..2 {
        h.ok(&["profiles", "skyrim", "use", "Default"]);
        assert_eq!(list(), "*A.esp\nB.esp\n*C.esp\n");
        h.ok(&["profiles", "skyrim", "use", "Other"]);
        assert_eq!(list(), other);
    }

    // An update brought plugins the other profile doesn't know: on, and in valid places.
    let z = h.zip("A.zip", &[("A.esp", &plugin(false, &["Skyrim.esm"])), ("A2.esm", &plugin(true, &[])), ("A3.esp", &plugin(false, &["A2.esm"]))]);
    h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    h.ok(&["profiles", "skyrim", "use", "Default"]);
    assert_eq!(list(), "*A2.esm\n*A.esp\nB.esp\n*C.esp\n*A3.esp\n");
}

#[test]
fn the_report_has_the_game_and_no_personal_paths() {
    let h = Home::new("diagnose");
    h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "Mods/"]);
    let zip = h.zip("Cool Mod.zip", &[("CoolMod/manifest.json", r#"{"Name":"Cool Mod","Version":"1.2.0"}"#)]);
    h.ok(&["install", "413150", zip.to_str().unwrap()]);
    let log = h.0.join(".local/state/linmods/linmods.log");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(&log, format!("1 opened {}/x\n", h.0.display())).unwrap();
    let out = h.ok(&["diagnose", "stardew"]);
    assert!(out.contains("Stardew Valley (413150") && out.contains("[x] Cool Mod 1.2.0") && out.contains("opened ~/x"), "{out}");
    assert!(!out.contains(h.0.to_str().unwrap()), "{out}");
}

#[test]
fn another_version_leaves_nothing_of_the_old_one() {
    let h = Home::new("clean");
    let g = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let other = h.zip("Other.zip", &[("textures/shared.dds", "other")]);
    let v1 = h.zip("Mod-5-1-0.zip", &[("textures/a.dds", "1"), ("textures/shared.dds", "mod"), ("textures/old/x.dds", "1"), ("SKSE/Plugins/mod.ini", "mine")]);
    let v2 = h.zip("Mod-5-2-0.zip", &[("textures/a.dds", "2")]);
    h.ok(&["install", "489830", other.to_str().unwrap()]);
    h.ok(&["install", "--replace", "489830", v1.to_str().unwrap()]);
    h.ok(&["install", "--clean", "489830", v2.to_str().unwrap()]);
    let read = |p: &str| fs::read_to_string(g.join("Data").join(p)).unwrap_or_default();
    assert_eq!((read("textures/a.dds"), read("textures/shared.dds"), read("SKSE/Plugins/mod.ini")), ("2".into(), "other".into(), "mine".into()));
    assert!(!g.join("Data/textures/old").exists() && !g.join(".linmods-replaced").exists());
    // A loose BepInEx mod has a folder of its own.
    let g = h.game(3527290, "PEAK", &["BepInEx/core/BepInEx.dll", "BepInEx/plugins/"]);
    let v1 = h.zip("Cool-7-1-0.zip", &[("Cool.dll", "1"), ("CoolOld.dll", "1")]);
    let v2 = h.zip("Cool-7-2-0.zip", &[("Cool.dll", "2")]);
    h.ok(&["install", "3527290", v1.to_str().unwrap()]);
    fs::write(g.join("BepInEx/plugins/Cool/settings.json"), "mine").unwrap();
    h.ok(&["install", "--clean", "3527290", v2.to_str().unwrap()]);
    let dir = g.join("BepInEx/plugins/Cool");
    assert!(dir.join("settings.json").exists() && !dir.join("CoolOld.dll").exists());
    assert_eq!(fs::read_to_string(dir.join("Cool.dll")).unwrap(), "2");
}

#[test]
fn lists_the_versions_of_a_package() {
    let h = Home::new("versions");
    let g = h.game(3527290, "PEAK", &["BepInEx/core/BepInEx.dll", "BepInEx/plugins/"]);
    let dir = g.join("BepInEx/plugins/Owner-Cool_Mod");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("manifest.json"), r#"{"name":"Cool_Mod","version_number":"1.1.0","dependencies":[]}"#).unwrap();
    let cache = h.0.join(".cache/linmods/thunderstore");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("schema.json"), r#"{"games":{"peak":{"distributions":[{"platform":"steam","identifier":"3527290"}]}}}"#).unwrap();
    let page = r#"[{"owner":"Owner","name":"Cool_Mod","categories":[],"versions":[{"version_number":"1.2.0","date_created":"2026-02-01"},{"version_number":"1.1.0","date_created":"2026-01-01"}]}]"#;
    fs::write(cache.join("peak-packages.json"), page).unwrap();
    let out = h.ok(&["versions", "peak", "Owner-Cool_Mod"]);
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(lines, ["1.2.0", "* 1.1.0"], "{out}");
}

/// What changed is asked to each site, and a mod can stay in its version.
#[test]
fn news_of_a_mod_and_keeping_its_version() {
    let h = Home::new("news");
    let g = h.game(3527290, "PEAK", &["BepInEx/core/BepInEx.dll", "BepInEx/plugins/"]);
    let dir = g.join("BepInEx/plugins/Owner-Cool_Mod");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("manifest.json"), r#"{"name":"Cool_Mod","version_number":"1.1.0","dependencies":[]}"#).unwrap();
    let at = |p: &str, t: &str| (format!("/api/experimental/package/Owner/Cool_Mod/{p}"), t.as_bytes().to_vec());
    let latest = r#"{"latest":{"namespace":"Owner","name":"Cool_Mod","version_number":"1.2.0","download_url":"https://thunderstore.io/x","dependencies":[]}}"#;
    let (ok, out) = online(&h, vec![at("", latest), at("1.2.0/changelog/", r###"{"markdown":"## 1.2.0\n- Faster\n\n## 1.1.0\n- Old"}"###)], &["news", "peak", "Owner-Cool_Mod"]);
    assert_eq!((ok, out.trim()), (true, "1.2.0\n• Faster"));

    let sv = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "StardewValley"]);
    fs::create_dir_all(sv.join("Mods/Cool")).unwrap();
    fs::write(sv.join("Mods/Cool/manifest.json"), r#"{"Name":"Cool","UniqueID":"x.Cool","Version":"1.0.0","UpdateKeys":["Nexus:77"]}"#).unwrap();
    let page = r#"{"data":{"legacyModsByDomain":{"nodes":[{"modId":77,"gameId":1303,"version":"2.0.0","game":{"domainName":"stardewvalley"}}]}}}"#;
    let updates = || online(&h, vec![("/graphql".into(), page.into())], &["updates", "stardew"]).1;
    assert!(updates().contains("1.0.0 → 2.0.0"), "{}", updates());
    h.ok(&["keep", "stardew", "Cool", "on"]);
    assert!(!updates().contains("2.0.0"));
    h.ok(&["keep", "stardew", "Cool", "off"]);
    assert!(updates().contains("2.0.0"));
    // The mark goes away with the mod.
    h.ok(&["keep", "stardew", "Cool", "on"]);
    h.ok(&["remove", "stardew", "Cool"]);
    assert!(h.records(413150)["labels"].is_null());
}

/// The entry in the applications menu goes to its profile and opens the game.
#[test]
fn a_game_opens_with_a_profile() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("play");
    let g = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "StardewValley", "Mods/"]);
    for m in ["A", "B"] {
        fs::create_dir_all(g.join("Mods").join(m)).unwrap();
        fs::write(g.join("Mods").join(m).join("manifest.json"), format!(r#"{{"Name":"{m}","UniqueID":"x.{m}","Version":"1.0","UpdateKeys":["Nexus:7"]}}"#)).unwrap();
    }
    let text = h.ok(&["mods", "stardew", "--text"]);
    assert!(text.starts_with("Stardew Valley (Default, 2 mods)\nA 1.0 https://www.nexusmods.com/stardewvalley/mods/7\n"), "{text}");
    // In the place of Steam: a "game" that is open for a moment.
    fs::create_dir_all(h.0.join("bin")).unwrap();
    let opener = h.0.join("bin/xdg-open");
    fs::write(&opener, format!("#!/bin/sh\necho \"$1\" >> {0}/opened\ncp \"$(command -v sleep)\" '{1}/game-sleep'\nexec '{1}/game-sleep' 1\n", h.0.display(), g.display())).unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();

    h.ok(&["profiles", "stardew", "new", "100% \"mine\""]);
    h.ok(&["disable", "stardew", "B"]);
    h.ok(&["profiles", "stardew", "menu", "on"]);
    let entries = || -> Vec<String> {
        let dir = fs::read_dir(h.0.join(".local/share/applications")).into_iter().flatten().flatten();
        dir.filter(|e| e.file_name().to_string_lossy().starts_with("linmods-4")).map(|e| fs::read_to_string(e.path()).unwrap()).collect()
    };
    let e = entries().remove(0);
    assert!(e.contains("Name=Stardew Valley (100% \"mine\")\n") && e.contains(r#" play 413150 "100%% \\"mine\\"""#), "{e}");
    h.ok(&["profiles", "stardew", "use", "default"]);
    assert!(g.join("Mods/B").exists());
    h.ok(&["play", "stardew", "100% \"mine\""]);
    assert!(!g.join("Mods/B").exists());
    assert_eq!(read(h.0.join("opened")), "steam://rungameid/413150\n");
    // Without a name: the one in use. The entry follows the name, and goes with the profile.
    h.ok(&["play", "stardew"]);
    assert!(!g.join("Mods/B").exists());
    h.ok(&["profiles", "stardew", "rename", "100% \"mine\"", "Vanilla+"]);
    assert!(entries().len() == 1 && entries()[0].contains("\"Vanilla+\""), "{:?}", entries());
    h.ok(&["profiles", "stardew", "delete", "Vanilla+"]);
    assert!(entries().is_empty());
    h.ok(&["profiles", "stardew", "menu", "on"]);
    assert!(entries()[0].contains("(Default)") && entries()[0].contains("play 413150 \"\"\n"));
    h.ok(&["play", "stardew", ""]);
}

/// SMAPI's installer, downloaded as a mod of the Nexus, installs SMAPI.
#[test]
fn smapi_as_a_download_of_the_nexus() {
    let h = Home::new("smapi-nexus");
    let g = h.game(413150, "Stardew Valley", &["StardewValley", "Stardew Valley.deps.json", "Stardew Valley.dll"]);
    let files = ["unix-launcher.sh", "StardewModdingAPI", "StardewModdingAPI.dll", "smapi-internal/config.json", "Mods/SaveBackup/manifest.json"];
    let data = fs::read(h.zip("install.dat.zip", &files.map(|f| (f, "smapi")))).unwrap();
    let archive = h.0.join("SMAPI 4.5.2-2400-4-5-2-1700000000.zip");
    let mut z = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    z.start_file("SMAPI 4.5.2 installer/internal/linux/install.dat", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(&data).unwrap();
    z.finish().unwrap();
    let out = h.ok(&["install", "stardew", archive.to_str().unwrap()]);
    assert!(out.contains("SMAPI") && g.join("StardewModdingAPI").is_file(), "{out}");
    let recs = h.records(413150);
    assert!(recs["loader"]["name"].as_str().unwrap().starts_with("SMAPI 4.5.2") && recs["mods"].as_array().is_none_or(|m| m.is_empty()), "{recs}");
}

/// One file off: the one it had replaced comes back, and it stays off through an update,
/// a pause of the mod and the file being asked for again.
#[test]
fn single_files_can_be_turned_off() {
    let h = Home::new("files");
    let g = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    fs::create_dir_all(g.join("Data/textures")).unwrap();
    fs::write(g.join("Data/textures/x.dds"), "game").unwrap();
    let read = |p: &str| fs::read_to_string(g.join("Data").join(p)).unwrap_or_default();
    let a = h.zip("A.zip", &[("textures/x.dds", "A"), ("textures/a.dds", "A")]);
    let b = h.zip("B.zip", &[("textures/x.dds", "B"), ("textures/b.dds", "B")]);
    h.ok(&["install", "489830", a.to_str().unwrap()]);
    h.ok(&["install", "--replace", "489830", b.to_str().unwrap()]);
    let x = "Data/textures/x.dds";
    h.ok(&["files", "489830", "B", "off", x]);
    assert_eq!(read("textures/x.dds"), "A");
    assert!(h.ok(&["files", "489830", "B"]).contains(&format!("off  {x}")));
    let b2 = h.zip("B.zip", &[("textures/x.dds", "B2"), ("textures/b.dds", "B2")]);
    h.ok(&["install", "489830", b2.to_str().unwrap()]);
    assert_eq!((read("textures/x.dds"), read("textures/b.dds")), ("A".into(), "B2".into()));
    for cmd in ["disable", "enable"] {
        h.ok(&[cmd, "489830", "B"]);
        assert_eq!(read("textures/x.dds"), "A");
    }
    h.ok(&["files", "489830", "A", "off", x]);
    assert_eq!(read("textures/x.dds"), "game");
    h.ok(&["files", "489830", "B", "on", x]);
    assert_eq!(read("textures/x.dds"), "B2");
    h.ok(&["files", "489830", "A", "on", x]);
    assert_eq!(read("textures/x.dds"), "A");
    h.ok(&["files", "489830", "A", "off", x]);
    assert!(!h.run(&["files", "489830", "A", "off", "../x"]).0);
    h.ok(&["restore", "489830"]);
    assert_eq!(read("textures/x.dds"), "game");
    assert!(!g.join(".linmods-replaced").exists() && !g.join(".linmods-disabled").exists() && !g.join("Data/textures/a.dds").exists());

    // A mod that is a folder: the file inside stays off when a new version replaces the folder.
    let g = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "Mods/"]);
    let z = |v: &str| h.zip("Cool.zip", &[("Cool/manifest.json", &format!(r#"{{"Name":"Cool","Version":"{v}"}}"#)), ("Cool/extra.dll", v)]);
    h.ok(&["install", "413150", z("1").to_str().unwrap()]);
    h.ok(&["files", "413150", "Cool", "off", "Mods/Cool/extra.dll"]);
    h.ok(&["install", "413150", z("2").to_str().unwrap()]);
    assert!(!g.join("Mods/Cool/extra.dll").exists());
    h.ok(&["files", "413150", "Cool", "on", "Mods/Cool/extra.dll"]);
    assert_eq!(fs::read_to_string(g.join("Mods/Cool/extra.dll")).unwrap(), "2");
    h.ok(&["files", "413150", "Cool", "off", "Mods/Cool/extra.dll"]);
    h.ok(&["remove", "413150", "Cool"]);
    assert!(!g.join(".linmods-replaced").exists());
}

/// The first mod of the list wins: when it is moved, turned on again or updated.
#[test]
fn the_order_says_which_mod_wins() {
    let h = Home::new("order");
    let g = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let read = |p: &str| fs::read_to_string(g.join("Data/textures").join(p)).unwrap_or_default();
    let z = |n: &str, v: &str| h.zip(&format!("{n}.zip"), &[("textures/x.dds", v), (&format!("textures/{n}.dds"), v)]);
    for n in ["A", "B", "C"] {
        h.ok(&["install", "--replace", "489830", z(n, n).to_str().unwrap()]);
    }
    assert_eq!(h.ok(&["order", "489830"]).split_whitespace().collect::<String>(), "1C2B3A");
    h.ok(&["order", "489830", "A", "1"]);
    assert_eq!((h.ok(&["order", "489830"]).split_whitespace().collect::<String>(), read("x.dds")), ("1A2C3B".into(), "A".into()));
    h.ok(&["disable", "489830", "A"]);
    assert_eq!(read("x.dds"), "C");
    h.ok(&["disable", "489830", "B"]);
    h.ok(&["enable", "489830", "B"]);
    assert_eq!(read("x.dds"), "C", "a mod that is on again took the place of one above it");
    h.ok(&["install", "489830", z("B", "B2").to_str().unwrap()]);
    assert_eq!((h.ok(&["order", "489830"]).split_whitespace().collect::<String>(), read("x.dds"), read("B.dds")), ("1A2C3B".into(), "C".into(), "B2".into()));
    h.ok(&["enable", "489830", "A"]);
    assert_eq!(read("x.dds"), "A");
    // Each profile has its own order.
    h.ok(&["profiles", "489830", "new", "Other"]);
    h.ok(&["order", "489830", "A", "3"]);
    assert_eq!(read("x.dds"), "C");
    h.ok(&["profiles", "489830", "use", "Default"]);
    assert_eq!((h.ok(&["order", "489830"]).split_whitespace().collect::<String>(), read("x.dds")), ("1A2C3B".into(), "A".into()));
    h.ok(&["restore", "489830"]);
    assert!(!g.join("Data/textures").exists() && !g.join(".linmods-replaced").exists());
}

#[test]
fn a_profile_can_have_its_own_settings_and_saves() {
    let h = Home::new("own");
    let g = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let docs = prefix(&h, 489830).join("drive_c/users/steamuser/Documents/My Games/Skyrim Special Edition");
    fs::create_dir_all(docs.join("Saves")).unwrap();
    let (save, ini) = (docs.join("Saves/1.ess"), docs.join("Skyrim.ini"));
    fs::write(&save, "main").unwrap();
    fs::write(&ini, "main").unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    fs::File::options().write(true).open(&save).unwrap().set_modified(old).unwrap();

    h.ok(&["profiles", "skyrim", "new", "Hard"]);
    h.ok(&["profiles", "skyrim", "own", "saves", "on"]);
    h.ok(&["profiles", "skyrim", "own", "settings", "on"]);
    assert_eq!((read(save.clone()), read(ini.clone())), ("main".into(), "main".into()));
    fs::write(&save, "hard").unwrap();
    fs::write(docs.join("Saves/2.ess"), "hard 2").unwrap();
    fs::write(&ini, "hard").unwrap();
    h.ok(&["profiles", "skyrim", "use", "Default"]);
    assert_eq!((read(save.clone()), read(ini.clone()), docs.join("Saves/2.ess").exists()), ("main".into(), "main".into(), false));
    assert_eq!(fs::metadata(&save).unwrap().modified().unwrap(), old, "the date of the save changed");
    h.ok(&["profiles", "skyrim", "use", "Hard"]);
    assert_eq!((read(save.clone()), read(ini.clone()), docs.join("Saves/2.ess").exists()), ("hard".into(), "hard".into(), true));
    // The mods of another profile come without its settings and saves.
    for m in ["A", "B"] {
        let z = h.zip(&format!("{m}.zip"), &[(&format!("textures/{m}.dds"), m)]);
        h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    }
    let there = |m: &str| g.join(format!("Data/textures/{m}.dds")).exists();
    h.ok(&["disable", "skyrim", "A"]);
    h.ok(&["profiles", "skyrim", "use", "Default"]);
    assert!(!there("A") && !there("B"));
    h.ok(&["enable", "skyrim", "A"]);
    h.ok(&["profiles", "skyrim", "use", "Hard"]);
    h.ok(&["profiles", "skyrim", "merge", "Default"]);
    assert!(there("A") && there("B") && h.ok(&["profiles", "skyrim"]).starts_with("* Hard\n  Default\n"));
    assert_eq!((read(save.clone()), read(ini.clone())), ("hard".into(), "hard".into()));
    assert!(!h.run(&["profiles", "skyrim", "merge", "Hard"]).0);
    // A new profile starts with the shared ones; deleting it changes nobody's.
    h.ok(&["profiles", "skyrim", "new", "Third"]);
    assert_eq!(read(save.clone()), "main");
    h.ok(&["profiles", "skyrim", "delete", "Third"]);
    h.ok(&["profiles", "skyrim", "use", "Hard"]);
    assert_eq!(read(save.clone()), "hard");
    h.ok(&["profiles", "skyrim", "own", "settings", "off"]);
    assert_eq!((read(save.clone()), read(ini.clone())), ("hard".into(), "main".into()));
    h.ok(&["restore", "skyrim"]);
    assert_eq!((read(save), read(ini), g.join(".linmods-profiles").exists()), ("main".into(), "main".into(), false));

    // SMAPI mods keep their settings in their folders, also when they are off.
    let g = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "Mods/"]);
    let z = h.zip("Cool.zip", &[("Cool/manifest.json", r#"{"Name":"Cool","Version":"1"}"#)]);
    h.ok(&["install", "stardew", z.to_str().unwrap()]);
    let config = g.join("Mods/Cool/config.json");
    fs::write(&config, "1").unwrap();
    h.ok(&["profiles", "stardew", "new", "Two"]);
    h.ok(&["profiles", "stardew", "own", "settings", "on"]);
    fs::write(&config, "2").unwrap();
    h.ok(&["disable", "stardew", "Cool"]);
    h.ok(&["profiles", "stardew", "use", "Default"]);
    assert_eq!(read(config.clone()), "1");
    h.ok(&["profiles", "stardew", "use", "Two"]);
    assert_eq!(read(g.join(".linmods-disabled/Mods/Cool/config.json")), "2");
    h.ok(&["enable", "stardew", "Cool"]);
    assert_eq!(read(config), "2");
}

/// A profile file goes to a new profile: the mods that are there are turned on, the settings
/// in the file are only for it.
#[test]
fn a_list_goes_to_a_new_profile() {
    let h = Home::new("list");
    let g = peak(&h);
    for m in ["Cool", "Other"] {
        fs::create_dir_all(g.join(format!("BepInEx/plugins/Owner-{m}"))).unwrap();
        fs::write(g.join(format!("BepInEx/plugins/Owner-{m}/{m}.dll")), m).unwrap();
    }
    let rec = |m: &str| format!(r#"{{"name":"{m}","files":["BepInEx/plugins/Owner-{m}"],"archive":"","thunderstore":{{"namespace":"Owner","name":"{m}","version":"1.0.0"}},"installed_at":1}}"#);
    let data = h.0.join(".local/share/linmods");
    fs::create_dir_all(&data).unwrap();
    fs::write(data.join("3527290.json"), format!(r#"{{"mods":[{},{}]}}"#, rec("Cool"), rec("Other"))).unwrap();
    let cfg = g.join("BepInEx/config/cool.cfg");
    fs::write(&cfg, "mine").unwrap();
    let list = "profileName: Friends\nmods:\n  - name: Owner-Cool\n    version:\n      major: 1\n      minor: 0\n      patch: 0\n    enabled: true\n";
    let z = h.zip("Friends.r2z", &[("export.r2x", list), ("config/cool.cfg", "theirs")]);
    h.ok(&["profile", "peak", z.to_str().unwrap(), "--new"]);
    assert!(h.ok(&["profiles", "peak"]).starts_with("* Friends\n"));
    assert_eq!((g.join("BepInEx/plugins/Owner-Cool").exists(), g.join("BepInEx/plugins/Owner-Other").exists(), read(cfg.clone())), (true, false, "theirs".into()));
    h.ok(&["profiles", "peak", "use", "Default"]);
    assert_eq!((g.join("BepInEx/plugins/Owner-Other").exists(), read(cfg)), (true, "mine".into()));
    h.ok(&["profile", "peak", z.to_str().unwrap(), "--new"]);
    assert!(h.ok(&["profiles", "peak"]).starts_with("* Friends 2\n"));

    // What this profile shares is the same list, with its settings.
    let out = h.0.join("mine.r2z");
    h.ok(&["share", "peak", out.to_str().unwrap()]);
    h.ok(&["profiles", "peak", "use", "Default"]);
    h.ok(&["profile", "peak", out.to_str().unwrap(), "--new"]);
    assert!(h.ok(&["profiles", "peak"]).starts_with("* Friends 2 2\n"));
    assert_eq!((g.join("BepInEx/plugins/Owner-Other").exists(), read(g.join("BepInEx/config/cool.cfg"))), (false, "theirs".into()));
    let s = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    assert!(!h.run(&["profile", "skyrim", out.to_str().unwrap()]).0, "a list of another game");
    drop(s);
}

/// A .pak of Baldur's Gate 3 with a meta.lsx, in the format of version 18.
fn pak(folder: &str, uuid: &str) -> Vec<u8> {
    let meta = format!(
        "<?xml version=\"1.0\"?><save><region id=\"Config\"><node id=\"root\"><children><node id=\"ModuleInfo\"><attribute id=\"Folder\" type=\"LSString\" value=\"{folder}\"/><attribute id=\"Name\" type=\"LSString\" value=\"{folder}\"/><attribute id=\"UUID\" type=\"FixedString\" value=\"{uuid}\"/></node></children></node></region></save>"
    );
    let packed = lz4_flex::block::compress(meta.as_bytes());
    let mut entry = format!("Mods/{folder}/meta.lsx").into_bytes();
    entry.resize(256, 0);
    entry.extend(40u32.to_le_bytes());
    entry.extend([0, 0, 0, 2]);
    entry.extend((packed.len() as u32).to_le_bytes());
    entry.extend((meta.len() as u32).to_le_bytes());
    let list = lz4_flex::block::compress(&entry);
    let mut out = b"LSPK".to_vec();
    out.extend(18u32.to_le_bytes());
    out.extend((40 + packed.len() as u64).to_le_bytes());
    out.extend((list.len() as u32 + 8).to_le_bytes());
    out.resize(40, 0);
    out.extend(packed);
    out.extend(1u32.to_le_bytes());
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(list);
    out
}

/// The .pak goes to the Windows user's folder and to the game's list, and leaves both.
#[test]
fn baldurs_gate_3_mods_go_in_the_games_list() {
    let h = Home::new("bg3");
    let g = h.game(1086940, "Baldurs Gate 3", &["bin/bg3.exe", "Data/Gustav.pak"]);
    let zip = |name: &str, uuid: &str| {
        let p = h.0.join(format!("{name}.zip"));
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        for (f, d) in [(format!("{name}.pak"), pak(name, uuid)), ("info.json".into(), b"{}".to_vec())] {
            z.start_file(f, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&d).unwrap();
        }
        z.finish().unwrap();
        p.to_str().unwrap().to_string()
    };
    let (a, b) = (zip("Alpha", "11111111-1111-1111-1111-111111111111"), zip("Beta", "22222222-2222-2222-2222-222222222222"));
    let (ok, out) = h.run(&["install", "1086940", &a]);
    assert!(!ok && out.contains("open Baldurs Gate 3 once"), "{out}");

    let user = prefix(&h, 1086940).join("drive_c/users/steamuser/AppData/Local/Larian Studios/Baldur's Gate 3");
    let list = user.join("PlayerProfiles/Public/modsettings.lsx");
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    let vanilla = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<save>\n    <region id=\"ModuleSettings\">\n        <node id=\"root\">\n            <children>\n                <node id=\"Mods\">\n                    <children>\n                        <node id=\"ModuleShortDesc\">\n                            <attribute id=\"Name\" type=\"LSString\" value=\"GustavX\"/>\n                            <attribute id=\"UUID\" type=\"guid\" value=\"cb555efe-2d9e-131f-8195-a89329d218ea\"/>\n                        </node>\n                    </children>\n                </node>\n            </children>\n        </node>\n    </region>\n</save>\n";
    fs::write(&list, vanilla).unwrap();
    h.ok(&["install", "1086940", &a]);
    h.ok(&["install", "1086940", &b]);
    assert!(user.join("Mods/Alpha.pak").is_file() && !user.join("Mods/info.json").exists());
    let at = |name: &str| read(list.clone()).find(&format!("value=\"{name}\""));
    assert!(at("GustavX") < at("Alpha") && at("Alpha") < at("Beta"));
    // The first of the list is the last one the game loads.
    h.ok(&["order", "1086940", "Beta", "2"]);
    assert!(at("GustavX") < at("Beta") && at("Beta") < at("Alpha"));
    h.ok(&["disable", "1086940", "Beta"]);
    assert!(at("Beta").is_none() && at("Alpha").is_some() && !user.join("Mods/Beta.pak").exists());
    h.ok(&["enable", "1086940", "Beta"]);
    assert!(at("Beta").is_some());
    h.ok(&["restore", "1086940"]);
    assert_eq!(read(list), vanilla);
    assert!(!g.join(".linmods-user").exists() && !user.join("Mods/Alpha.pak").exists());
}

/// Elden Ring: each kind of mod goes to the folder of what loads it.
#[test]
fn elden_ring_mods_go_beside_their_loader() {
    let h = Home::new("elden");
    let g = h.game(1245620, "ELDEN RING", &["Game/eldenring.exe", "Game/start_protected_game.exe", "Game/regulation.bin"]);
    let put = |name: &str, files: &[(&str, &str)]| {
        let z = h.zip(name, files);
        h.ok(&["install", "1245620", z.to_str().unwrap()]);
    };
    put("Loader.zip", &[("dinput8.dll", "l"), ("mod_loader_config.ini", "c"), ("mods/readme.txt", "r")]);
    put("Fps.zip", &[("Fps/Fps.dll", "d"), ("Fps/Fps/config.ini", "c")]);
    put("Armor.zip", &[("Armor 1.2/parts/a.partsbnd.dcx", "p"), ("Armor 1.2/regulation.bin", "mod")]);
    for f in ["dinput8.dll", "mod_loader_config.ini", "mods/Fps.dll", "mods/Fps/config.ini", "mod/parts/a.partsbnd.dcx", "mod/regulation.bin"] {
        assert!(g.join("Game").join(f).is_file(), "{f}");
    }
    assert_eq!(read(g.join("Game/regulation.bin")), "", "the game's own file stays");
    let out = h.ok(&["diagnose", "1245620"]);
    assert!(out.contains("exec \"${@/%start_protected_game.exe/eldenring.exe}\""), "{out}");
}

/// RE Engine: loose files over the game folder, and an archive with two versions asks which.
#[test]
fn an_archive_with_several_versions_asks() {
    let h = Home::new("re4");
    let g = h.game(2050650, "RESIDENT EVIL 4  BIOHAZARD RE4", &["re4.exe"]);
    let z = h.zip("REFramework.zip", &[("dinput8.dll", "x"), ("reframework/autorun/a.lua", "a")]);
    h.ok(&["install", "2050650", z.to_str().unwrap()]);
    assert!(g.join("dinput8.dll").is_file() && g.join("reframework/autorun/a.lua").is_file());
    let file = "natives/STM/a.tex";
    let ini = "name=Long hair\ndescription=Down to here\nscreenshot=a.jpg\n";
    let z = h.zip("Hair.zip", &[(&format!("Short/{file}"), "short"), ("Long/modinfo.ini", ini), (&format!("Long/{file}"), "long")]);
    // The command line takes the first one unless told otherwise.
    let out = h.ok(&["install", "2050650", z.to_str().unwrap()]);
    assert!(out.contains("What to install=Long hair"), "{out}");
    assert_eq!(read(g.join(file)), "long");
    h.ok(&["install", "--option", "What to install=Short", "2050650", z.to_str().unwrap()]);
    assert_eq!(read(g.join(file)), "short");
    assert!(!g.join("modinfo.ini").exists());
}

/// Red Dead Redemption 2: the parts of one archive go to different places, what is missing for
/// them is said, and versions of the same file ask.
#[test]
fn red_dead_mods_go_by_their_kind() {
    let h = Home::new("rdr2");
    let g = h.game(1174180, "Red Dead Redemption 2", &["RDR2.exe", "x64/a.rpf"]);
    let put = |name: &str, files: &[(&str, &str)]| {
        let z = h.zip(name, files);
        h.ok(&["install", "1174180", z.to_str().unwrap()])
    };
    put("Camp.zip", &[("Camp/Camp.asi", "a"), ("Camp/Camp.ini", "i"), ("Camp/lml/stream/girl.ymt", "y"), ("Camp/readme.txt", "r")]);
    let out = put("Brawl.zip", &[("Brawl/install.xml", "<x/>"), ("Brawl/a.meta", "a"), ("Hard (Optional)/a.meta", "b")]);
    assert!(out.contains("Hard (Optional)"), "{out}");
    for f in ["Camp.asi", "Camp.ini", "lml/stream/girl.ymt", "lml/Brawl/install.xml", "lml/Brawl/a.meta"] {
        assert!(g.join(f).is_file(), "{f}");
    }
    assert!(!g.join("readme.txt").exists());
    let missing = h.ok(&["mods", "1174180"]);
    assert!(missing.contains("ScriptHookRDR2 is missing") && missing.contains("Lenny's Mod Loader is missing"), "{missing}");
    put("Hook.zip", &[("Hook/ScriptHookRDR2.dll", "h"), ("Hook/dinput8.dll", "d"), ("Hook/sdk/a.lib", "l")]);
    put("Loader.zip", &[("ModLoader/vfs.asi", "v"), ("ModLoader/ModManager.Core.dll", "m")]);
    assert!(g.join("ScriptHookRDR2.dll").is_file() && g.join("vfs.asi").is_file() && !g.join("sdk").exists());
    assert!(!h.ok(&["mods", "1174180"]).contains("missing"));

    let z = h.zip("Damage.zip", &[("Light/P.asi", "light"), ("Light/P.ini", "l"), ("Heavy/P.asi", "heavy"), ("Heavy/P.ini", "h")]);
    let out = h.ok(&["install", "--option", "What to install=Heavy", "1174180", z.to_str().unwrap()]);
    assert_eq!((read(g.join("P.asi")).as_str(), read(g.join("P.ini")).as_str()), ("heavy", "h"), "{out}");

    let z = h.zip("Save.zip", &[("640DD797/SRDR30000", "s")]);
    let (ok, out) = h.run(&["install", "1174180", z.to_str().unwrap()]);
    assert!(!ok && out.contains("saved game"), "{out}");
    let z = h.zip("Pack.zip", &[("Pack/a.rar", "r"), ("Pack/b.rar", "r")]);
    let (ok, out) = h.run(&["install", "1174180", z.to_str().unwrap()]);
    assert!(!ok && out.contains("other archives"), "{out}");

    h.ok(&["remove", "1174180", "Camp"]);
    assert!(!g.join("Camp.asi").exists() && !g.join("lml/stream").exists() && g.join("lml/Brawl/a.meta").is_file());
}

/// The saves are copied when the mods change, only if they changed too, and can come back.
#[test]
fn the_saves_are_copied_when_the_mods_change() {
    let h = Home::new("save-copies");
    let g = h.game(413150, "Stardew Valley", &["StardewModdingAPI.dll", "Mods/"]);
    let saves = h.0.join(".config/StardewValley/Saves");
    let put = |text: &str| {
        fs::create_dir_all(saves.join("Farm_1")).unwrap();
        fs::write(saves.join("Farm_1/Farm_1"), text).unwrap();
    };
    let count = || h.ok(&["saves", "413150"]).lines().count();
    let copy = |n: u32| read(h.0.join(format!(".local/share/linmods/save-copies/413150/{n}/home/.config/StardewValley/Saves/Farm_1/Farm_1")));
    let mods: Vec<PathBuf> = ["A", "B"].iter().map(|n| h.zip(&format!("{n}.zip"), &[(&format!("{n}/manifest.json"), &format!(r#"{{"Name":"{n}","Version":"1.0","UniqueID":"x.{n}"}}"#))])).collect();
    h.ok(&["install", "413150", mods[0].to_str().unwrap()]);
    assert_eq!(count(), 0, "there are no saves yet");
    put("one");
    h.ok(&["install", "413150", mods[1].to_str().unwrap()]);
    assert_eq!((count(), copy(1).as_str()), (1, "one"));
    h.ok(&["disable", "413150", "A"]);
    h.ok(&["enable", "413150", "A"]);
    assert_eq!(count(), 1, "the saves are the same");
    put("two!");
    h.ok(&["enable", "413150", "A"]);
    assert_eq!(count(), 1, "the mods are the same");
    h.ok(&["disable", "413150", "A"]);
    assert_eq!((count(), copy(2).as_str()), (2, "two!"));
    put("three");
    fs::write(saves.join("later"), "x").unwrap();
    h.ok(&["saves", "413150", "use", "1"]);
    assert_eq!((read(saves.join("Farm_1/Farm_1")).as_str(), saves.join("later").exists()), ("one", false));
    assert_eq!((count(), copy(3).as_str()), (3, "three"), "the saves of before were copied");
    // Copies of the user don't make room for the automatic ones, and the last 5 stay.
    for i in 0..7 {
        put(&"x".repeat(i + 10));
        h.ok(&["saves", "413150", "copy"]);
    }
    assert_eq!(count(), 3 + 5);
    assert!(h.ok(&["saves", "413150", "copy"]).contains("same as"));
    let (ok, _) = h.run(&["saves", "413150", "use", "4"]);
    assert!(!ok, "it is gone");
    h.ok(&["restore", "413150"]);
    assert_eq!(count(), 8);
    assert!(g.join("Mods").is_dir());
}

/// Games that the app has no definition of: the list of save places says where to look.
#[test]
fn saves_of_games_of_the_list() {
    let h = Home::new("save-list");
    // "w game/b1/Saved/SaveGames/*/*.sav" and "w game/b1/Saved/SaveGamesBackup".
    let g = h.game(2358720, "BlackMythWukong", &["b1/Content/Paks/a.pak", "b1/Binaries/Win64/b1.exe"]);
    prefix(&h, 2358720);
    let user = g.join("B1/saved/SaveGames/765");
    fs::rename(g.join("b1"), g.join("B1")).unwrap();
    fs::create_dir_all(&user).unwrap();
    fs::write(user.join("One.sav"), "one").unwrap();
    fs::write(user.join("notes.txt"), "mine").unwrap();
    h.ok(&["saves", "2358720", "copy"]);
    let copy = h.0.join(".local/share/linmods/save-copies/2358720/1/game/B1/saved/SaveGames/765");
    assert!(copy.join("One.sav").is_file() && !copy.join("notes.txt").exists());
    fs::write(user.join("One.sav"), "changed").unwrap();
    fs::write(user.join("Two.sav"), "two").unwrap();
    h.ok(&["saves", "2358720", "use", "1"]);
    assert_eq!((read(user.join("One.sav")).as_str(), user.join("Two.sav").exists(), read(user.join("notes.txt")).as_str()), ("one", false, "mine"));
    // The one of before was copied, and has both.
    h.ok(&["saves", "2358720", "use", "2"]);
    assert_eq!((read(user.join("One.sav")).as_str(), read(user.join("Two.sav")).as_str()), ("changed", "two"));
    // A copy from a version of the app that knew fewer places doesn't touch the others.
    let index = h.0.join(".local/share/linmods/save-copies/2358720/index.json");
    let text = read(index.clone()).replace("\"b1/", "\"x/").replace("game/b1/Saved/SaveGames/*/*.sav", "somewhere else");
    fs::write(&index, text).unwrap();
    fs::write(user.join("Two.sav"), "kept").unwrap();
    h.ok(&["saves", "2358720", "use", "1"]);
    assert_eq!(read(user.join("Two.sav")), "kept");
    // A profile with its own.
    h.ok(&["profiles", "2358720", "new", "Other"]);
    h.ok(&["profiles", "2358720", "use", "Other"]);
    h.ok(&["profiles", "2358720", "own", "saves", "on"]);
    fs::write(user.join("One.sav"), "other").unwrap();
    fs::remove_file(user.join("Two.sav")).unwrap();
    h.ok(&["profiles", "2358720", "use", "Default"]);
    assert_eq!(read(user.join("Two.sav")), "kept");
    assert_ne!(read(user.join("One.sav")), "other");
    h.ok(&["profiles", "2358720", "use", "Other"]);
    assert_eq!((read(user.join("One.sav")).as_str(), user.join("Two.sav").exists()), ("other", false));
}

/// Steam writes the game's files over the ones of the mods, when it checks the game and when it updates it.
#[test]
fn files_that_steam_took_back_are_noticed() {
    let h = Home::new("health");
    let g = h.game(1174180, "Red Dead Redemption 2", &["RDR2.exe"]);
    let manifest = h.steamapps().join("appmanifest_1174180.acf");
    let build = |n: u32| {
        let t = read(manifest.clone());
        let t = t.lines().filter(|l| !l.contains("buildid") && *l != "}").collect::<Vec<_>>().join("\n");
        fs::write(&manifest, format!("{t}\n\t\"buildid\"\t\t\"{n}\"\n}}\n")).unwrap();
    };
    let steam_writes = |f: &str, text: &str| {
        fs::write(g.join(f), text).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        fs::File::options().write(true).open(g.join(f)).unwrap().set_modified(later).unwrap();
    };
    build(1);
    fs::write(g.join("x64.asi"), "the game's 1").unwrap();
    let z = h.zip("Fix.zip", &[("x64.asi", "the mod's"), ("other.asi", "o"), ("other.ini", "i")]);
    h.ok(&["install", "1174180", z.to_str().unwrap()]);
    let kept = || g.join(h.records(1174180)["originals"]["x64.asi"].as_str().unwrap());
    let check = || h.ok(&["problems", "1174180"]);
    assert!(check().contains("all there"));
    // "Verify integrity": the same file as before.
    steam_writes("x64.asi", "the game's 1");
    assert!(check().contains("own copy of x64.asi"), "{}", check());
    h.ok(&["install", "1174180", z.to_str().unwrap()]);
    assert_eq!((read(g.join("x64.asi")).as_str(), read(kept()).as_str()), ("the mod's", "the game's 1"));
    assert!(check().contains("all there"));
    // An update: the file that comes back when the mod goes away is the new one.
    build(2);
    steam_writes("x64.asi", "the game's 2");
    let out = check();
    assert!(out.contains("was updated") && out.contains("own copy of x64.asi"), "{out}");
    assert_eq!(read(kept()), "the game's 2");
    h.ok(&["install", "1174180", z.to_str().unwrap()]);
    // Another update that leaves the file alone.
    build(3);
    assert!(check().contains("was updated"));
    assert_eq!((read(g.join("x64.asi")).as_str(), read(kept()).as_str()), ("the mod's", "the game's 2"));
    fs::remove_file(g.join("other.asi")).unwrap();
    fs::remove_file(g.join("other.ini")).unwrap();
    let out = check();
    assert!(out.contains("The file other.asi is gone") && !out.contains("x64.asi"), "{out}");
    h.ok(&["remove", "1174180", "Fix"]);
    assert_eq!(read(g.join("x64.asi")), "the game's 2");
}

/// The order of the app reaches the lists that these games read.
#[test]
fn the_order_goes_to_the_games_own_list() {
    let h = Home::new("folders");
    let w = h.game(292030, "The Witcher 3", &["bin/x64/witcher3.exe", "content/content0/a.bundle"]);
    let docs = prefix(&h, 292030).join("drive_c/users/steamuser/Documents/The Witcher 3");
    let list = docs.join("mods.settings");
    for n in ["One", "Two", "Three"] {
        let z = h.zip(&format!("{n}.zip"), &[(&format!("mod{n}/content/a.bundle"), n)]);
        h.ok(&["install", "292030", z.to_str().unwrap()]);
        // The game wasn't opened yet.
        assert!(!docs.exists());
    }
    fs::create_dir_all(&docs).unwrap();
    let before = "[modthree]\r\nEnabled=false\r\n\r\n";
    fs::write(&list, before).unwrap();
    // The mods of the list from the first to the last that wins.
    let order = || {
        let t = read(list.clone()).to_lowercase();
        let n = |m: &str| t.split(&format!("[mod{m}]")).nth(1).and_then(|s| s.split('[').next()?.split("priority=").nth(1)?.lines().next()?.parse::<u32>().ok());
        let mut v: Vec<(u32, &str)> = ["one", "two", "three"].into_iter().filter_map(|m| Some((n(m)?, m))).collect();
        v.sort();
        v.into_iter().map(|(_, m)| m).collect::<Vec<_>>().join(" ")
    };
    h.ok(&["order", "292030", "One", "1"]);
    assert_eq!(order(), "one three two");
    assert!(read(list.clone()).contains("Enabled=false"), "the game turned it off, not the app");
    assert!(h.ok(&["problems", "292030"]).contains("Three: It is off"));
    h.ok(&["disable", "292030", "One"]);
    assert_eq!(order(), "three two");
    h.ok(&["enable", "292030", "One"]);
    assert_eq!(order(), "one three two");
    h.ok(&["restore", "292030"]);
    assert_eq!(read(list), before);
    assert_eq!(fs::read_dir(w.join("Mods")).unwrap().count(), 0);

    let k = h.game(379430, "KingdomComeDeliverance", &["Bin/Win64/KingdomCome.exe", "Data/a.pak"]);
    let list = k.join("Mods/mod_order.txt");
    for n in ["alpha", "beta"] {
        let z = h.zip(&format!("{n}.zip"), &[(&format!("{n}/mod.manifest"), "m"), (&format!("{n}/Data/{n}.pak"), n)]);
        h.ok(&["install", "379430", z.to_str().unwrap()]);
    }
    assert!(!list.exists(), "the game's own order is the same");
    h.ok(&["order", "379430", "alpha", "1"]);
    assert_eq!(read(list.clone()), "beta\nalpha");
    // A mod put there by hand isn't left out.
    fs::create_dir_all(k.join("Mods/byhand")).unwrap();
    h.ok(&["disable", "379430", "beta"]);
    assert!(!list.exists());
    h.ok(&["enable", "379430", "beta"]);
    assert_eq!(read(list.clone()), "byhand\nbeta\nalpha");
    h.ok(&["restore", "379430"]);
    assert!(!list.exists() && k.join("Mods/byhand").is_dir());

    let r = h.game(1174180, "Red Dead Redemption 2", &["RDR2.exe", "x64/a.rpf"]);
    let list = r.join("lml/mods.xml");
    for n in ["One", "Two", "Three"] {
        let z = h.zip(&format!("{n}.zip"), &[(&format!("{n}/install.xml"), "<EasyInstall/>"), (&format!("{n}/stream/a.ytd"), n)]);
        h.ok(&["install", "1174180", z.to_str().unwrap()]);
    }
    let order = || read(list.clone()).split("<LoadOrder>").nth(1).unwrap().split("<Mod>").skip(1).map(|m| m.split('<').next().unwrap().to_string()).collect::<Vec<_>>().join(" ");
    // The loader uses the last one.
    assert_eq!(order(), "One Two Three");
    h.ok(&["order", "1174180", "One", "1"]);
    assert_eq!(order(), "Two Three One");
    h.ok(&["disable", "1174180", "Three"]);
    assert_eq!(order(), "Two One");
    h.ok(&["enable", "1174180", "Three"]);
    assert_eq!(order().split(' ').count(), 3);
    h.ok(&["restore", "1174180"]);
    assert!(!list.exists());
}

/// Two mods that change the same script of the game, and one with the changes of both.
#[test]
fn witcher_scripts_are_joined() {
    let h = Home::new("witcher-join");
    let w = h.game(292030, "The Witcher 3", &["bin/x64/witcher3.exe", "content/content0/a.bundle"]);
    let game = w.join("content/content0/scripts/game/Map.ws");
    fs::create_dir_all(game.parent().unwrap()).unwrap();
    let base = "class Map\r\n{\r\n\tfunction Show()\r\n\t{\r\n\t\tHide( 1 );\r\n\t}\r\n\r\n\tfunction Hide( a : int )\r\n\t{\r\n\t\tShow();\r\n\t}\r\n}\r\n";
    fs::write(&game, base).unwrap();
    let docs = prefix(&h, 292030).join("drive_c/users/steamuser/Documents/The Witcher 3");
    fs::create_dir_all(&docs).unwrap();
    let install = |n: &str, from: &str, to: &str| {
        let z = h.zip(&format!("{n}.zip"), &[(&format!("mod{n}/content/scripts/game/map.ws"), &base.replace(from, to))]);
        h.ok(&["install", "292030", z.to_str().unwrap()])
    };
    install("One", "Hide( 1 )", "Hide( 2 )");
    let ours = w.join("Mods/mod0000_LinMods/content/scripts/game/Map.ws");
    assert!(!ours.exists());
    let out = install("Two", "\t\tShow();", "\t\tHide( 3 );");
    assert!(!out.contains("same script"), "{out}");
    let text = read(ours.clone());
    assert!(text.contains("Hide( 2 )") && text.contains("Hide( 3 )") && !text.contains("Hide( 1 )"), "{text}");
    assert_eq!(h.ok(&["scripts", "292030"]).trim(), "Map.ws: Two, One");
    let first = |t: &str| t.split("[mod0000_LinMods]").nth(1).is_some_and(|s| s.split('[').next().unwrap().contains("Priority=1\r"));
    assert!(first(&read(docs.join("mods.settings"))), "{}", read(docs.join("mods.settings")));
    // The third changes the same line as the first: it stays out, and the app says so.
    let out = install("Three", "Hide( 1 )", "Hide( 9 )");
    assert!(read(ours.clone()).contains("Hide( 9 )") && !read(ours.clone()).contains("Hide( 2 )"), "the newest is on top");
    assert!(!out.contains("same script"), "{out}");
    assert!(h.ok(&["problems", "292030"]).contains("One: "));
    h.ok(&["order", "292030", "One", "1"]);
    assert!(read(ours.clone()).contains("Hide( 2 )"));
    h.ok(&["disable", "292030", "Three"]);
    assert_eq!(h.ok(&["scripts", "292030"]).trim(), "Map.ws: One, Two");
    // An update of the game reaches the joined script the next time that something looks.
    fs::write(&game, format!("// new\r\n{base}")).unwrap();
    h.ok(&["scripts", "292030", "join"]);
    // What calls what nobody has isn't joined.
    install("Four", "\t\tHide( 1 );\r\n", "\t\tHide( 1 );\r\n\t\tGone();\r\n");
    assert!(!read(ours.clone()).contains("Gone"));
    // The game didn't take the joined one, as it writes that.
    let text = read(docs.join("mods.settings")).replace("[mod0000_LinMods]\r\nEnabled=1", "[mod0000_linmods]\r\nEnabled=false\r\n\r\n[mod0000_LinMods]").replace("[modTwo]\r\nEnabled=1", "[modTwo]\r\nEnabled=0");
    fs::write(docs.join("mods.settings"), text).unwrap();
    let out = h.ok(&["problems", "292030"]);
    assert!(out.contains("Joined scripts: It is off") && out.contains("Two: It is off"), "{out}");
    h.ok(&["disable", "292030", "Two"]);
    h.ok(&["enable", "292030", "Two"]);
    assert!(!h.ok(&["problems", "292030"]).contains("It is off"), "{}", read(docs.join("mods.settings")));
    h.ok(&["scripts", "292030", "apart"]);
    assert!(!w.join("Mods/mod0000_LinMods").exists() && !read(docs.join("mods.settings")).contains("LinMods"));
    h.ok(&["scripts", "292030", "join"]);
    assert!(ours.exists());
    h.ok(&["restore", "292030"]);
    assert!(!w.join("Mods/mod0000_LinMods").exists() && !docs.join("mods.settings").exists());
}

/// Ways of packing a mod seen on the Nexus that used to end in the wrong place, or in none.
#[test]
fn witcher_scripts_of_another_version() {
    let h = Home::new("witcher-scripts");
    let w = h.game(292030, "The Witcher 3", &["bin/x64/witcher3.exe", "content/content0/a.bundle"]);
    let scripts = w.join("content/content0/scripts/game");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(scripts.join("map.ws"), "class Map { function Show() { NewName(); } function NewName() {} }").unwrap();
    let old = h.zip("Old Map-1-1-0-1.zip", &[("modOldMap/content/scripts/game/map.ws", "class Map { function Show() { OldName(); } function NewName() {} }")]);
    let out = h.ok(&["install", "292030", old.to_str().unwrap()]);
    assert!(out.contains("won't work") && out.contains("OldName"), "{out}");
    let good = h.zip("Good Map-2-1-0-1.zip", &[("modGoodMap/Content/Scripts/game/Map.ws", "class Map { function Show() { NewName(); } function NewName() { Show(); } }")]);
    let out = h.ok(&["install", "292030", good.to_str().unwrap()]);
    assert!(out.contains("same script") && out.contains("Old Map"), "{out}");
    let out = h.ok(&["problems", "292030"]);
    assert!(out.contains("Old Map: ") && out.contains("Good Map: "), "{out}");
    // A mod that is off is out of the game's sight.
    h.ok(&["disable", "292030", "Old Map"]);
    let out = h.ok(&["problems", "292030"]);
    assert!(out.contains("match the game's"), "{out}");
}

#[test]
fn mods_packed_in_odd_ways_find_their_place() {
    let h = Home::new("odd");
    let w = h.game(292030, "The Witcher 3", &["bin/x64/witcher3.exe", "content/content0/a.bundle"]);
    let z = h.zip("HUD.zip", &[
        ("modHUD/content/scripts/a.ws", "a"), ("modHUD/bin/config/r4game/user_config_matrix/pc/hud.xml", "x"),
        ("__MACOSX/modHUD/content/scripts/._a.ws", "junk"), ("modHUD/content/.DS_Store", "junk"),
    ]);
    h.ok(&["install", "292030", z.to_str().unwrap()]);
    assert!(w.join("Mods/modHUD/content/scripts/a.ws").is_file() && w.join("bin/config/r4game/user_config_matrix/pc/hud.xml").is_file());
    assert!(!w.join("content/scripts").exists() && !w.join("Mods/modHUD/content/.DS_Store").exists());
    let z = h.zip("Merger.zip", &[("WitcherScriptMerger.exe", "m"), ("Tools/bin/x64/wcc_lite.exe", "w")]);
    let (ok, out) = h.run(&["install", "292030", z.to_str().unwrap()]);
    assert!(!ok && out.contains("is a program, not a mod"), "{out}");

    let e = h.game(1245620, "ELDEN RING", &["Game/eldenring.exe"]);
    let z = h.zip("Coop.zip", &[("ersc_launcher.exe", "l"), ("SeamlessCoop/ersc.dll", "d")]);
    h.ok(&["install", "1245620", z.to_str().unwrap()]);
    assert!(e.join("Game/ersc_launcher.exe").is_file() && e.join("Game/SeamlessCoop/ersc.dll").is_file());
    let z = h.zip("Starter.zip", &[("ER0000.sl2", "s")]);
    let (ok, out) = h.run(&["install", "1245620", z.to_str().unwrap()]);
    assert!(!ok && out.contains("saved game"), "{out}");
    let z = h.zip("Fps.zip", &[("Fps.dll", "f")]);
    h.ok(&["install", "1245620", z.to_str().unwrap()]);
    assert!(h.ok(&["mods", "1245620"]).contains("me3 is missing"));
    let n = h.game(2622380, "ELDEN RING NIGHTREIGN", &["Game/nightreign.exe"]);
    let z = h.zip("Fun.zip", &[("Fun_v31/mods/FIA/chr/c1.anibnd.dcx", "c"), ("Fun_v31/mods/FIA/regulation.bin", "r"), ("Fun_v31/mods/Fps/config.ini", "i"), ("Fun_v31/mods/Fps.dll", "d")]);
    h.ok(&["install", "2622380", z.to_str().unwrap()]);
    assert!(["mod/chr/c1.anibnd.dcx", "mod/regulation.bin", "mods/Fps/config.ini", "mods/Fps.dll"].iter().all(|f| n.join("Game").join(f).is_file()));

    let f = h.game(22380, "Fallout New Vegas", &["FalloutNV.exe", "Data/FalloutNV.esm"]);
    let inner = h.zip("inner.zip", &[("textures/a.dds", "t")]);
    let outer = h.0.join("Twice.zip");
    let mut out = zip::ZipWriter::new(fs::File::create(&outer).unwrap());
    for (name, bytes) in [("Readme.txt", b"r".to_vec()), ("Twice.zip", fs::read(&inner).unwrap())] {
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut out, &bytes).unwrap();
    }
    out.finish().unwrap();
    h.ok(&["install", "22380", outer.to_str().unwrap()]);
    assert!(f.join("Data/textures/a.dds").is_file());
    let z = h.zip("Rifle.zip", &[("Core/meshes/a.kf", "core"), ("Slow/meshes/a.kf", "slow")]);
    h.ok(&["install", "--option", "What to install=Slow", "22380", z.to_str().unwrap()]);
    assert_eq!(read(f.join("Data/meshes/a.kf")), "slow");
}

/// Games where each mod is a folder: found by the file that marks it, or named by the app.
#[test]
fn mods_that_are_folders_stay_whole() {
    let h = Home::new("folders");
    let b = h.game(261550, "Bannerlord", &["bin/Win64_Shipping_Client/Bannerlord.exe", "Modules/Native/SubModule.xml"]);
    let z = h.zip("Garrisons.zip", &[("Garrisons/SubModule.xml", "x"), ("Garrisons/bin/Win64_Shipping_Client/G.dll", "d"), ("Garrisons/GUI/a.xml", "g")]);
    h.ok(&["install", "261550", z.to_str().unwrap()]);
    assert!(b.join("Modules/Garrisons/bin/Win64_Shipping_Client/G.dll").is_file() && !b.join("GUI").exists());

    let d = h.game(251570, "7 Days To Die", &["7DaysToDie.exe"]);
    let z = h.zip("Hud.zip", &[("Hud/ModInfo.xml", "m"), ("Hud/.Colors/Red/ModInfo.xml", "r")]);
    h.ok(&["install", "251570", z.to_str().unwrap()]);
    assert!(d.join("Mods/Hud/.Colors/Red/ModInfo.xml").is_file() && !d.join("Mods/Red").exists());
    let z = h.zip("Bag.zip", &[("Small/Bag/ModInfo.XML", "small"), ("Big/Bag/ModInfo.XML", "big")]);
    h.ok(&["install", "--option", "What to install=Small/Bag", "251570", z.to_str().unwrap()]);
    assert_eq!(read(d.join("Mods/Bag/ModInfo.XML")), "small");

    let n = h.game(275850, "No Man's Sky", &["Binaries/NMS.exe"]);
    let z = h.zip("Clouds.zip", &[("Notes.txt", "n"), ("TEXTURES/a.dds", "t")]);
    h.ok(&["install", "275850", z.to_str().unwrap()]);
    assert!(n.join("GAMEDATA/MODS/Clouds/TEXTURES/a.dds").is_file());
}

/// Dragon Age: Origins reads loose files from the user's folder, and add-ins from a list there.
#[test]
fn dragon_age_add_ins_go_to_its_list() {
    let h = Home::new("dao");
    h.game(47810, "Dragon Age Ultimate Edition", &["bin_ship/daorigins.exe"]);
    let user = prefix(&h, 47810).join("drive_c/users/steamuser/Documents/BioWare/Dragon Age");
    fs::create_dir_all(user.join("Settings")).unwrap();
    let before = "<?xml version=\"1.0\"?>\n<AddInsList>\n  <AddInItem UID=\"dlc\" Enabled=\"1\"/>\n</AddInsList>\n";
    fs::write(user.join("Settings/AddIns.xml"), before).unwrap();
    let manifest = "<Manifest Type=\"AddIn\"><AddInsList><AddInItem UID=\"DOG\" Enabled=\"0\"><Title DefaultText=\"Dog\"/></AddInItem></AddInsList></Manifest>";
    let inner = h.zip("dog.dazip", &[("Manifest.xml", manifest), ("Contents/addins/DOG/core/data/dog.erf", "e"), ("Contents/packages/core/data/p.erf", "p")]);
    let outer = h.0.join("Two parts.zip");
    let mut out = zip::ZipWriter::new(fs::File::create(&outer).unwrap());
    for (name, bytes) in [("dog.dazip", fs::read(&inner).unwrap()), ("Hair/hair.msh", b"h".to_vec())] {
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut out, &bytes).unwrap();
    }
    out.finish().unwrap();
    h.ok(&["install", "47810", outer.to_str().unwrap()]);
    let list = || read(user.join("Settings/AddIns.xml"));
    assert!(user.join("addins/DOG/core/data/dog.erf").is_file() && user.join("packages/core/data/p.erf").is_file() && user.join("packages/core/override/hair.msh").is_file());
    assert!(list().contains("UID=\"dlc\"") && list().contains("Enabled=\"1\" State=\"2\" UID=\"DOG\""), "{}", list());
    h.ok(&["disable", "47810", "Two parts"]);
    assert!(!list().contains("DOG") && !user.join("addins/DOG/core/data/dog.erf").exists());
    h.ok(&["enable", "47810", "Two parts"]);
    assert!(list().contains("DOG"));
    h.ok(&["remove", "47810", "Two parts"]);
    assert_eq!(list(), before);
}

/// Morrowind keeps the list of plugins in Morrowind.ini, in its own folder.
#[test]
fn morrowind_plugins_go_to_its_ini() {
    let h = Home::new("morrowind");
    let g = h.game(22320, "Morrowind", &["Morrowind.exe"]);
    let plugin = |name: &str| {
        let mut b = b"TES3".to_vec();
        b.extend((308u32).to_le_bytes());
        b.extend([0; 8]);
        b.extend(b"HEDR");
        b.extend((300u32).to_le_bytes());
        b.extend((1.3f32).to_le_bytes());
        b.extend((u32::from(name.ends_with(".esm"))).to_le_bytes());
        b.extend([0; 292]);
        b
    };
    fs::create_dir_all(g.join("Data Files")).unwrap();
    fs::write(g.join("Data Files/Morrowind.esm"), plugin("Morrowind.esm")).unwrap();
    fs::write(g.join("Morrowind.ini"), "[General]\r\nA=1\r\n\r\n[Game Files]\r\nGameFile0=Morrowind.esm\r\n").unwrap();
    let z = h.0.join("House.zip");
    let mut out = zip::ZipWriter::new(fs::File::create(&z).unwrap());
    for (name, bytes) in [("00 Core/House.esp", plugin("House.esp")), ("00 Core/House.toml", b"t".to_vec()), ("01 Green/Textures/a.dds", b"g".to_vec())] {
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut out, &bytes).unwrap();
    }
    out.finish().unwrap();
    h.ok(&["install", "--option", "What to install=00 Core", "22320", z.to_str().unwrap()]);
    assert!(g.join("Data Files/House.esp").is_file() && g.join("Data Files/House.toml").is_file() && !g.join("Data Files/Textures").exists());
    let ini = read(g.join("Morrowind.ini"));
    assert!(ini.starts_with("[General]\r\nA=1") && ini.contains("Morrowind.esm") && ini.contains("House.esp"), "{ini}");
    h.ok(&["remove", "22320", "House"]);
    assert!(!read(g.join("Morrowind.ini")).contains("House.esp"));
}

/// Unreal: plugins are folders, and .pak files in several folders are a choice.
#[test]
fn unreal_plugins_and_versions_of_paks() {
    let h = Home::new("uplugin");
    let g = h.game(2909400, "Rebirth", &["End/Content/Paks/a.pak"]);
    let z = h.zip("Suit.zip", &[("Suit/Suit.uplugin", "u"), ("Suit/Content/Paks/WindowsNoEditor/s.pak", "s")]);
    h.ok(&["install", "2909400", z.to_str().unwrap()]);
    assert!(g.join("End/Mods/Suit/Content/Paks/WindowsNoEditor/s.pak").is_file());
    let z = h.zip("Dress.zip", &[("Red/red.pak", "r"), ("Red/red.utoc", "r"), ("Blue/blue.pak", "b")]);
    h.ok(&["install", "--option", "What to install=Red", "2909400", z.to_str().unwrap()]);
    let mods = g.join("End/Content/Paks/~mods");
    assert!(mods.join("red.pak").is_file() && mods.join("red.utoc").is_file() && !mods.join("blue.pak").exists());
}

/// The RE Engine reads a .pak only under the next free number of its own patches.
#[test]
fn re_engine_paks_get_the_next_numbers() {
    let h = Home::new("repak");
    let g = h.game(2050650, "RESIDENT EVIL 4", &["re4.exe", "re_chunk_000.pak"]);
    fs::write(g.join("re_chunk_000.pak.patch_001.pak"), "game").unwrap();
    for name in ["One", "Two"] {
        let z = h.zip(&format!("{name}.zip"), &[("modinfo.ini", "name=x"), (&format!("{name}.pak"), name)]);
        h.ok(&["install", "2050650", z.to_str().unwrap()]);
    }
    let patch = |n: u32| g.join(format!("re_chunk_000.pak.patch_{n:03}.pak"));
    assert_eq!((read(patch(1)), read(patch(2)), read(patch(3))), ("game".into(), "One".into(), "Two".into()));
    // No number may be missing.
    h.ok(&["disable", "2050650", "One"]);
    assert!(read(patch(2)) == "Two" && fs::symlink_metadata(patch(3)).is_err());
    // An update of the game takes the number.
    fs::remove_file(patch(2)).unwrap();
    fs::write(patch(2), "update").unwrap();
    h.ok(&["enable", "2050650", "One"]);
    assert_eq!((read(patch(2)), read(patch(4))), ("update".into(), "Two".into()));
    h.ok(&["remove", "2050650", "One"]);
    h.ok(&["remove", "2050650", "Two"]);
    assert!(read(patch(2)) == "update" && fs::symlink_metadata(patch(3)).is_err());
}

#[test]
fn rimworld_mods_are_folders() {
    let h = Home::new("rimworld");
    let g = h.game(294100, "RimWorld", &["RimWorldLinux", "Mods/Place mods here.txt"]);
    let z = h.zip("Cool-12-1-0.zip", &[("CoolMod/About/About.xml", "<a/>"), ("CoolMod/1.6/Assemblies/a.dll", "x")]);
    h.ok(&["install", "294100", z.to_str().unwrap()]);
    let z = h.zip("Flat Mod.zip", &[("About/About.xml", "<a/>"), ("Defs/a.xml", "x")]);
    h.ok(&["install", "294100", z.to_str().unwrap()]);
    assert!(g.join("Mods/CoolMod/1.6/Assemblies/a.dll").is_file() && g.join("Mods/FlatMod/Defs/a.xml").is_file());
}

#[test]
fn the_sims_4_mods_go_to_documents() {
    let h = Home::new("sims");
    let g = h.game(1222670, "The Sims 4", &["Game/Bin/TS4_x64.exe"]);
    let docs = prefix(&h, 1222670).join("drive_c/users/steamuser/Documents/Electronic Arts/The Sims 4");
    fs::create_dir_all(docs.join("Mods")).unwrap();
    fs::write(docs.join("Mods/Resource.cfg"), "game").unwrap();
    let z = h.zip("Cool.zip", &[("Cool/a.package", "p"), ("Cool/a.ts4script", "s"), ("Cool/house.trayitem", "t")]);
    h.ok(&["install", "1222670", z.to_str().unwrap()]);
    assert!(docs.join("Mods/a.package").is_file() && docs.join("Mods/a.ts4script").is_file() && docs.join("Tray/house.trayitem").is_file());
    h.ok(&["restore", "1222670"]);
    assert!(!docs.join("Mods/a.package").exists() && docs.join("Mods/Resource.cfg").is_file() && !g.join(".linmods-user").is_symlink());
}

/// Unreal Engine: the folders come from the game itself, known or added by the user.
#[test]
fn unreal_games_find_their_folders() {
    let h = Home::new("unreal");
    let known = h.game(1623730, "Palworld", &["Palworld.exe", "Engine/Content/", "Pal/Content/Paks/Pal.pak", "Pal/Binaries/Win64/Pal.exe"]);
    let other = h.game(999, "Some Game", &["Some.exe", "Some/Content/Paks/Some.pak", "Some/Binaries/Win64/Some.exe"]);
    assert!(!h.ok(&["games"]).contains("Some Game"));
    h.ok(&["add", "some game"]);
    assert!(h.ok(&["games"]).contains("Some Game"));
    for (id, g, p) in [("1623730", known, "Pal"), ("999", other, "Some")] {
        let put = |name: &str, files: &[(&str, &str)]| {
            let z = h.zip(name, files);
            h.ok(&["install", id, z.to_str().unwrap()]);
        };
        put("Paks.zip", &[("Red/red_P.pak", "x"), ("Red/red_P.ucas", "x"), ("Red/red_P.utoc", "x")]);
        put("UE4SS.zip", &[("dwmapi.dll", "x"), ("ue4ss/UE4SS.dll", "x"), ("ue4ss/Mods/Keybinds/Scripts/main.lua", "x")]);
        put("Lua.zip", &[("Fly/Scripts/main.lua", "x"), ("Fly/enabled.txt", "")]);
        put("Logic.zip", &[("LogicMods/map.pak", "x")]);
        for f in ["Content/Paks/~mods/red_P.utoc", "Binaries/Win64/dwmapi.dll", "Binaries/Win64/ue4ss/Mods/Fly/Scripts/main.lua", "Content/Paks/LogicMods/map.pak"] {
            assert!(g.join(p).join(f).is_file(), "{p}/{f}");
        }
    }
    assert!(!h.run(&["add", "nothing"]).0);
}

/// Settings of an Unreal game go to the prefix, even before the game writes its own, and what was there comes back.
#[test]
fn unreal_settings_go_to_the_prefix() {
    let h = Home::new("unrealini");
    let g = h.game(999, "Some Game", &["Some/Content/Paks/pakchunk0-WindowsNoEditor.pak", "Some/Binaries/Win64/Some.exe"]);
    h.ok(&["add", "some game"]);
    let z = h.zip("Boost.zip", &[("Engine.ini", "fast")]);
    let (ok, out) = h.run(&["install", "999", z.to_str().unwrap()]);
    assert!(!ok && out.contains("open Some Game once"), "{out}");
    let user = prefix(&h, 999).join("drive_c/users/steamuser");
    fs::create_dir_all(&user).unwrap();
    h.ok(&["install", "999", z.to_str().unwrap()]);
    let ini = user.join("AppData/Local/Some/Saved/Config/WindowsNoEditor/Engine.ini");
    assert_eq!(read(ini.clone()), "fast");
    h.ok(&["disable", "999", "Boost"]);
    assert!(!ini.exists());
    h.ok(&["enable", "999", "Boost"]);
    assert_eq!(read(ini.clone()), "fast");
    h.ok(&["remove", "999", "Boost"]);
    assert!(!ini.exists());
    // Together with a .pak, and over the player's own.
    fs::create_dir_all(ini.parent().unwrap()).unwrap();
    fs::write(&ini, "mine").unwrap();
    let z = h.zip("Both.zip", &[("b_P.pak", "p"), ("Engine.ini", "both")]);
    h.ok(&["install", "999", z.to_str().unwrap()]);
    assert!(read(ini.clone()) == "both" && g.join("Some/Content/Paks/~mods/b_P.pak").is_file());
    h.ok(&["remove", "999", "Both"]);
    assert_eq!(read(ini.clone()), "mine");
    // Two of them are versions to choose from.
    let z = h.zip("Two.zip", &[("Low/Engine.ini", "low"), ("High/Engine.ini", "high")]);
    h.ok(&["install", "--option", "What to install=High", "999", z.to_str().unwrap()]);
    assert_eq!(read(ini.clone()), "high");
}

/// A 64-bit Windows program that loads these DLLs, with only what the app reads of it.
fn program(dlls: &[&str]) -> Vec<u8> {
    let mut b = vec![0; 0x200];
    let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    put(60, &64u32.to_le_bytes());
    put(64, b"PE\0\0");
    put(68, &0x8664u16.to_le_bytes());
    put(70, &1u16.to_le_bytes());
    put(84, &240u16.to_le_bytes());
    put(88, &0x20bu16.to_le_bytes());
    put(88 + 120, &0x1000u32.to_le_bytes());
    // The section at 0x1000 is at 0x200 in the file.
    for (i, v) in [0x1000u32, 0x1000, 0x1000, 0x200].iter().enumerate() {
        put(88 + 240 + 8 + i * 4, &v.to_le_bytes());
    }
    let names = 20 * (dlls.len() + 1);
    let mut text = Vec::new();
    for d in dlls {
        let mut row = [0; 20];
        row[12..16].copy_from_slice(&((0x1000 + names + text.len()) as u32).to_le_bytes());
        b.extend(row);
        text.extend([d.as_bytes(), b"\0"].concat());
    }
    b.extend([0; 20]);
    b.extend(text);
    b
}

fn sha512(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha512::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

/// The mod asks first, brings the loader and what it needs, and all of it goes away again.
#[test]
fn reloaded_mods_bring_what_they_need() {
    let h = Home::new("reloaded");
    let g = h.game(999, "P3R", &["P3R/Content/Paks/a.pak"]);
    let bin = g.join("P3R/Binaries/Win64");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("P3R.exe"), program(&["KERNEL32.dll", "WINMM.dll"])).unwrap();
    h.ok(&["add", "p3r"]);
    let config = |id: &str, needs: &str, more: &str| format!("\u{feff}{{\"ModId\": \"{id}\", \"ModName\": \"The {id}\", \"SupportedAppId\": [\"p3r.exe\"], \"ModDependencies\": [{needs}]{more}}}");
    let from = r#", "ModVersion": "2.3.0", "PluginData": {"GitHubRelease": {"UserName": "u", "RepositoryName": "femc"}, "GitHubDependencies": {"IdToConfigMap": {"My.Lib": {"Config": {"UserName": "u", "RepositoryName": "libs"}}}},
        "GameBananaDependencies": {"IdToConfigMap": {"fix": {"Config": {"ItemType": "Mod", "ItemId": 5}}}}}"#;
    let femc = h.zip("Femc.zip", &[("ModConfig.json", &config("femc", "\"My.Lib\", \"fix\"", from)), ("femc.dll", "x"), ("UnrealEssentials/a.pak", "x")]);
    let femc = femc.to_str().unwrap();
    let (ok, out) = h.run(&["install", "p3r", femc]);
    assert!(!ok && out.contains("open P3R once"), "{out}");
    let user = prefix(&h, 999).join("drive_c/users/steamuser");
    fs::create_dir_all(&user).unwrap();
    let settings = user.join("AppData/Roaming/Reloaded-Mod-Loader-II");
    fs::create_dir_all(&settings).unwrap();
    fs::write(settings.join("ReloadedII.json"), "mine").unwrap();
    let (ok, out) = h.run(&["install", "p3r", femc]);
    assert!(!ok && ["Reloaded-II", ".NET 9", "My.Lib", "fix", "--get"].iter().all(|w| out.contains(w)), "{out}");
    assert!(!g.join("Reloaded-II").exists());

    let bytes = |name: &str, e: &[(&str, &str)]| fs::read(h.zip(name, e)).unwrap();
    let asi = bytes("asi.zip", &[("ASILoader64.dll", "asi")]);
    let runtime = r#"{"runtimeOptions": {"frameworks": [{"name": "Microsoft.NETCore.App", "version": "9.0.8"}]}}"#;
    let boot = "Loader/X64/Bootstrapper/Reloaded.Mod.Loader.Bootstrapper.dll";
    let mut z = zip::ZipWriter::new(fs::File::create(h.0.join("r.zip")).unwrap());
    // 7z and bsdtar go by what is in the file, not by its name.
    for (n, b) in [("Loader/X64/Reloaded.Mod.Loader.dll", b"l".as_slice()), ("Loader/X64/Reloaded.Mod.Loader.runtimeconfig.json", runtime.as_bytes()), (boot, b"boot"), ("Loader/Asi/UltimateAsiLoader.7z", &asi), ("Reloaded-II.exe", b"x")] {
        z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap();
    let net = bytes("n.zip", &[("shared/Microsoft.NETCore.App/9.0.23/a.dll", "a"), ("host/fxr/9.0.23/hostfxr.dll", "h")]);
    let desk = bytes("d.zip", &[("shared/Microsoft.WindowsDesktop.App/9.0.23/b.dll", "b")]);
    let releases = format!(
        r#"{{"releases": [{{"runtime": {{"files": [{{"name": "dotnet-runtime-win-x64.zip", "url": "BASE/n.zip", "hash": "{}"}}]}}, "windowsdesktop": {{"files": [{{"name": "windowsdesktop-runtime-win-x64.zip", "url": "BASE/d.zip", "hash": "{}"}}]}}}}]}}"#,
        sha512(&net),
        sha512(&desk)
    );
    let release = |files: &[&str]| format!(r#"{{"assets": [{}]}}"#, files.iter().map(|f| format!(r#"{{"name": "{f}", "browser_download_url": "BASE/dl/1.32.0/{f}"}}"#)).collect::<Vec<_>>().join(","));
    let lib = bytes("lib.zip", &[("ModConfig.json", &config("my.lib", "\"deep\"", "")), ("lib.dll", "lib")]);
    let deep = bytes("deep.zip", &[("contentFiles/any/Sewer56.Update/ModConfig.json", &config("deep", "", "")), ("contentFiles/any/Sewer56.Update/deep.dll", "deep"), ("deep.nuspec", "x")]);
    let site: Vec<(String, Vec<u8>)> = vec![
        ("/repos/Reloaded-Project/Reloaded-II/releases/latest".into(), release(&["Setup.exe", "Release.zip"]).into()),
        ("/dl/1.32.0/Release.zip".into(), fs::read(h.0.join("r.zip")).unwrap()),
        ("/9.0/releases.json".into(), releases.into()),
        ("/repos/u/femc/releases/latest".into(), release(&["Femc_Project2.10.0.zip"]).into()),
        ("/dl/1.32.0/Femc_Project2.10.0.zip".into(), bytes("new.zip", &[("ModConfig.json", &config("femc", "\"My.Lib\", \"fix\"", &from.replace("2.3.0", "2.10.0"))), ("femc.dll", "new")])),
        ("/n.zip".into(), net),
        ("/d.zip".into(), desk),
        ("/repos/u/libs/releases/latest".into(), release(&["Other1.0.zip", "My.Lib1.1_to_1.2.zip", "My.Lib1.2.zip"]).into()),
        ("/dl/1.32.0/My.Lib1.2.zip".into(), lib),
        ("/deep/index.json".into(), br#"{"versions": ["1.9.0", "1.10.0", "2.0.0-beta"]}"#.to_vec()),
        ("/deep/1.10.0/deep.1.10.0.nupkg".into(), deep),
    ];
    let (ok, out) = online(&h, site, &["install", "--get", "p3r", femc]);
    assert!(ok && out.contains("won't load without fix ("), "{out}");
    assert_eq!(read(bin.join("winmm.dll")), "asi");
    assert_eq!(read(g.join("Reloaded-II/Mods/femc/femc.dll")), "new", "what it needs is made for the last version");
    assert!(!g.join("Reloaded-II/Mods/femc/UnrealEssentials").exists() && h.ok(&["mods", "p3r"]).contains("Femc"));
    assert_eq!(read(bin.join("scripts/Reloaded.Mod.Loader.Bootstrapper.asi")), "boot");
    assert!(g.join("Reloaded-II/Mods/deep/deep.dll").is_file() && !g.join("Reloaded-II/Reloaded-II.exe").exists());
    assert!(prefix_file(&h, "drive_c/Program Files/dotnet/shared/Microsoft.WindowsDesktop.App/9.0.23/b.dll").is_file());
    let app = g.join("Reloaded-II/Apps/p3r.exe/AppConfig.json");
    let json = |p: &Path| -> serde_json::Value { serde_json::from_str(&read(p.to_path_buf())).unwrap() };
    assert_eq!(json(&app)["EnabledMods"], serde_json::json!(["deep", "my.lib"]), "one that lacks something would stop them all");
    assert_eq!(json(&app)["AppLocation"].as_str().unwrap(), format!("Z:{}", bin.join("P3R.exe").display()).replace('/', "\\"));
    let own = json(&settings.join("ReloadedII.json"));
    assert_eq!(own["ModConfigDirectory"].as_str().unwrap(), format!("Z:{}", g.join("Reloaded-II/Mods").display()).replace('/', "\\"));
    assert!(read(prefix_file(&h, "user.reg")).contains("\"winmm\"=\"native,builtin\""));

    // What was missing arrives by hand, and nothing has to be downloaded.
    let fix = h.zip("Fix.zip", &[("Fix/ModConfig.json", &config("fix", "", "")), ("Fix/fix.dll", "x"), ("readme.txt", "x")]);
    h.ok(&["install", "p3r", fix.to_str().unwrap()]);
    assert_eq!(json(&app)["EnabledMods"], serde_json::json!(["deep", "my.lib", "fix", "femc"]));
    // Turning off the library takes out the ones that need it, and says so.
    let out = h.ok(&["disable", "p3r", "The my.lib"]);
    assert!(out.contains("Femc"), "{out}");
    assert_eq!(json(&app)["EnabledMods"], serde_json::json!(["deep", "fix"]));
    h.ok(&["enable", "p3r", "The my.lib"]);
    // Without the loader the game and the prefix are as before.
    h.ok(&["disable", "p3r", "Reloaded-II"]);
    assert!(!bin.join("winmm.dll").exists() && read(settings.join("ReloadedII.json")) == "mine");
    assert!(!read(prefix_file(&h, "user.reg")).contains("winmm"));
    h.ok(&["enable", "p3r", "Reloaded-II"]);
    assert_eq!(json(&app)["EnabledMods"], serde_json::json!(["deep", "my.lib", "fix", "femc"]));
    assert!(read(prefix_file(&h, "user.reg")).contains("winmm"));
    // Another game's mod is refused.
    let other = h.zip("Other.zip", &[("ModConfig.json", r#"{"ModId": "o", "SupportedAppId": ["p5r.exe"]}"#)]);
    let (ok, out) = h.run(&["install", "p3r", other.to_str().unwrap()]);
    assert!(!ok && out.contains("another game (p5r.exe)"), "{out}");
    let out = h.ok(&["restore", "p3r"]);
    assert_eq!(read(settings.join("ReloadedII.json")), "mine", "{out}");
    let mut left = Vec::new();
    fs::read_dir(&bin).unwrap().chain(fs::read_dir(&g).unwrap()).for_each(|e| left.push(e.unwrap().file_name().to_string_lossy().to_string()));
    left.sort();
    assert_eq!(left, ["P3R", "P3R.exe"], "{out}");
}

fn prefix_file(h: &Home, rel: &str) -> PathBuf {
    h.steamapps().join("compatdata/999/pfx").join(rel)
}

/// Archives that can't be read say so.
#[test]
fn says_why_an_archive_is_refused() {
    let h = Home::new("refused");
    let g = h.game(999, "Some Game", &["Some/Content/Paks/Some.pak", "Some/Binaries/Win64/Some.exe"]);
    h.ok(&["add", "some game"]);
    let bad = h.0.join("Bad.7z");
    fs::write(&bad, "not an archive").unwrap();
    let (ok, out) = h.run(&["install", "999", bad.to_str().unwrap()]);
    assert!(!ok && out.contains("couldn't extract it: "), "{out}");
    assert!(!g.join("Some/Content/Paks/~mods").exists());
}

/// Oblivion Remastered: plugins inside an Unreal game, with their order beside them.
#[test]
fn oblivion_remastered_has_plugins_and_paks() {
    let h = Home::new("remastered");
    let data = "OblivionRemastered/Content/Dev/ObvData/Data";
    let g = h.game(2623190, "Oblivion Remastered", &["OblivionRemastered.exe", "OblivionRemastered/Content/Paks/a.pak", "OblivionRemastered/Binaries/Win64/x.exe"]);
    fs::create_dir_all(g.join(data)).unwrap();
    let list = g.join(data).join("Plugins.txt");
    fs::write(g.join(data).join("Oblivion.esm"), old_plugin(true)).unwrap();
    fs::write(&list, "Oblivion.esm\r\n").unwrap();
    fs::create_dir_all(prefix(&h, 2623190).join("drive_c/users/steamuser/AppData/Local/Oblivion Remastered")).unwrap();
    let p = h.0.join("Swords.zip");
    let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
    z.start_file("Swords.esp", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(&old_plugin(false)).unwrap();
    z.finish().unwrap();
    h.ok(&["install", "2623190", p.to_str().unwrap()]);
    let lines = || read(list.clone()).lines().map(String::from).collect::<Vec<_>>();
    assert_eq!(lines(), ["Oblivion.esm", "Swords.esp"]);
    h.ok(&["plugins", "2623190", "off", "Swords.esp"]);
    assert_eq!(lines(), ["Oblivion.esm"]);
    let z = h.zip("Pak.zip", &[("x_P.pak", "x")]);
    h.ok(&["install", "2623190", z.to_str().unwrap()]);
    assert!(g.join("OblivionRemastered/Content/Paks/~mods/x_P.pak").is_file());
    let z = h.zip("OBSE.zip", &[("obse64_loader.exe", "x"), ("obse64_0_411_140.dll", "x")]);
    h.ok(&["install", "2623190", z.to_str().unwrap()]);
    assert!(h.ok(&["diagnose", "2623190"]).contains("${@/%OblivionRemastered.exe/OblivionRemastered/Binaries/Win64/obse64_loader.exe}"));
}

/// A plugin of Oblivion, whose header is shorter than the ones of the later games.
fn old_plugin(master: bool) -> Vec<u8> {
    let sub = b"HEDR\x0c\0\0\0\x80\x3f\0\0\0\0\0\0\0\0";
    let mut b = b"TES4".to_vec();
    b.extend((sub.len() as u32).to_le_bytes());
    b.extend((master as u32).to_le_bytes());
    b.extend([0; 8]);
    b.extend(sub);
    b
}

/// The list of games comes from the server, and a broken one changes nothing.
#[test]
fn the_list_of_games_updates() {
    let h = Home::new("defs");
    h.game(777, "New Game", &["new.exe"]);
    let get = |list: &str| {
        let server = serve(vec![("/games.toml".into(), list.as_bytes().to_vec())]);
        let out = Command::new(env!("CARGO_BIN_EXE_linmods")).args(["games", "update"]).env_clear().env("HOME", &h.0).env("LINMODS_UPDATE_SERVER", server).output().unwrap();
        (out.status.success(), h.ok(&["games"]).contains("New Game"))
    };
    assert_eq!(get("<html>"), (false, false));
    assert_eq!(get("[[game]]\nname = \"New Game\"\nsteam = [777]\nloader = \"files\"\nmods = \"Mods\"\n"), (true, true));
    assert_eq!(get(""), (false, true));
}

/// Runs the app against a fake Nexus with these files on its CDN: (mod, file, name, bytes).
fn with_nexus(h: &Home, revision: u64, files: &[(u64, u64, &str, Vec<u8>)], list: Vec<u8>, args: &[&str]) -> String {
    let d = "skyrimspecialedition";
    let mods: Vec<String> = files.iter().map(|(m, f, n, _)| format!(r#"{{"fileId":{f},"optional":false,"file":{{"modId":{m},"mod":{{"name":"{n}","game":{{"domainName":"{d}"}}}}}}}}"#)).collect();
    let rev = format!(r#"{{"data":{{"collectionRevision":{{"revisionNumber":{revision},"downloadLink":"/v2/collections/1/revisions/{revision}/download_link","collection":{{"name":"Friends"}},"modFiles":[{}],"externalResources":[]}}}}}}"#, mods.join(","));
    let mut at = vec![
        ("/graphql".to_string(), rev.into_bytes()),
        (format!("/v2/collections/1/revisions/{revision}/download_link"), br#"{"download_links":[{"URI":"BASE/list.zip?key=secret"}]}"#.to_vec()),
        ("/list.zip?key=secret".into(), list),
    ];
    for (m, f, n, b) in files {
        at.push((format!("/games/{d}/mods/{m}.json"), format!(r#"{{"name":"{n}"}}"#).into_bytes()));
        at.push((format!("/games/{d}/mods/{m}/files/{f}.json"), format!(r#"{{"file_name":"{n}-{f}.zip","version":"1"}}"#).into_bytes()));
        at.push((format!("/games/{d}/mods/{m}/files/{f}/download_link.json"), format!(r#"[{{"URI":"BASE/cdn/{f}"}}]"#).into_bytes()));
        at.push((format!("/cdn/{f}"), b.clone()));
    }
    let (ok, text) = online(h, at, args);
    assert!(ok, "{text}");
    text
}

/// Runs the app with these answers in the place of the Nexus.
fn online(h: &Home, at: Vec<(String, Vec<u8>)>, args: &[&str]) -> (bool, String) {
    let key = h.0.join(".config/linmods/nexus-key");
    fs::create_dir_all(key.parent().unwrap()).unwrap();
    fs::write(key, "key").unwrap();
    let at_all = serve(at);
    let out = Command::new(env!("CARGO_BIN_EXE_linmods"))
        .args(args)
        .env_clear()
        .env("HOME", &h.0)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("LANG", "C")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .envs(["LINMODS_NEXUS_API", "LINMODS_GAMEBANANA", "LINMODS_WABBAJACK", "LINMODS_GITHUB", "LINMODS_THUNDERSTORE", "LINMODS_DOTNET", "LINMODS_RELOADED_PACKAGES"].map(|k| (k, at_all.clone())))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn a_collection_goes_in_as_its_author_made_it() {
    let h = Home::new("collection");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let xml = r#"<config><moduleName>Sky</moduleName><installSteps><installStep name="S"><optionalFileGroups><group name="Size" type="SelectExactlyOne"><plugins order="Explicit">
        <plugin name="Small"><files><folder source="small" destination="Textures"/></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
        <plugin name="Big"><files><folder source="big" destination="Textures"/></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
      </plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
    let bytes = |name: &str, e: &[(&str, &str)]| fs::read(h.zip(name, e)).unwrap();
    let sky = bytes("a.zip", &[("fomod/ModuleConfig.xml", xml), ("small/sky.dds", "small"), ("big/sky.dds", "big"), ("big/old.dds", "o")]);
    let over = bytes("b.zip", &[("textures/sky.dds", "over"), ("textures/over.dds", "x")]);

    // "big" becomes "BIG!".
    let mut crc = flate2::Crc::new();
    crc.update(b"big");
    let int = |n: i64| n.to_le_bytes();
    let mut z = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    z.write_all(&[int(3), int(1), int(0)].concat()).unwrap();
    z.write_all(&[224, 224, 224, b'!']).unwrap();
    let patch = [b"ENDSLEY/BSDIFF43".as_slice(), &int(4), &z.finish().unwrap()].concat();
    let manifest = format!(r#"{{"info":{{"domainName":"skyrimspecialedition"}},"mods":[
        {{"name":"Sky","source":{{"type":"nexus","modId":1,"fileId":10,"tag":"s"}},"patches":{{"Textures\\sky.dds":"{:08X}"}},
          "choices":{{"type":"fomod","options":[{{"name":"S","groups":[{{"name":"Size","choices":[{{"name":"Big","idx":1}}]}}]}}]}}}},
        {{"name":"Over","source":{{"type":"nexus","modId":2,"fileId":20,"tag":"o"}}}},
        {{"name":"Mine","source":{{"type":"bundle","fileExpression":"Mine files"}}}}],
        "modRules":[{{"type":"after","source":{{"tag":"s"}},"reference":{{"tag":"o"}}}}]}}"#, crc.sum());
    let list = |m: &str| {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, b) in [("collection.json", m.as_bytes()), ("patches/Sky/Textures/sky.dds.diff", &patch), ("bundled/Mine files/textures/mine.dds", b"mine")] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap().into_inner()
    };
    let args = ["collection", "skyrim", "https://next.nexusmods.com/skyrimspecialedition/collections/abc", "install"];
    let text = with_nexus(&h, 1, &[(1, 10, "Sky", sky.clone()), (2, 20, "Over", over.clone())], list(&manifest), &args);
    assert!(!text.contains("secret"), "{text}");
    let data = |f: &str| read(game.join("Data").join(f));
    // The options, the patch, the order of the rules and the author's own files.
    assert_eq!((data("textures/sky.dds"), data("textures/over.dds"), data("textures/mine.dds")), ("BIG!".into(), "x".into(), "mine".into()), "{text}");
    let c = h.records(489830)["collections"][0].clone();
    assert_eq!((c["revision"].as_u64(), c["pending"].as_bool()), (Some(1), Some(false)));

    // The next revision has another file of Sky and no Over.
    let sky2 = bytes("c.zip", &[("fomod/ModuleConfig.xml", xml), ("small/sky.dds", "small"), ("big/sky.dds", "big")]);
    let m2 = manifest.replace(":10,", ":11,").replace("\"modId\":2,\"fileId\":20", "\"modId\":3,\"fileId\":30");
    let new = bytes("d.zip", &[("textures/new.dds", "new")]);
    let text = with_nexus(&h, 2, &[(1, 11, "Sky", sky2), (3, 30, "New", new)], list(&m2), &args);
    assert_eq!((data("textures/sky.dds"), data("textures/new.dds")), ("BIG!".into(), "new".into()), "{text}");
    assert!(!game.join("Data/textures/over.dds").exists() && !game.join("Data/textures/old.dds").exists(), "{text}");
    assert_eq!(h.records(489830)["collections"].as_array().unwrap().len(), 1);
    // Everything goes away again.
    h.ok(&["restore", "skyrim"]);
    assert!(!game.join("Data/textures").exists());
}

#[test]
fn programs_run_in_the_games_windows() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("tools");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let z = h.zip("SSEEdit.zip", &[("Data/Tools/SSEEdit.exe", "a"), ("Data/Tools/SSEEdit64.exe", "b"), ("Data/Tools/readme.dds", "r")]);
    let alone = h.zip("Alone.zip", &[("SSEEdit/SSEEdit64.exe", "b")]);
    assert!(h.run(&["install", "skyrim", alone.to_str().unwrap()]).1.contains("Tools tab"));
    h.ok(&["install", "skyrim", z.to_str().unwrap()]);
    let list = h.ok(&["tools", "skyrim"]);
    assert!(list.starts_with("SSEEdit  ") && list.contains("SSEEdit64.exe") && list.matches("SSEEdit  ").count() == 1, "{list}");
    assert!(h.run(&["tools", "skyrim", "run", "SSEEdit"]).1.contains("open Skyrim"), "no prefix yet");

    // A Proton that writes what the program would, and what it was called with.
    let p = prefix(&h, 489830);
    fs::write(p.join("system.reg"), "WINE REGISTRY Version 2\n").unwrap();
    let proton = h.0.join("Proton X");
    fs::create_dir_all(proton.join("files/share/fonts")).unwrap();
    let script = format!("#!/bin/sh\necho \"$@\" > '{0}/called'\necho \"$STEAM_COMPAT_DATA_PATH\" >> '{0}/called'\necho new > '{1}/Data/Patch.txt'\necho log > \"$PWD/edit.log\"\n", h.0.display(), game.display());
    fs::write(proton.join("proton"), script).unwrap();
    fs::set_permissions(proton.join("proton"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(p.parent().unwrap().join("config_info"), format!("X-1\n{}/files/share/fonts/\n", proton.display())).unwrap();

    let out = h.ok(&["tools", "skyrim", "run", "SSEEdit"]);
    assert_eq!(out, "  → Data/Patch.txt\n");
    let called = read(h.0.join("called"));
    assert!(called.starts_with("runinprefix ") && called.contains("SSEEdit64.exe\n") && called.ends_with("compatdata/489830\n"), "{called}");
    let reg = read(p.join("system.reg"));
    assert!(reg.contains(r"[Software\\Wow6432Node\\Bethesda Softworks\\Skyrim Special Edition]") && reg.contains(r#""Installed Path"="Z:\\"#), "{reg}");
    assert_eq!(record_names(&h.records(489830)), ["SSEEdit", "Output of SSEEdit"]);

    // The same name again, and a program of the user's own.
    let mine = h.0.join("dyndolodx64.exe");
    fs::write(&mine, "").unwrap();
    assert_eq!(h.ok(&["tools", "skyrim", "add", mine.to_str().unwrap()]), "added: DynDOLOD\n");
    assert!(h.ok(&["tools", "skyrim"]).contains("-sse"));
    h.ok(&["tools", "skyrim", "run", "dyndolod"]);
    assert!(read(h.0.join("called")).contains("dyndolodx64.exe -sse"));
    h.ok(&["tools", "skyrim", "remove", "DynDOLOD"]);
    assert!(mine.exists() && !h.ok(&["tools", "skyrim"]).contains("DynDOLOD"));
    h.ok(&["remove", "skyrim", "Output of SSEEdit"]);
    assert!(!game.join("Data/Patch.txt").exists());
}

/// Darktide loads the mods that its list names, once the list of bundles names the loader.
#[test]
fn darktide_loads_the_mods() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("darktide");
    let g = h.game(1361210, "Warhammer 40,000 DARKTIDE", &["binaries/Darktide.exe", "launcher/Launcher.exe"]);
    let bundles = g.join("bundle/bundle_database.data");
    fs::create_dir_all(g.join("bundle")).unwrap();
    fs::write(&bundles, "the game's").unwrap();
    let p = prefix(&h, 1361210);
    // A Proton that does what the loader's program does, in the folder that it is given.
    let proton = h.0.join("Proton X");
    fs::create_dir_all(proton.join("files/share/fonts")).unwrap();
    fs::write(proton.join("proton"), "#!/bin/sh\n[ \"$3\" = --patch ] || exit 1\nd=$(printf '%s' \"$4\" | sed 's/^Z://; s/\\\\/\\//g')\nprintf ' patch_999' >> \"$d/bundle_database.data\"\n").unwrap();
    fs::set_permissions(proton.join("proton"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(p.parent().unwrap().join("config_info"), format!("X-1\n{}/files/share/fonts/\n", proton.display())).unwrap();

    let list = g.join("mods/mod_load_order.txt");
    let install = |n: &str, files: &[(&str, &str)]| h.ok(&["install", "1361210", h.zip(&format!("{n}.zip"), files).to_str().unwrap()]);
    install("Early", &[("early/early.mod", "m"), ("early/scripts/a.lua", "l")]);
    assert!(!list.exists(), "nothing loads it yet");
    install("Loader", &[("binaries/mod_loader", "l"), ("bundle/9ba626afa44a3aa3.patch_999", "b"), ("mods/base/mod_manager.lua", "l"), ("mods/mod_load_order.txt", "-- names, one per line\r\n"), ("tools/dtkit-patch.exe", "x")]);
    assert_eq!(read(bundles.clone()), "the game's patch_999");
    assert_eq!(read(g.join("bundle/bundle_database.data.bak")), "the game's");
    assert_eq!(read(list.clone()), "-- names, one per line\r\nearly\r\n");
    install("Framework", &[("dmf/dmf.mod", "m"), ("dmf/scripts/a.lua", "l")]);
    install("Late", &[("late/late.mod", "m")]);
    assert_eq!(read(list.clone()), "-- names, one per line\r\nearly\r\nlate\r\n");
    // One that the user put there and named by hand.
    fs::write(&list, "-- names, one per line\r\nhers\r\nearly\r\nlate\r\n").unwrap();
    h.ok(&["order", "1361210", "Early", "1"]);
    assert_eq!(read(list.clone()), "-- names, one per line\r\nhers\r\nlate\r\nearly\r\n");
    h.ok(&["disable", "1361210", "Late"]);
    assert_eq!(read(list.clone()), "-- names, one per line\r\nhers\r\nearly\r\n");

    // Without the loader, the game's list is the one of before; with it again, or after an update, it is changed again.
    h.ok(&["disable", "1361210", "Loader"]);
    assert_eq!(read(bundles.clone()), "the game's");
    assert!(!g.join("bundle/bundle_database.data.bak").exists());
    h.ok(&["enable", "1361210", "Loader"]);
    fs::write(&bundles, "an update").unwrap();
    install("Other", &[("other/other.mod", "m")]);
    assert_eq!(read(bundles.clone()), "an update patch_999");
    h.ok(&["restore", "1361210"]);
    assert_eq!(read(bundles), "an update");
}

/// The games of Owlcat only load the mods of their own tool that a file of theirs names.
#[test]
fn owlcat_mods_are_turned_on() {
    let h = Home::new("owlcat");
    let g = h.game(1184370, "Pathfinder Second Adventure", &["Wrath.exe"]);
    let z = h.zip("Both.zip", &[("Mine/OwlcatModificationManifest.json", "\u{feff}{\"UniqueName\": \"MyMod\"}"), ("Mine/Blueprints/a.jbp", "b")]);
    let umm = h.zip("Umm.zip", &[("Info.json", "{}"), ("OwlcatModificationManifest.json", "{\"UniqueName\": \"No\"}"), ("a.dll", "d")]);
    assert!(h.run(&["install", "1184370", z.to_str().unwrap()]).1.contains("once so it creates its folder"));
    // What goes in the game's folder doesn't need the other one.
    h.ok(&["install", "1184370", umm.to_str().unwrap()]);
    assert!(g.join("Mods/Umm/Info.json").is_file());
    let user = prefix(&h, 1184370).join("drive_c/users/steamuser/AppData/LocalLow/Owlcat Games/Pathfinder Wrath Of The Righteous");
    fs::create_dir_all(&user).unwrap();
    let list = user.join("OwlcatModificationManagerSettings.json");
    fs::write(&list, "{\"EnabledModifications\": [\"Hers\"]}").unwrap();
    let on = || serde_json::from_str::<serde_json::Value>(&read(list.clone())).unwrap()["EnabledModifications"].to_string();
    h.ok(&["install", "1184370", z.to_str().unwrap()]);
    assert!(user.join("Modifications/Mine/Blueprints/a.jbp").is_file());
    assert_eq!(on(), r#"["Hers","MyMod"]"#);
    h.ok(&["disable", "1184370", "Both"]);
    assert_eq!(on(), r#"["Hers"]"#);
    h.ok(&["enable", "1184370", "Both"]);
    assert_eq!(on(), r#"["Hers","MyMod"]"#);
    // Portraits with the same names in two folders are all wanted.
    let z = h.zip("Faces.zip", &[("Pack/Female/1/Fulllength.png", "f"), ("Pack/Male/1/Fulllength.png", "m"), ("Pack/Male/2/Fulllength.png", "m")]);
    h.ok(&["install", "1184370", z.to_str().unwrap()]);
    let mut faces: Vec<String> = fs::read_dir(user.join("Portraits")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    faces.sort();
    assert_eq!(faces, ["2", "Pack - Female - 1", "Pack - Male - 1"]);
    h.ok(&["restore", "1184370"]);
    assert_eq!(on(), r#"["Hers"]"#);
}

/// Mods of games that keep them in a folder of the user, also on Linux.
#[test]
fn mods_in_the_users_folder() {
    let h = Home::new("userfolder");
    h.game(108600, "ProjectZomboid", &["projectzomboid.sh"]);
    let two = h.zip("Two.zip", &[("Two/mods/A/mod.info", "a"), ("Two/mods/A/media/lua/a.lua", "a"), ("Two/mods/B/42/mod.info", "b"), ("Two/mods/B/42.13/mod.info", "b"), ("Two/mods/B/common/media/b.lua", "b"), ("Two/preview.png", "p")]);
    assert!(h.run(&["install", "108600", two.to_str().unwrap()]).1.contains("once so it creates its folder"));
    fs::create_dir_all(h.0.join("Zomboid")).unwrap();
    h.ok(&["install", "108600", two.to_str().unwrap()]);
    for f in ["A/mod.info", "A/media/lua/a.lua", "B/42/mod.info", "B/42.13/mod.info", "B/common/media/b.lua"] {
        assert!(h.0.join("Zomboid/mods").join(f).is_file(), "{f}");
    }
    h.ok(&["remove", "108600", "Two"]);
    assert_eq!(fs::read_dir(h.0.join("Zomboid/mods")).map_or(0, |d| d.count()), 0);
}

/// The game's files get what the mods of Hades ask for, and come back.
#[test]
fn hades_mods_change_the_games_files() {
    let h = Home::new("hades");
    let g = h.game(1145360, "Hades", &["x64/Hades.exe"]);
    let (room, texts, traits) = (g.join("Content/Scripts/RoomManager.lua"), g.join("Content/Game/Text/en/HelpText.en.sjson"), g.join("Content/Scripts/TraitData.lua"));
    fs::create_dir_all(texts.parent().unwrap()).unwrap();
    fs::create_dir_all(room.parent().unwrap()).unwrap();
    let vanilla = [(&room, "room()"), (&texts, "{\n  Texts = [\n    { Id = \"A\" }\n  ]\n}\n"), (&traits, "traits()")];
    vanilla.iter().for_each(|(p, t)| fs::write(p, t).unwrap());
    let install = |n: &str, files: &[(&str, &str)]| h.ok(&["install", "1145360", h.zip(&format!("{n}.zip"), files).to_str().unwrap()]);
    let same = || vanilla.iter().for_each(|(p, t)| assert_eq!(read(p.to_path_buf()), *t));

    install("Util", &[("ModUtil/modfile.txt", "Load Priority 0\r\nImport \"ModUtil.lua\"\r\n"), ("ModUtil/ModUtil.lua", "u")]);
    install("Menu", &[("Menu/modfile.txt", ":: texts\nImport \"Scripts/Menu.lua\"\nTo \"game/text/en/HelpText.en.sjson\"\nSJSON \"help.sjson\"\n"), ("Menu/Scripts/Menu.lua", "m"), ("Menu/help.sjson", "{ Texts = [ \"_append\" { Id = \"Menu\" } ] }")]);
    assert_eq!(read(room.clone()), "room()\nImport \"../Mods/ModUtil/ModUtil.lua\"\nImport \"../Mods/Menu/Scripts/Menu.lua\"\n-- MODIFIED by linmods\n");
    assert!(read(texts.clone()).contains("Id = \"Menu\"") && read(texts.clone()).contains("Id = \"A\""));

    // A mod with the whole file, in a game that is already changed: its imports stay, and it goes back to the game's.
    install("Rooms", &[("RoomManager.lua", "hers()")]);
    assert!(read(room.clone()).starts_with("hers()\nImport \"../Mods/ModUtil"), "{}", read(room.clone()));
    h.ok(&["disable", "1145360", "Rooms"]);
    assert!(read(room.clone()).starts_with("room()\nImport"), "{}", read(room.clone()));
    h.ok(&["enable", "1145360", "Rooms"]);
    assert!(read(room.clone()).starts_with("hers()\nImport"), "{}", read(room.clone()));
    h.ok(&["remove", "1145360", "Rooms"]);

    // An update of the game: the changes go in the new file.
    fs::write(&room, "room2()").unwrap();
    h.ok(&["disable", "1145360", "Util"]);
    assert_eq!(read(room.clone()), "room2()\nImport \"../Mods/Menu/Scripts/Menu.lua\"\n-- MODIFIED by linmods\n");
    fs::write(&room, "room()").unwrap();
    h.ok(&["enable", "1145360", "Util"]);

    // One that the app can't do whole says so, and doesn't stop the others.
    let out = install("Odd", &[("Odd/modfile.txt", "XML \"a.xml\"\nTo Scripts/TraitData.lua\nImport odd.lua gone.lua\nReplace ../../../x64/Hades.exe\n"), ("Odd/odd.lua", "o"), ("Odd/a.xml", "<a/>")]);
    assert!(out.contains("XML a.xml") && out.contains("(+2)"), "{out}");
    assert_eq!(read(traits.clone()), "traits()\nImport \"../Mods/Odd/odd.lua\"\n-- MODIFIED by linmods\n");
    let out = h.ok(&["problems", "1145360"]);
    assert!(out.contains("Odd: its file gone.lua is missing") && out.matches("Odd: ").count() == 3 && !out.contains("all there"), "{out}");

    // What Mod Importer had already done isn't done twice.
    h.ok(&["restore", "1145360"]);
    same();
    assert!(!g.join(".linmods-replaced").exists());
    fs::create_dir_all(g.join("Content/Backup/Scripts")).unwrap();
    fs::write(g.join("Content/Backup/Scripts/RoomManager.lua"), "room()").unwrap();
    fs::write(&room, "room()\nImport \"../Mods/ModUtil/ModUtil.lua\"\n-- MODIFIED by Mod Importer @ 2026\n").unwrap();
    install("Util", &[("ModUtil/modfile.txt", "Import ModUtil.lua"), ("ModUtil/ModUtil.lua", "u")]);
    assert_eq!(read(room.clone()).matches("Import").count(), 1);
    h.ok(&["remove", "1145360", "Util"]);
    same();
    let z = h.zip("Importer.zip", &[("modimporter.exe", "x")]);
    assert!(h.run(&["install", "1145360", z.to_str().unwrap()]).1.contains("isn't needed"));

    // A package for the other loader of Hades II isn't taken for loose scripts; a mod with the same script is fine.
    let two = h.game(1145350, "Hades II", &["Ship/Hades2.exe", "Content/Scripts/RoomLogic.lua"]);
    let z = h.zip("Pack.zip", &[("manifest.json", "{}"), ("main.lua", "m"), ("config.lua", "c")]);
    assert!(h.run(&["install", "1145350", z.to_str().unwrap()]).1.contains("Hell2Modding"));
    let z = h.zip("Grasp.zip", &[("grasp/modfile.txt", "Import main.lua"), ("grasp/main.lua", "m")]);
    h.ok(&["install", "1145350", z.to_str().unwrap()]);
    assert!(read(two.join("Content/Scripts/RoomLogic.lua")).contains("Import \"../Mods/grasp/main.lua\""));
}

/// A .bsa of Skyrim SE with one file, not compressed.
fn bsa(dir: &str, file: &str, data: &[u8]) -> Vec<u8> {
    let at = 36 + 24 + 1 + dir.len() + 1 + 16 + file.len() + 1;
    let head = [105, 36, 3, 1, 1, dir.len() as u32 + 1, file.len() as u32 + 1, 0u32];
    let mut b = [b"BSA\0".to_vec(), head.into_iter().flat_map(u32::to_le_bytes).collect()].concat();
    b.extend([[0; 8].as_slice(), &1u32.to_le_bytes(), &[0; 12]].concat());
    b.push(dir.len() as u8 + 1);
    b.extend(dir.bytes().chain([0; 9]));
    b.extend([(data.len() as u32).to_le_bytes(), (at as u32).to_le_bytes()].concat());
    b.extend(file.bytes().chain([0]));
    b.extend(data);
    b
}

#[test]
fn a_wabbajack_list_becomes_a_profile() {
    let h = Home::new("wabbajack");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    fs::write(game.join("Data/Update.esm"), "update").unwrap();
    let hash = |b: &[u8]| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, twox_hash::XxHash64::oneshot(0, b).to_le_bytes());
    let zipped = |e: &[(&str, &[u8])]| {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, b) in e {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap().into_inner()
    };
    let inner = zipped(&[("deep/x.txt", b"deep")]);
    let textures = bsa("textures\\sky", "a.dds", b"from a bsa");
    let one = zipped(&[("Pack/A.dds", b"one"), ("Pack/inner.zip", &inner), ("Pack/T.bsa", &textures)]);
    let two = zipped(&[("b.dds", b"two"), ("skse64_loader.exe", b"loader")]);
    let hand = zipped(&[("c.dds", b"hand")]);
    // "update" → "updated!"
    let patch = [b"OCTODELTA\x01\x04SHA1".to_vec(), vec![0; 4], b">>>".to_vec(), vec![0x60], vec![0; 8], 6i64.to_le_bytes().to_vec(), vec![0x80], 2i64.to_le_bytes().to_vec(), b"d!".to_vec()].concat();
    let ini = r"path={--||MO2_PATH_MAGIC_BACK||--}\mods\First\textures;{--||GAME_PATH_MAGIC_FORWARD||--}/x";
    let modlist = "# Mod Organizer\n+Second\n+First\n-Off\n*DLC: x\n+Order_separator\n";
    let from = |to: &str, archive: &[u8], path: &[&str], out: &[u8]| serde_json::json!({"$type": "FromArchive", "Hash": hash(out), "Size": out.len(), "To": to, "ArchiveHashPath": std::iter::once(hash(archive)).chain(path.iter().map(|p| p.to_string())).collect::<Vec<_>>()});
    let inline = |kind: &str, to: &str, id: &str, b: &[u8]| serde_json::json!({"$type": kind, "Hash": hash(b), "Size": b.len(), "To": to, "SourceDataID": id});
    let mut patched = from(r"mods\First\Update.esm", b"update", &[], b"updated!");
    patched["$type"] = "PatchedFromArchive".into();
    patched["PatchID"] = "p1".into();
    let list = serde_json::json!({"Name": "Big List", "Author": "Somebody", "Version": "1.2", "GameType": "SkyrimSpecialEdition",
        "Archives": [
            {"Hash": hash(&one), "Name": "one.zip", "Size": one.len(), "State": {"$type": "NexusDownloader, Wabbajack.Lib", "GameName": "SkyrimSpecialEdition", "ModID": 1, "FileID": 10}},
            {"Hash": hash(&two), "Name": "two.zip", "Size": two.len(), "State": {"$type": "WabbajackCDNDownloader+State, Wabbajack.Lib", "Url": "BASE/two"}},
            {"Hash": hash(&hand), "Name": "hand.zip", "Size": hand.len(), "State": {"$type": "MegaDownloader, Wabbajack.Lib", "Url": "https://mega.example/file"}},
            {"Hash": hash(b"update"), "Name": "Update.esm", "Size": 6, "State": {"$type": "GameFileSourceDownloader, Wabbajack.Lib", "Game": "SkyrimSpecialEdition", "GameFile": "Data\\Update.esm"}},
            {"Hash": hash(b"mo2"), "Name": "mo2.7z", "Size": 3, "State": {"$type": "HttpDownloader, Wabbajack.Lib", "Url": "BASE/never"}}],
        "Directives": [
            inline("InlineFile", r"profiles\Main\modlist.txt", "m1", modlist.as_bytes()),
            inline("RemappedInlineFile", r"mods\First\tool.ini", "m2", ini.as_bytes()),
            from(r"mods\First\textures\a.dds", &one, &[r"Pack\A.dds"], b"one"),
            from(r"mods\Second\Textures\A.dds", &two, &["b.dds"], b"two"),
            from(r"mods\Second\Root\skse64_loader.exe", &two, &["skse64_loader.exe"], b"loader"),
            from(r"mods\First\deep.txt", &one, &[r"Pack\inner.zip", r"deep\x.txt"], b"deep"),
            from(r"mods\First\sky.dds", &one, &[r"Pack\T.bsa", r"textures\sky\a.dds"], b"from a bsa"),
            from(r"TEMP_BSA_FILES\77\textures\a.dds", &hand, &["c.dds"], b"hand"),
            from(r"TEMP_BSA_FILES\77\textures\c.dds", &hand, &["c.dds"], b"hand"),
            {"$type": "CreateBSA", "To": r"mods\Second\Second.bsa", "TempID": "77", "Hash": "", "Size": 0, "State": {}, "FileStates": []},
            from(r"mods\Off\off.dds", &two, &["b.dds"], b"two"),
            from("ModOrganizer.exe", b"mo2", &["x.exe"], b"x"),
            patched]});
    let file = h.0.join("big.wabbajack");
    fs::write(&file, "x").unwrap();
    let part = format!(r#"{{"Parts":[{{"Index":0,"Offset":0,"Size":20,"Hash":"{}"}},{{"Index":1,"Offset":20,"Size":{},"Hash":"{}"}}]}}"#, hash(&two[..20]), two.len() - 20, hash(&two[20..]));
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(part.as_bytes()).unwrap();
    let base = serve(vec![("/two/definition.json.gz".into(), gz.finish().unwrap()), ("/two/parts/0".into(), two[..20].to_vec()), ("/two/parts/1".into(), two[20..].to_vec())]);
    let text = list.to_string().replace("BASE", &base);
    fs::write(&file, zipped(&[("modlist", text.as_bytes()), ("m1", modlist.as_bytes()), ("m2", ini.as_bytes()), ("p1", &patch)])).unwrap();
    let nexus = || {
        let d = "/games/skyrimspecialedition/mods/1/files/10";
        vec![("/users/validate.json".to_string(), br#"{"name":"t","is_premium":true}"#.to_vec()), (format!("{d}/download_link.json"), br#"[{"URI":"BASE/cdn"}]"#.to_vec()), ("/cdn".into(), one.clone())]
    };
    let args = ["wabbajack", "skyrim", file.to_str().unwrap(), "install"];

    // One of the files only comes through a browser: nothing changes until it is there.
    let (ok, text) = online(&h, nexus(), &args);
    assert!(!ok && text.contains("hand.zip") && text.contains("https://mega.example/file") && !text.contains("never"), "{text}");
    assert!(!game.join("Data/textures").exists() && !game.join("Data/Textures").exists());
    let store = h.0.join(".local/share/linmods/downloads/wabbajack");
    fs::write(store.join("renamed by the site.zip"), &hand).unwrap();
    let (ok, text) = online(&h, vec![], &args);
    assert!(ok, "{text}");
    let data = |f: &str| read(game.join("Data").join(f));
    assert_eq!((data("textures/a.dds"), data("textures/c.dds"), data("deep.txt"), data("sky.dds"), data("Update.esm")), ("two".into(), "hand".into(), "deep".into(), "from a bsa".into(), "updated!".into()));
    let (z, plain) = (format!("Z:{}", game.display()).replace('/', "\\"), format!("Z:{}", game.display()));
    assert_eq!(data("tool.ini"), format!(r"path={z}\Data\textures;{plain}/x"));
    assert!(game.join("skse64_loader.exe").is_file() && !game.join("Data/off.dds").exists());
    assert_eq!(record_names(&h.records(489830)), ["Second (archives)", "First", "Second"]);
    assert!(h.ok(&["profiles", "skyrim"]).starts_with("* Big List\n"));
    h.ok(&["profiles", "skyrim", "use", "Default"]);
    assert_eq!(data("Update.esm"), "update");
    assert!(!game.join("Data/deep.txt").exists());

    // Another game version: it stops before changing anything.
    h.ok(&["restore", "skyrim"]);
    fs::write(game.join("Data/Update.esm"), "newer").unwrap();
    let (ok, text) = online(&h, vec![], &args);
    assert!(!ok && text.contains("Update.esm") && !game.join("Data/deep.txt").exists(), "{text}");
}

#[test]
fn gamebanana_installs_checks_and_updates() {
    let h = Home::new("gamebanana");
    let game = h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let zip = |text: &str| fs::read(h.zip(text, &[("textures/hat.dds", text)])).unwrap();
    let all = "_csvProperties=_idRow%2C_sName%2C_sVersion%2C_aFiles%2C_bIsTrashed%2C_bIsWithheld%2C_aPreviewMedia";
    // The files on the page: number, archived, its MD5 (none: not said).
    let page = |version: &str, files: &[(u64, bool, &str)]| {
        let files: Vec<String> = files.iter().map(|(id, old, md5)| format!(r#"{{"_idRow":{id},"_sFile":"hat-{id}.zip","_bIsArchived":{old},"_tsDateAdded":{id},"_sMd5Checksum":"{md5}","_sDownloadUrl":"BASE/dl/{id}","_sAvState":"done","_sAvResult":"clean"}}"#)).collect();
        let body = format!(r#"[{{"_idRow":7,"_sName":"Hat","_sVersion":"{version}","_aFiles":[{}]}}]"#, files.join(","));
        vec![(format!("/Mod/Multi?_csvRowIds=7&{all}"), body.into_bytes()), ("/dl/1".to_string(), zip("one")), ("/dl/2".to_string(), zip("two")), ("/dl/3".to_string(), zip("three"))]
    };
    let hat = || fs::read_to_string(game.join("Data/textures/hat.dds")).unwrap_or_default();
    let install = ["gb", "install", "skyrim", "https://gamebanana.com/mods/7"];

    let (ok, text) = online(&h, page("1.0", &[(1, false, &"0".repeat(32))]), &install);
    assert!(!ok && text.contains("MD5"), "{text}");
    assert_eq!(hat(), "");
    let (ok, text) = online(&h, page("1.0", &[(1, false, "")]), &install);
    assert!(ok, "{text}");
    assert_eq!(hat(), "one");
    let updates = |v: &str, f: &[(u64, bool, &str)]| online(&h, page(v, f), &["updates", "skyrim"]).1;
    assert!(updates("1.0", &[(1, false, "")]).contains("up to date"));
    let two = [(1, true, ""), (2, false, "")];
    assert!(updates("1.1", &two).contains("1.0 → 1.1"));
    let (ok, text) = online(&h, page("1.1", &two), &install);
    assert!(ok, "{text}");
    assert_eq!(hat(), "two", "the archived file is not the one to get");
    assert!(updates("1.1", &two).contains("up to date"));

    let (ok, text) = online(&h, page("1.1", &[(2, false, ""), (3, false, "")]), &install);
    assert!(!ok && text.contains("choose the file"), "{text}");
    let mut third = install.to_vec();
    third.push("3");
    assert!(online(&h, page("1.1", &[(2, false, ""), (3, false, "")]), &third).0);
    assert_eq!(hat(), "three");
}

#[test]
fn gets_the_programs_it_knows() {
    let h = Home::new("get-tool");
    h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let list = r#"{"assets":[
        {"name":"Pandora_Behaviour_Engine_v5_win-x64_net.zip","browser_download_url":"BASE/wrong"},
        {"name":"Pandora_Behaviour_Engine_v5.zip","browser_download_url":"BASE/right"}]}"#;
    let at = |inside: &str| {
        let zip = fs::read(h.zip("p.zip", &[(inside, "x"), ("readme.txt", "x")])).unwrap();
        vec![("/repos/Monitor221hz/Pandora-Behaviour-Engine-Plus/releases/latest".to_string(), list.as_bytes().to_vec()), ("/right".to_string(), zip)]
    };
    let (ok, text) = online(&h, at("other.exe"), &["tools", "skyrim", "get", "pandora"]);
    assert!(!ok && text.contains("isn't in the file"), "{text}");
    let dir = h.0.join(".local/share/linmods/tools");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "nothing is left behind");
    let (ok, text) = online(&h, at("Pandora Behaviour Engine+.exe"), &["tools", "skyrim", "get", "pandora"]);
    assert!(ok, "{text}");
    assert!(dir.join("Pandora/Pandora Behaviour Engine+.exe").is_file());
    let (_, text) = online(&h, vec![], &["tools", "skyrim"]);
    assert!(text.contains("Pandora  /") && !text.contains("get Pandora") && text.contains("get xEdit"), "{text}");
}

#[test]
fn lists_of_the_gallery_download_and_are_checked() {
    let h = Home::new("gallery");
    h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let file = fs::read(h.zip("a.zip", &[("modlist", "{}")])).unwrap();
    let at = |hash: &str| {
        let one = format!(r#"[{{"title":"My List","author":"Ann","version":"2","game":"skyrimspecialedition","links":{{"download":"BASE/file"}},"download_metadata":{{"Hash":"{hash}","Size":{}}}}},
            {{"title":"Other","game":"fallout4","links":{{"download":"BASE/other"}},"download_metadata":{{"Hash":"{hash}","Size":1}}}}]"#, file.len());
        vec![
            ("/repositories.json".to_string(), br#"{"a":"BASE/one.json","b":"BASE/broken.json"}"#.to_vec()),
            ("/one.json".to_string(), one.into_bytes()),
            ("/broken.json".to_string(), b"[{},]".to_vec()),
            ("/file".to_string(), file.clone()),
        ]
    };
    let (ok, text) = online(&h, at("AAAAAAAAAAA="), &["lists", "skyrim"]);
    assert!(ok && text.contains("My List  (Ann · 2)") && !text.contains("Other"), "{text}");
    let get = ["lists", "skyrim", "my", "list", "get"];
    let (ok, text) = online(&h, at("AAAAAAAAAAA="), &get);
    assert!(!ok, "the hash is another one: {text}");
    let h = Home::new("gallery-good");
    h.game(489830, "Skyrim Special Edition", &["SkyrimSE.exe", "Data/Skyrim.esm"]);
    let hash = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, twox_hash::XxHash64::oneshot(0, &file).to_le_bytes());
    let (ok, text) = online(&h, at(&hash), &get);
    assert!(ok, "{text}");
    assert_eq!(fs::read(text.trim()).unwrap(), file);
}

/// A regulation.bin with one table of rows (number, value), without the compression and the encryption that the
/// real ones have, which are optional for the app.
fn regulation(version: &str, rows: &[(i32, u32)]) -> Vec<u8> {
    let mut t = vec![0; 0x40];
    t[0xA..0xC].copy_from_slice(&(rows.len() as u16).to_le_bytes());
    (t[0x2D], t[0x2E]) = (0x85, 1);
    let start = 0x40 + rows.len() * 24;
    let kind = (start + rows.len() * 4) as u64;
    t[0x10..0x18].copy_from_slice(&kind.to_le_bytes());
    for (i, (id, _)) in rows.iter().enumerate() {
        t.extend((*id as i64).to_le_bytes());
        t.extend(((start + i * 4) as u64).to_le_bytes());
        t.extend([0; 8]);
    }
    rows.iter().for_each(|(_, v)| t.extend(v.to_le_bytes()));
    t.extend(b"KIND\0\0\0");
    container(version, "Prices.param", &t)
}

/// A BND4 with one file.
fn container(version: &str, name: &str, t: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 0x64];
    out[..4].copy_from_slice(b"BND4");
    (out[0xA], out[0xC], out[0x10], out[0x20], out[0x30], out[0x31]) = (1, 1, 0x40, 0x24, 1, 0x74);
    out[0x18..0x20].copy_from_slice(version.as_bytes());
    out.extend(format!("N:\\{name}\0").encode_utf16().flat_map(u16::to_le_bytes));
    let at = out.len() as u32;
    out[0x28..0x30].copy_from_slice(&u64::from(at).to_le_bytes());
    out[0x48..0x50].copy_from_slice(&(t.len() as u64).to_le_bytes());
    out[0x58..0x5C].copy_from_slice(&at.to_le_bytes());
    out[0x60] = 0x64;
    out.extend(t);
    out
}

/// A container with one list of texts (number, text), not compressed: the app takes it like this too.
fn texts(all: &[(u32, &str)]) -> Vec<u8> {
    let mut t = vec![0; 0x28];
    (t[2], t[8]) = (2, 1);
    let count = (all.len() as u32).to_le_bytes();
    t[0xC..0x10].copy_from_slice(&count);
    t[0x10..0x14].copy_from_slice(&count);
    t[0x18..0x20].copy_from_slice(&(0x28 + all.len() as u64 * 16).to_le_bytes());
    for (i, (id, _)) in all.iter().enumerate() {
        [i as u32, *id, *id, 0].into_iter().for_each(|n| t.extend(n.to_le_bytes()));
    }
    let mut at = t.len() as u64 + all.len() as u64 * 8;
    for (_, s) in all {
        t.extend(at.to_le_bytes());
        at += (s.len() as u64 + 1) * 2;
    }
    all.iter().for_each(|(_, s)| t.extend(format!("{s}\0").encode_utf16().flat_map(u16::to_le_bytes)));
    container("07D7R6\0\0", "GoodsName.fmg", &t)
}

/// The rows of the one that the app wrote.
fn rows_of(b: &[u8]) -> Vec<(i32, u32)> {
    let at = u32::from_le_bytes(b[0x58..0x5C].try_into().unwrap()) as usize;
    let t = &b[at..];
    let int = |i: usize| u32::from_le_bytes(t[i..i + 4].try_into().unwrap());
    (0..usize::from(t[0xA])).map(|i| (int(0x40 + i * 24) as i32, int(int(0x48 + i * 24) as usize))).collect()
}

/// ELDEN RING: me3 is downloaded, gets a profile with what is on, and starts the game with it. The tables of the
/// mods are joined.
#[test]
fn elden_ring_starts_with_me3() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("me3");
    let g = h.game(1245620, "ELDEN RING", &["Game/eldenring.exe", "Game/start_protected_game.exe"]);
    fs::write(g.join("Game/regulation.bin"), regulation("11601000", &[(1, 10), (2, 20), (3, 30)])).unwrap();
    let prefix = prefix(&h, 1245620);
    let put = |name: &str, files: &[(&str, &[u8])]| {
        let p = h.0.join(name);
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        for (path, data) in files {
            z.start_file(*path, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
        h.ok(&["install", "1245620", p.to_str().unwrap()]);
    };
    put("Old.zip", &[("regulation.bin", &regulation("11001000", &[(1, 1)]))]);
    put("Cheap.zip", &[("regulation.bin", &regulation("11601000", &[(1, 11), (2, 20), (3, 30)])), ("parts/a.dcx", b"a")]);
    put("Rich.zip", &[("Rich/regulation.bin", &regulation("11601000", &[(1, 12), (2, 22), (3, 30), (4, 40)]))]);
    put("Fps.zip", &[("Fps.dll", b"d")]);
    let out = h.ok(&["mods", "1245620"]);
    assert!(out.contains("me3 is missing") && !out.contains("ModEngine 2 is missing"), "{out}");
    assert!(!h.0.join(".local/share/linmods/me3").exists());

    // The program: says how it was called, and becomes the game for a moment.
    let files = h.0.join("release");
    fs::create_dir_all(files.join("bin/win64")).unwrap();
    fs::write(files.join("bin/win64/me3-launcher.exe"), "l").unwrap();
    fs::copy("/bin/sleep", g.join("Game/sleep")).unwrap();
    let script = format!("#!/bin/sh\necho \"$@\" > '{0}/called'\n[ -e '{0}/broken' ] && {{ echo 'ERROR launch: me3: error=no game here' >&2; exit 1; }}\nexec '{1}/Game/sleep' 0.6\n", h.0.display(), g.display());
    fs::write(files.join("bin/me3"), script).unwrap();
    fs::set_permissions(files.join("bin/me3"), fs::Permissions::from_mode(0o755)).unwrap();
    let archive = h.0.join("me3.tar.gz");
    assert!(Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(&files).arg(".").status().unwrap().success());
    let archive = fs::read(archive).unwrap();
    let at = serve(vec![("/garyttierney/me3/releases/download/v9.1.0/me3-linux-amd64.tar.gz".into(), archive.clone())]);
    let asset = |size: usize| serde_json::json!({"assets": [{"name": "me3-linux-amd64.tar.gz", "size": size, "browser_download_url": format!("{at}/garyttierney/me3/releases/download/v9.1.0/me3-linux-amd64.tar.gz")}]}).to_string().into_bytes();
    let latest = "/repos/garyttierney/me3/releases/latest".to_string();
    let (ok, out) = online(&h, vec![(latest.clone(), asset(archive.len() + 1))], &["loader", "1245620", "me3"]);
    assert!(!ok && !h.0.join(".local/share/linmods/me3/program").exists(), "{out}");
    let (ok, out) = online(&h, vec![(latest, asset(archive.len()))], &["loader", "1245620", "me3"]);
    assert!(ok && out.contains("me3 v9.1.0"), "{out}");

    assert!(!h.ok(&["conflicts", "1245620"]).contains("regulation.bin"));
    let own = h.0.join(".local/share/linmods/me3/1245620");
    let profile = || read(own.join("linmods.me3"));
    let t: toml::Value = toml::from_str(&profile()).unwrap();
    assert_eq!(t["supports"][0]["game"].as_str(), Some("eldenring"));
    assert_eq!(t["natives"][0]["path"].as_str().map(Path::new), Some(&*g.join("Game/mods/Fps.dll")));
    assert_eq!(t["packages"][0]["path"].as_str().map(Path::new), Some(&*g.join("Game/mod")));
    assert_eq!(t["packages"][1]["path"].as_str().map(Path::new), Some(&*own.join("joined")));
    assert_eq!(t["savefile"].as_str(), Some("linmods.sl2"));
    let rows = || rows_of(&fs::read(own.join("joined/regulation.bin")).unwrap());
    assert_eq!(rows(), [(1, 12), (2, 22), (3, 30), (4, 40)]);
    let out = h.ok(&["problems", "1245620"]);
    assert!(out.contains("Old: its tables (regulation.bin) stay out: they are for version 1.10.1 of the game, and yours is 1.16.1"), "{out}");
    assert!(out.contains("Cheap: Rich changes the same values and wins, for being higher in the order: Prices 1"), "{out}");
    // The order decides, and a mod that is off isn't there.
    let list = h.ok(&["scripts", "1245620"]);
    assert_eq!(list.lines().collect::<Vec<_>>(), ["Rich", "Cheap"]);
    h.ok(&["order", "1245620", "Cheap", "1"]);
    assert_eq!(rows(), [(1, 11), (2, 22), (3, 30), (4, 40)]);
    h.ok(&["scripts", "1245620", "apart"]);
    assert!(!own.join("joined").exists() && !profile().contains("joined"));
    h.ok(&["scripts", "1245620", "join"]);
    h.ok(&["disable", "1245620", "Rich"]);
    assert_eq!(rows(), [(1, 11), (2, 20), (3, 30)]);
    h.ok(&["enable", "1245620", "Rich"]);

    // Texts. The game's own come from its archives, which only the makers of the game can write: here they are already out.
    fs::write(g.join("Game/Data0.bhd"), "list").unwrap();
    let mark = format!("4 {}", fs::metadata(g.join("Game/Data0.bhd")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
    fs::create_dir_all(own.join("base/msg/engus")).unwrap();
    fs::write(own.join("base/mark"), mark).unwrap();
    fs::write(own.join("base/msg/engus/item.msgbnd.dcx"), texts(&[(1, "one"), (2, "two"), (3, "three")])).unwrap();
    put("Names.zip", &[("msg/engus/item.msgbnd.dcx", &texts(&[(1, "ONE"), (2, "two"), (3, "THREE")]))]);
    let both = own.join("joined/msg/engus/item.msgbnd.dcx");
    assert!(!both.exists());
    put("Words.zip", &[("msg/engus/item.msgbnd.dcx", &texts(&[(1, "one"), (2, "TWO"), (3, "tres")]))]);
    let got = fs::read(&both).unwrap();
    let start = got.windows(4).position(|w| w == b"DCA\0").unwrap() + 8;
    let mut plain = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&got[start..]), &mut plain).unwrap();
    let has = |s: &str| plain.windows(s.len() * 2).any(|w| w == s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
    assert!(has("ONE") && has("TWO") && has("tres") && !has("THREE"));
    let out = h.ok(&["problems", "1245620"]);
    assert!(out.contains("Names: Words changes the same values and wins, for being higher in the order: msg/engus/item GoodsName 3"), "{out}");
    assert!(!h.ok(&["conflicts", "1245620"]).contains("msgbnd"));
    // What can't be joined is said, and the game gets the one that wins.
    put("Broken.zip", &[("msg/engus/item.msgbnd.dcx", b"no")]);
    assert!(!both.exists() && own.join("joined/regulation.bin").is_file());
    assert!(h.ok(&["problems", "1245620"]).contains("Words: the game uses the msg/engus/item.msgbnd.dcx of Broken"));
    h.ok(&["disable", "1245620", "Broken"]);
    assert!(both.is_file());

    // Starting it.
    fs::copy("/bin/sleep", h.0.join("steam")).unwrap();
    let mut steam = Command::new(h.0.join("steam")).arg("60").spawn().unwrap();
    h.ok(&["play", "1245620"]);
    let called = read(h.0.join("called"));
    assert!(called.starts_with("--crash-reporting false --windows-binaries-dir ") && called.contains(" launch --game eldenring --profile "), "{called}");
    fs::write(h.0.join("broken"), "").unwrap();
    let (ok, out) = h.run(&["play", "1245620"]);
    assert!(!ok && out.contains("me3 couldn't start the game: no game here"), "{out}");
    fs::remove_file(h.0.join("broken")).unwrap();
    // The game was on another disk, and its old Windows folder is still there.
    let other = h.0.join("disk");
    fs::create_dir_all(other.join("steamapps/common")).unwrap();
    fs::rename(&g, other.join("steamapps/common/ELDEN RING")).unwrap();
    fs::rename(h.steamapps().join("appmanifest_1245620.acf"), other.join("steamapps/appmanifest_1245620.acf")).unwrap();
    fs::write(h.steamapps().join("libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{}\"\n}}\n\"1\"\n{{\n\"path\" \"{}\"\n}}\n}}\n", h.steamapps().parent().unwrap().display(), other.display())).unwrap();
    let (ok, out) = h.run(&["play", "1245620"]);
    assert!(!ok && out.contains("old Windows folder") && prefix.exists(), "{out}");
    steam.kill().unwrap();
    steam.wait().unwrap();

    // Without mods it doesn't need me3.
    for m in ["Old", "Cheap", "Rich", "Fps", "Names", "Words"] {
        h.ok(&["disable", "1245620", m]);
    }
    assert!(!own.exists());
}
