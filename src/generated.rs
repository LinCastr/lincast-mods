//! Files that mods create while the game runs (settings, caches, logs). The window compares
//! the game folder before and after a game it started, and "Restore to vanilla" sends them to
//! the trash with the rest.

use crate::deploy::{DISABLED, KEPT};
use crate::games::Game;
use crate::records::{self, Records, is_inside};
use anyhow::Result;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// How long the game has to show up after "Play".
const START: Duration = Duration::from_secs(5 * 60);
const EVERY: Duration = if cfg!(debug_assertions) { Duration::from_millis(50) } else { Duration::from_secs(5) };

pub fn files(g: &Game) -> BTreeSet<String> {
    let mut out = Vec::new();
    crate::install::walk(g.dir(), &mut out);
    out.iter().filter_map(|f| Some(f.strip_prefix(g.dir()).ok()?.to_string_lossy().to_string())).collect()
}

/// Which of the new files are the mods' doing: the ones in folders where the app put mods or
/// a loader. Never saves, nor programs (a mod copied by hand while the game was open).
fn of_mods(new: impl Iterator<Item = String>, recs: &Records) -> Vec<String> {
    let loader = recs.loader.iter();
    let files: Vec<&String> = recs.mods.iter().flat_map(|m| &m.files).chain(loader.clone().flat_map(|l| &l.files)).collect();
    let top = |f: &str| f.split_once('/').map(|(t, _)| t.to_lowercase());
    let places: BTreeSet<String> = files.iter().filter_map(|f| top(f)).chain(loader.flat_map(|l| &l.dirs).filter_map(|d| top(&format!("{d}/")))).collect();
    new.filter(|f| {
        let l = f.to_lowercase();
        top(f).is_some_and(|t| places.contains(&t))
            && !is_inside(f, DISABLED)
            && !is_inside(f, KEPT)
            && !l.split('/').any(|c| c.contains("save"))
            && ![".dll", ".exe", ".so", ".esp", ".esm", ".esl", ".pak"].iter().any(|e| l.ends_with(e))
            && !files.iter().any(|i| *i == f || is_inside(f, i))
    })
    .collect()
}

/// Waits for the game that is about to start, and records what its mods created. Runs in its
/// own thread, before the game is started.
pub struct Watch {
    game: Game,
    before: BTreeSet<String>,
    build: Option<String>,
}

impl Watch {
    pub fn new(g: &Game) -> Watch {
        Watch { game: g.clone(), before: files(g), build: g.steam.build() }
    }

    /// Waits for the game to open and close. Returns the files that are new.
    fn wait(&self) -> Vec<String> {
        let asked = Instant::now();
        while !crate::proton::running(&self.game.steam) {
            if asked.elapsed() > START {
                return Vec::new();
            }
            std::thread::sleep(EVERY);
        }
        while crate::proton::running(&self.game.steam) {
            std::thread::sleep(EVERY);
        }
        // An update of the game brings files of its own.
        if self.game.steam.build() != self.build {
            return Vec::new();
        }
        files(&self.game).difference(&self.before).cloned().collect()
    }

    pub fn record(self) -> Result<()> {
        let new = self.wait();
        let appid = self.game.steam.appid;
        let _lock = records::lock(appid)?;
        let mut recs = records::load(appid);
        let new = of_mods(new.into_iter(), &recs);
        if !new.is_empty() {
            recs.generated.extend(new);
            records::save(appid, &recs)?;
        }
        Ok(())
    }
}

/// The recorded files that are still there.
pub fn list(g: &Game) -> Vec<String> {
    let recs = records::load(g.steam.appid);
    recs.generated.into_iter().filter(|f| records::is_safe(f) && g.dir().join(f).is_file()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_mods_create_counts() {
        let recs: Records = serde_json::from_str(
            r#"{"mods":[{"name":"A","files":["BepInEx/plugins/A","top.txt"],"archive":""}],"loader":{"name":"x","files":["winhttp.dll"],"dirs":["BepInEx","UserData"]}}"#,
        )
        .unwrap();
        let new = ["BepInEx/config/a.cfg", "BepInEx/plugins/A/cache.bin", "BepInEx/plugins/Hand.dll", "BepInEx/SaveGames/1.dat", "UserData/x.cfg", "Game_Data/new.bin", "Player.log", ".lin-mods-replaced/1/x"];
        assert_eq!(of_mods(new.iter().map(|s| s.to_string()), &recs), ["BepInEx/config/a.cfg", "UserData/x.cfg"]);
    }

    #[test]
    fn waits_for_the_game_to_close() {
        let dir = std::env::temp_dir().join(format!("lin-mods-watch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Mods")).unwrap();
        std::fs::write(dir.join("Mods/old.cfg"), "").unwrap();
        std::fs::copy("/bin/sleep", dir.join("game")).unwrap();
        let steam = crate::steam::SteamGame { appid: 0xffff_fff0, name: "Fake".into(), dir: dir.clone(), other: None };
        let game = Game { steam, installed_loader: None, loader: crate::games::Loader::MelonLoader, nexus: None, def: None };
        let watch = Watch::new(&game);
        let mut child = crate::update::when_free(|| std::process::Command::new(dir.join("game")).arg("0.4").spawn()).unwrap();
        std::thread::spawn(move || child.wait());
        std::fs::write(dir.join("Mods/new.cfg"), "").unwrap();
        assert_eq!(watch.wait(), ["Mods/new.cfg"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
