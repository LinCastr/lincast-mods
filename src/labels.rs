//! What the user writes on the mods of the list: groups (with a header that folds) and notes.
//! They change nothing in the game.

use crate::games::Game;
use crate::records::{self, Records};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Labels {
    /// In the order they show.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    /// Mod id → note.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<String, String>,
    /// Mods that stay in the version they are: no notice of a new one, and "Update all" skips them.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pinned: BTreeSet<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(default)]
    pub folded: bool,
    #[serde(default)]
    pub mods: BTreeSet<String>,
}

impl Labels {
    pub fn is_empty(&self) -> bool {
        *self == Labels::default()
    }

    pub fn group_of(&self, id: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.mods.contains(id))
    }

    fn find(&mut self, name: &str) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.name.to_lowercase() == name.to_lowercase())
    }

    /// Mods that are gone lose their labels; their groups stay.
    pub fn keep_only(&mut self, there: &BTreeSet<String>) {
        self.notes.retain(|id, _| there.contains(id));
        self.pinned.retain(|id| there.contains(id));
        self.groups.iter_mut().for_each(|g| g.mods.retain(|id| there.contains(id)));
    }
}

fn edit(game: &Game, change: impl FnOnce(&mut Labels) -> Result<()>) -> Result<()> {
    let _lock = records::lock(game.steam.appid)?;
    let mut recs: Records = records::load(game.steam.appid);
    change(&mut recs.labels)?;
    records::save(game.steam.appid, &recs)
}

fn checked(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
        bail!("{}", tr!("the name needs 1 to 40 characters", "o nome precisa ter de 1 a 40 caracteres"));
    }
    Ok(name.into())
}

/// Puts mods in a group, which is created if there is none by that name. `None`: out of any group.
pub fn set_group(game: &Game, ids: &[String], name: Option<&str>) -> Result<()> {
    let name = name.map(checked).transpose()?;
    edit(game, |l| {
        l.groups.iter_mut().for_each(|g| g.mods.retain(|m| !ids.contains(m)));
        let Some(name) = name else { return Ok(()) };
        if l.find(&name).is_none() {
            l.groups.push(Group { name: name.clone(), ..Group::default() });
        }
        if let Some(g) = l.find(&name) {
            g.mods.extend(ids.iter().cloned());
        }
        Ok(())
    })
}

pub fn rename_group(game: &Game, name: &str, new: &str) -> Result<()> {
    let new = checked(new)?;
    edit(game, |l| {
        if new.to_lowercase() != name.to_lowercase() && l.find(&new).is_some() {
            bail!("{}", tr!("there is already a group named {new}", "já existe um grupo com o nome {new}"));
        }
        if let Some(g) = l.find(name) {
            g.name = new;
        }
        Ok(())
    })
}

/// The mods stay, without a group.
pub fn delete_group(game: &Game, name: &str) -> Result<()> {
    edit(game, |l| {
        l.groups.retain(|g| g.name != name);
        Ok(())
    })
}

/// Moves a group up (-1) or down (1).
pub fn move_group(game: &Game, name: &str, by: isize) -> Result<()> {
    edit(game, |l| {
        if let Some(i) = l.groups.iter().position(|g| g.name == name)
            && let Some(j) = i.checked_add_signed(by).filter(|j| *j < l.groups.len())
        {
            l.groups.swap(i, j);
        }
        Ok(())
    })
}

pub fn fold(game: &Game, name: &str) -> Result<()> {
    edit(game, |l| {
        if let Some(g) = l.find(name) {
            g.folded = !g.folded;
        }
        Ok(())
    })
}

pub fn pin(game: &Game, ids: &[String], on: bool) -> Result<()> {
    edit(game, |l| {
        if on {
            l.pinned.extend(ids.iter().cloned());
        } else {
            l.pinned.retain(|id| !ids.contains(id));
        }
        Ok(())
    })
}

/// An empty text takes the note away.
pub fn set_note(game: &Game, id: &str, text: &str) -> Result<()> {
    let text: String = text.trim().chars().take(500).collect();
    edit(game, |l| {
        if text.is_empty() {
            l.notes.remove(id);
        } else {
            l.notes.insert(id.into(), text);
        }
        Ok(())
    })
}
