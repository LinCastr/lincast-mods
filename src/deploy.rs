//! Writing to a game folder so that it can be undone. Every install goes through `Deploy`:
//! it logs each change and, unless `commit` is called, puts everything back when dropped.

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Disabled mods, out of the loader's sight.
pub const DISABLED: &str = ".lin-mods-disabled";
/// Copies of files that a newer mod replaced: `<n>/<path in the game>`.
pub const KEPT: &str = ".lin-mods-replaced";
/// Link to a folder of the Windows user, for games that read mods from there.
pub const USER: &str = ".lin-mods-user";

/// Is there anything at this path (a broken symlink counts)?
pub fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Spells paths the way the game folder already does. Windows ignores letter case and Linux
/// doesn't: without this, `bepinex/Plugins` becomes a second folder beside `BepInEx/plugins`.
pub struct Names {
    base: PathBuf,
    /// Lower-case path → how it is spelled, for paths this archive will create.
    seen: HashMap<String, PathBuf>,
}

impl Names {
    pub fn new(base: &Path) -> Self {
        Names { base: base.to_path_buf(), seen: HashMap::new() }
    }

    pub fn fit(&mut self, rel: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        let mut key = String::new();
        for c in rel.components() {
            let name = c.as_os_str();
            let lower = name.to_string_lossy().to_lowercase();
            key = format!("{key}/{lower}");
            if let Some(known) = self.seen.get(&key) {
                out = known.clone();
                continue;
            }
            let dir = self.base.join(&out);
            let found = if exists(&dir.join(name)) {
                None
            } else {
                fs::read_dir(&dir).ok().and_then(|rd| rd.flatten().map(|e| e.file_name()).find(|n| n.to_string_lossy().to_lowercase() == lower))
            };
            out.push(found.as_deref().unwrap_or(name));
            self.seen.insert(key.clone(), out.clone());
        }
        out
    }
}

enum Undo {
    /// Something this install created: a file, or a folder (removed only if empty).
    Remove(PathBuf),
    Back { from: PathBuf, to: PathBuf },
}

pub struct Deploy {
    /// Where replaced files wait until the install is committed. Inside the game folder, so
    /// moving them there is a rename.
    aside: PathBuf,
    log: Vec<Undo>,
    count: u32,
    done: bool,
}

impl Deploy {
    pub fn new(game_dir: &Path) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let aside = game_dir.join(KEPT).join(format!("undo-{}-{n}", std::process::id()));
        Deploy { aside, log: Vec::new(), count: 0, done: false }
    }

    pub fn mkdirs(&mut self, dir: &Path) -> Result<()> {
        let missing: Vec<&Path> = dir.ancestors().take_while(|d| !d.is_dir()).collect();
        for d in missing.into_iter().rev() {
            fs::create_dir(d).with_context(|| tr!("creating {}", "criando {}", d.display()))?;
            self.log.push(Undo::Remove(d.to_path_buf()));
        }
        Ok(())
    }

    fn mkparent(&mut self, p: &Path) -> Result<()> {
        p.parent().map_or(Ok(()), |d| self.mkdirs(d))
    }

    /// Moves a file or folder. Whatever is at `to` is set aside first.
    pub fn move_to(&mut self, from: &Path, to: &Path) -> Result<()> {
        if exists(to) {
            self.set_aside(to)?;
        }
        self.mkparent(to)?;
        rename(from, to).with_context(|| tr!("moving {} to {}", "movendo {} para {}", from.display(), to.display()))?;
        self.log.push(Undo::Back { from: to.to_path_buf(), to: from.to_path_buf() });
        Ok(())
    }

    /// Takes a file or folder out of the way until the end of the install. Returns where it is.
    pub fn set_aside(&mut self, p: &Path) -> Result<PathBuf> {
        self.count += 1;
        let to = self.aside.join(self.count.to_string());
        self.move_to(p, &to)?;
        Ok(to)
    }

    /// Copies a file, replacing what is there.
    pub fn copy(&mut self, src: &Path, dst: &Path) -> Result<()> {
        if exists(dst) {
            self.set_aside(dst)?;
        }
        self.mkparent(dst)?;
        // Logged first: a copy that fails halfway leaves a partial file.
        self.log.push(Undo::Remove(dst.to_path_buf()));
        fs::copy(src, dst).with_context(|| tr!("copying to {}", "copiando para {}", dst.display()))?;
        Ok(())
    }

    /// Copies a file or folder, skipping symlinks and special files (see `install::walk`).
    pub fn copy_tree(&mut self, src: &Path, dst: &Path) -> Result<()> {
        let t = fs::symlink_metadata(src)?.file_type();
        if t.is_dir() {
            self.mkdirs(dst)?;
            for e in fs::read_dir(src)? {
                let e = e?;
                self.copy_tree(&e.path(), &dst.join(e.file_name()))?;
            }
        } else if t.is_file() {
            self.copy(src, dst)?;
        }
        Ok(())
    }

    /// Makes `at` a link to a folder.
    pub fn link(&mut self, to: &Path, at: &Path) -> Result<()> {
        if exists(at) {
            self.set_aside(at)?;
        }
        std::os::unix::fs::symlink(to, at).with_context(|| tr!("creating {}", "criando {}", at.display()))?;
        self.log.push(Undo::Remove(at.to_path_buf()));
        Ok(())
    }

    /// Keeps the changes and deletes the replaced files.
    pub fn commit(mut self) {
        self.done = true;
        let _ = fs::remove_dir_all(&self.aside);
        if let Some(kept) = self.aside.parent() {
            let _ = fs::remove_dir(kept);
        }
    }
}

impl Drop for Deploy {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        for u in self.log.drain(..).rev() {
            let r = match &u {
                Undo::Remove(p) if p.is_dir() && !p.is_symlink() => fs::remove_dir(p),
                Undo::Remove(p) => fs::remove_file(p),
                Undo::Back { from, to } => rename(from, to),
            };
            if let Err(e) = r
                && e.kind() != ErrorKind::NotFound
            {
                let p = match &u {
                    Undo::Remove(p) => p,
                    Undo::Back { from, .. } => from,
                };
                crate::log::line(&format!("undoing an install, {}: {e}", p.display()));
            }
        }
    }
}

/// Rename that also works when a folder inside the game is a link to another drive.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            copy_all(from, to)?;
            if from.is_dir() { fs::remove_dir_all(from) } else { fs::remove_file(from) }
        }
        r => r,
    }
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    let t = fs::symlink_metadata(from)?.file_type();
    if t.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    } else if t.is_dir() {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to)?;
        // Saves are listed by date.
        if let (Ok(time), Ok(f)) = (fs::metadata(from).and_then(|m| m.modified()), fs::File::options().write(true).open(to)) {
            let _ = f.set_modified(time);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("lin-mods-deploy-{name}-{}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    /// Every path under `dir`, with file contents.
    fn tree(dir: &Path) -> Vec<(PathBuf, Option<String>)> {
        let mut out = Vec::new();
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.push((p.clone(), None));
                out.extend(tree(&p));
            } else {
                out.push((p.clone(), fs::read_to_string(&p).ok()));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn names_follow_the_disk() {
        let b = base("names");
        fs::create_dir_all(b.join("BepInEx/plugins")).unwrap();
        fs::write(b.join("BepInEx/plugins/Cool.dll"), "").unwrap();
        let mut n = Names::new(&b);
        assert_eq!(n.fit(Path::new("bepinex/PLUGINS/cool.DLL")), Path::new("BepInEx/plugins/Cool.dll"));
        // Not on disk yet: the first spelling wins.
        assert_eq!(n.fit(Path::new("BepInEx/plugins/New/a")), Path::new("BepInEx/plugins/New/a"));
        assert_eq!(n.fit(Path::new("BepInEx/plugins/new/b")), Path::new("BepInEx/plugins/New/b"));
        fs::remove_dir_all(b).unwrap();
    }

    #[test]
    fn rollback_restores_everything() {
        let b = base("undo");
        let (game, src) = (b.join("game"), b.join("src"));
        fs::create_dir_all(game.join("Mods/Old")).unwrap();
        fs::create_dir_all(&src).unwrap();
        fs::write(game.join("Mods/Old/x"), "old").unwrap();
        fs::write(game.join("a.dll"), "1").unwrap();
        fs::write(src.join("f"), "new").unwrap();
        let before = tree(&game);
        {
            let mut d = Deploy::new(&game);
            d.copy(&src.join("f"), &game.join("a.dll")).unwrap();
            d.copy(&src.join("f"), &game.join("a.dll")).unwrap();
            d.copy(&src.join("f"), &game.join("deep/er/file")).unwrap();
            d.set_aside(&game.join("Mods/Old")).unwrap();
            d.copy_tree(&src, &game.join("Mods/Old")).unwrap();
            assert_ne!(tree(&game), before);
        }
        assert_eq!(tree(&game), before);
        fs::remove_dir_all(b).unwrap();
    }

    #[test]
    fn commit_keeps_the_new_files() {
        let b = base("commit");
        fs::write(b.join("a"), "1").unwrap();
        fs::write(b.join("src"), "2").unwrap();
        let mut d = Deploy::new(&b);
        d.copy(&b.join("src"), &b.join("a")).unwrap();
        d.commit();
        assert_eq!(fs::read_to_string(b.join("a")).unwrap(), "2");
        assert!(!b.join(KEPT).exists());
        fs::remove_dir_all(b).unwrap();
    }
}
