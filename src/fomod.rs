//! FOMOD installers: archives whose fomod/ModuleConfig.xml asks what to install. Only the XML
//! kind; the old C# scripts are Windows programs.

use crate::deploy::Names;
use anyhow::{Context, Result, bail};
use roxmltree::Node;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Chosen options, as (step, group, option).
pub type Choices = BTreeSet<(usize, usize, usize)>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    ExactlyOne,
    AtMostOne,
    AtLeastOne,
    All,
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Type {
    Required,
    Recommended,
    Optional,
    CouldBeUsable,
    NotUsable,
}

#[derive(Debug, Clone, PartialEq)]
enum Dep {
    All(Vec<Dep>),
    Any(Vec<Dep>),
    Flag(String, String),
    /// File in the mods folder, and whether it should be there.
    File(String, bool),
    /// Versions of the game or of the mod manager: taken as met.
    Other,
}

#[derive(Debug, Clone, PartialEq)]
struct Item {
    source: String,
    /// `None`: the same path as the source.
    destination: Option<String>,
    folder: bool,
    priority: i64,
}

#[derive(Debug, Clone)]
pub struct Opt {
    pub name: String,
    pub description: String,
    pub image: Option<String>,
    flags: Vec<(String, String)>,
    items: Vec<Item>,
    default: Type,
    patterns: Vec<(Dep, Type)>,
}

#[derive(Debug, Clone)]
pub struct Group {
    pub name: String,
    pub kind: Kind,
    pub options: Vec<Opt>,
}

#[derive(Debug, Clone)]
pub struct Step {
    pub name: String,
    visible: Option<Dep>,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone)]
pub struct Module {
    pub name: String,
    required: Vec<Item>,
    pub steps: Vec<Step>,
    conditional: Vec<(Dep, Vec<Item>)>,
}

type Flags = BTreeMap<String, String>;

// ---- reading ----------------------------------------------------------------

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|c| c.tag_name().name().eq_ignore_ascii_case(name))
}

fn children<'a>(n: Node<'a, 'a>, name: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    n.children().filter(move |c| c.tag_name().name().eq_ignore_ascii_case(name))
}

fn attr(n: Node, name: &str) -> Option<String> {
    n.attributes().find(|a| a.name().eq_ignore_ascii_case(name)).map(|a| a.value().trim().to_string())
}

fn text(n: Option<Node>) -> String {
    n.and_then(|n| n.text()).unwrap_or_default().trim().to_string()
}

/// Lists are in alphabetical order unless they say otherwise.
fn ordered<T>(mut v: Vec<T>, n: Node, name: impl Fn(&T) -> String) -> Vec<T> {
    match attr(n, "order").as_deref() {
        Some("Explicit") => {}
        Some("Descending") => v.sort_by_key(|x| std::cmp::Reverse(name(x).to_lowercase())),
        _ => v.sort_by_key(|x| name(x).to_lowercase()),
    }
    v
}

fn dep(n: Node) -> Dep {
    let list = n
        .children()
        .filter(|c| c.is_element())
        .map(|c| match c.tag_name().name().to_lowercase().as_str() {
            "flagdependency" => Dep::Flag(attr(c, "flag").unwrap_or_default(), attr(c, "value").unwrap_or_default()),
            "filedependency" => Dep::File(attr(c, "file").unwrap_or_default(), !attr(c, "state").is_some_and(|s| s.eq_ignore_ascii_case("Missing") || s.eq_ignore_ascii_case("Inactive"))),
            "dependencies" => dep(c),
            _ => Dep::Other,
        })
        .collect();
    if attr(n, "operator").is_some_and(|o| o.eq_ignore_ascii_case("Or")) { Dep::Any(list) } else { Dep::All(list) }
}

fn items(n: Option<Node>) -> Vec<Item> {
    n.into_iter()
        .flat_map(|n| n.children().filter(|c| c.is_element()).collect::<Vec<_>>())
        .filter_map(|c| {
            Some(Item {
                source: attr(c, "source").filter(|s| !s.is_empty())?,
                destination: attr(c, "destination"),
                folder: c.tag_name().name().eq_ignore_ascii_case("folder"),
                priority: attr(c, "priority").and_then(|p| p.parse().ok()).unwrap_or(0),
            })
        })
        .collect()
}

fn kind_of(name: Option<String>) -> Type {
    match name.as_deref() {
        Some("Required") => Type::Required,
        Some("Recommended") => Type::Recommended,
        Some("NotUsable") => Type::NotUsable,
        Some("CouldBeUsable") => Type::CouldBeUsable,
        _ => Type::Optional,
    }
}

fn option(n: Node) -> Opt {
    let desc = child(n, "typeDescriptor");
    let dynamic = desc.and_then(|d| child(d, "dependencyType"));
    let default = match dynamic {
        Some(d) => child(d, "defaultType"),
        None => desc.and_then(|d| child(d, "type")),
    };
    let patterns = dynamic.and_then(|d| child(d, "patterns")).into_iter().flat_map(|p| children(p, "pattern").collect::<Vec<_>>());
    Opt {
        name: attr(n, "name").unwrap_or_default(),
        description: text(child(n, "description")),
        image: child(n, "image").and_then(|i| attr(i, "path")).filter(|p| !p.is_empty()),
        flags: child(n, "conditionFlags").into_iter().flat_map(|f| children(f, "flag").collect::<Vec<_>>()).map(|f| (attr(f, "name").unwrap_or_default(), text(Some(f)))).collect(),
        items: items(child(n, "files")),
        default: kind_of(default.and_then(|t| attr(t, "name"))),
        patterns: patterns.filter_map(|p| Some((dep(child(p, "dependencies")?), kind_of(child(p, "type").and_then(|t| attr(t, "name")))))).collect(),
    }
}

fn group(n: Node) -> Group {
    let kind = match attr(n, "type").as_deref() {
        Some("SelectExactlyOne") => Kind::ExactlyOne,
        Some("SelectAtMostOne") => Kind::AtMostOne,
        Some("SelectAtLeastOne") => Kind::AtLeastOne,
        Some("SelectAll") => Kind::All,
        _ => Kind::Any,
    };
    let options = child(n, "plugins").map(|p| ordered(children(p, "plugin").map(option).collect(), p, |o: &Opt| o.name.clone())).unwrap_or_default();
    Group { name: attr(n, "name").unwrap_or_default(), kind, options }
}

fn step(n: Node) -> Step {
    let visible = child(n, "visible").map(|v| match child(v, "dependencies") {
        Some(d) => dep(d),
        None => dep(v),
    });
    let groups = child(n, "optionalFileGroups").map(|g| ordered(children(g, "group").map(group).collect(), g, |g: &Group| g.name.clone())).unwrap_or_default();
    Step { name: attr(n, "name").unwrap_or_default(), visible, groups }
}

pub fn parse(xml: &str) -> Result<Module> {
    let opt = roxmltree::ParsingOptions { allow_dtd: false, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(xml, opt)?;
    let root = doc.root_element();
    if !root.tag_name().name().eq_ignore_ascii_case("config") {
        bail!("no <config>");
    }
    let conditional = child(root, "conditionalFileInstalls").and_then(|c| child(c, "patterns"));
    Ok(Module {
        name: text(child(root, "moduleName")),
        required: items(child(root, "requiredInstallFiles")),
        steps: child(root, "installSteps").map(|s| ordered(children(s, "installStep").map(step).collect(), s, |s: &Step| s.name.clone())).unwrap_or_default(),
        conditional: conditional.into_iter().flat_map(|p| children(p, "pattern").collect::<Vec<_>>()).filter_map(|p| Some((dep(child(p, "dependencies")?), items(child(p, "files"))))).collect(),
    })
}

/// One of the folders an archive offers, for `folders`.
pub struct Folder {
    pub name: String,
    pub description: String,
    pub image: Option<String>,
    /// What to copy: path in the archive and where it goes.
    pub items: Vec<(String, String)>,
}

/// The same question for an archive without an installer that has the mod in several versions,
/// each in a folder.
pub fn folders(name: &str, list: Vec<Folder>) -> Module {
    let option = |f: Folder| Opt {
        name: f.name,
        description: f.description,
        image: f.image,
        flags: Vec::new(),
        items: f.items.into_iter().map(|(source, to)| Item { source, destination: Some(to), folder: true, priority: 0 }).collect(),
        default: Type::Optional,
        patterns: Vec::new(),
    };
    let group = Group { name: tr!("What to install", "O que instalar"), kind: Kind::AtLeastOne, options: list.into_iter().map(option).collect() };
    Module { name: name.into(), required: Vec::new(), steps: vec![Step { name: String::new(), visible: None, groups: vec![group] }], conditional: Vec::new() }
}

type Items = Vec<(String, String)>;

/// The same for versions that only one can be installed of: `always` goes in with any, and each
/// group has the name and the files of its own.
pub fn versions(name: &str, always: Items, groups: Vec<(String, Vec<(String, Items)>)>) -> Module {
    let mut m = folders(name, Vec::new());
    m.required = always.into_iter().map(|(source, to)| Item { source, destination: Some(to), folder: true, priority: 0 }).collect();
    let group = |(title, list): (String, Vec<(String, Items)>)| {
        let list = list.into_iter().map(|(name, items)| Folder { name, description: String::new(), image: None, items }).collect();
        let g = folders("", list).steps.remove(0).groups.remove(0);
        Group { name: if title.is_empty() { g.name } else { title }, kind: Kind::ExactlyOne, options: g.options }
    };
    m.steps[0].groups = groups.into_iter().map(group).collect();
    m
}

/// ModuleConfig.xml is UTF-8 or UTF-16, with or without a mark saying which.
pub fn decode(b: &[u8]) -> String {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| f(*c)).collect::<Vec<_>>());
    let s = match b {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [b'<', 0, ..] => wide(b, u16::from_le_bytes),
        _ => String::from_utf8_lossy(b).to_string(),
    };
    s.trim_start_matches('\u{feff}').to_string()
}

/// The installer of an extracted archive, and the folder its paths start from.
pub fn find(dir: &Path) -> Option<(PathBuf, Result<Module>)> {
    let mut files = Vec::new();
    crate::install::walk(dir, &mut files);
    let is = |p: Option<&Path>, name: &str| p.and_then(|p| p.file_name()).is_some_and(|n| n.eq_ignore_ascii_case(name));
    let xml = files.into_iter().filter(|f| is(Some(f), "ModuleConfig.xml") && is(f.parent(), "fomod")).min_by_key(|f| f.components().count())?;
    let base = xml.parent()?.parent()?.to_path_buf();
    let module = fs::read(&xml).map_err(anyhow::Error::from).and_then(|b| parse(&decode(&b)));
    Some((base, module.with_context(|| tr!("reading the mod's installer", "lendo o instalador do mod"))))
}

// ---- choosing ---------------------------------------------------------------

fn met(d: &Dep, flags: &Flags, has: &dyn Fn(&str) -> bool) -> bool {
    match d {
        Dep::All(v) => v.iter().all(|d| met(d, flags, has)),
        Dep::Any(v) => v.is_empty() || v.iter().any(|d| met(d, flags, has)),
        Dep::Flag(n, v) => flags.get(n).map(String::as_str).unwrap_or_default() == v,
        Dep::File(f, there) => has(&f.replace('\\', "/")) == *there,
        Dep::Other => true,
    }
}

impl Module {
    /// Flags set by the choices of the steps before `step` that are shown.
    fn flags(&self, c: &Choices, step: usize, has: &dyn Fn(&str) -> bool) -> Flags {
        let mut flags = Flags::new();
        for (s, st) in self.steps.iter().enumerate().take(step) {
            if st.visible.as_ref().is_some_and(|d| !met(d, &flags, has)) {
                continue;
            }
            for (_, g, o) in c.iter().filter(|(cs, ..)| *cs == s) {
                if let Some(o) = st.groups.get(*g).and_then(|g| g.options.get(*o)) {
                    flags.extend(o.flags.iter().cloned());
                }
            }
        }
        flags
    }

    pub fn is_visible(&self, c: &Choices, step: usize, has: &dyn Fn(&str) -> bool) -> bool {
        self.steps[step].visible.as_ref().is_none_or(|d| met(d, &self.flags(c, step, has), has))
    }

    pub fn type_of(&self, c: &Choices, (s, g, o): (usize, usize, usize), has: &dyn Fn(&str) -> bool) -> Type {
        let o = &self.steps[s].groups[g].options[o];
        let flags = self.flags(c, s, has);
        o.patterns.iter().find(|(d, _)| met(d, &flags, has)).map_or(o.default, |(_, t)| *t)
    }

    /// What the installer suggests in a step, given the choices of the steps before it.
    pub fn suggest(&self, c: &mut Choices, s: usize, has: &dyn Fn(&str) -> bool) {
        c.retain(|(cs, ..)| *cs != s);
        for (g, group) in self.steps[s].groups.iter().enumerate() {
            let types: Vec<Type> = (0..group.options.len()).map(|o| self.type_of(c, (s, g, o), has)).collect();
            let mut on: Vec<usize> = (0..types.len()).filter(|o| group.kind == Kind::All || matches!(types[*o], Type::Required | Type::Recommended)).collect();
            if on.is_empty() && matches!(group.kind, Kind::ExactlyOne | Kind::AtLeastOne) {
                on.extend((0..types.len()).find(|o| types[*o] != Type::NotUsable).or((!types.is_empty()).then_some(0)));
            }
            if matches!(group.kind, Kind::ExactlyOne | Kind::AtMostOne) {
                let first = on.iter().copied().find(|o| types[*o] == Type::Required).or(on.first().copied());
                on = first.into_iter().collect();
            }
            c.extend(on.into_iter().map(|o| (s, g, o)));
        }
    }

    /// A click on an option. Keeps the group's rule: one at a time where it asks for one, and
    /// what is required stays.
    pub fn click(&self, c: &mut Choices, at: (usize, usize, usize), has: &dyn Fn(&str) -> bool) {
        let (s, g, _) = at;
        let kind = self.steps[s].groups[g].kind;
        let ty = self.type_of(c, at, has);
        if ty == Type::NotUsable || kind == Kind::All {
            return;
        }
        let here = c.iter().filter(|(cs, cg, _)| (*cs, *cg) == (s, g)).count();
        if c.contains(&at) {
            if ty != Type::Required && !(matches!(kind, Kind::ExactlyOne | Kind::AtLeastOne) && here == 1) {
                c.remove(&at);
            }
            return;
        }
        if matches!(kind, Kind::ExactlyOne | Kind::AtMostOne) {
            c.retain(|(cs, cg, _)| (*cs, *cg) != (s, g));
        }
        c.insert(at);
    }

    /// Choices by name ("Group=Option"), for the command line, over the suggested ones.
    pub fn choose(&self, wanted: &[(String, String)], has: &dyn Fn(&str) -> bool) -> Result<Choices> {
        let mut c = Choices::new();
        let mut used = vec![false; wanted.len()];
        for (s, st) in self.steps.iter().enumerate() {
            self.suggest(&mut c, s, has);
            for (g, group) in st.groups.iter().enumerate() {
                let mine: Vec<usize> = (0..wanted.len()).filter(|i| wanted[*i].0.eq_ignore_ascii_case(&group.name)).collect();
                // Naming options replaces the suggested ones of that group.
                if !mine.is_empty() {
                    let required: Vec<usize> = (0..group.options.len()).filter(|o| self.type_of(&c, (s, g, *o), has) == Type::Required).collect();
                    c.retain(|(cs, cg, o)| (*cs, *cg) != (s, g) || required.contains(o));
                }
                for i in mine {
                    if let Some(o) = group.options.iter().position(|o| o.name.eq_ignore_ascii_case(&wanted[i].1)) {
                        used[i] = true;
                        if !c.contains(&(s, g, o)) {
                            self.click(&mut c, (s, g, o), has);
                        }
                    }
                }
            }
        }
        if let Some(i) = used.iter().position(|u| !u) {
            let (g, o) = &wanted[i];
            bail!("{}", tr!("the installer has no option {g}={o}", "o instalador não tem a opção {g}={o}"));
        }
        Ok(c)
    }

    /// Names of the chosen options, as "Group=Option".
    pub fn describe(&self, c: &Choices) -> Vec<String> {
        c.iter().map(|(s, g, o)| format!("{}={}", self.steps[*s].groups[*g].name, self.steps[*s].groups[*g].options[*o].name)).collect()
    }

    /// Copies what was chosen from the archive (`base`) to `stage`, each file where the
    /// installer puts it.
    pub fn stage(&self, c: &Choices, base: &Path, stage: &Path, has: &dyn Fn(&str) -> bool) -> Result<()> {
        let shown: Vec<bool> = (0..self.steps.len()).map(|s| self.is_visible(c, s, has)).collect();
        let flags = self.flags(c, self.steps.len(), has);
        let chosen = c.iter().filter(|(s, ..)| shown[*s]).flat_map(|(s, g, o)| &self.steps[*s].groups[*g].options[*o].items);
        let conditional = self.conditional.iter().filter(|(d, _)| met(d, &flags, has)).flat_map(|(_, i)| i);
        let mut list: Vec<&Item> = self.required.iter().chain(chosen).chain(conditional).collect();
        // The highest priority is written last.
        list.sort_by_key(|i| i.priority);
        let (mut from, mut to) = (Names::new(base), Names::new(stage));
        for i in list {
            let src = base.join(from.fit(&inside(&i.source)?));
            let dst = match &i.destination {
                None => inside(&i.source)?,
                Some(d) if !i.folder && (d.is_empty() || d.ends_with(['/', '\\'])) => inside(d)?.join(src.file_name().unwrap_or_default()),
                Some(d) => inside(d)?,
            };
            let mut files = Vec::new();
            if src.is_dir() {
                crate::install::walk(&src, &mut files);
            } else if fs::symlink_metadata(&src).is_ok_and(|m| m.is_file()) {
                files.push(src.clone());
            } else {
                bail!("{}", tr!("the installer asks for {}, which is not in the archive", "o instalador pede {}, que não está no arquivo", i.source));
            }
            for f in files {
                let rel = f.strip_prefix(&src).unwrap_or(Path::new(""));
                let rel = if rel.as_os_str().is_empty() { dst.clone() } else { dst.join(rel) };
                let out = stage.join(to.fit(&rel));
                fs::create_dir_all(out.parent().unwrap_or(stage))?;
                let _ = fs::remove_file(&out);
                if fs::hard_link(&f, &out).is_err() {
                    fs::copy(&f, &out)?;
                }
            }
        }
        Ok(())
    }
}

/// A path of the installer (with Windows separators) that stays inside its folder.
fn inside(p: &str) -> Result<PathBuf> {
    let p = p.replace('\\', "/");
    let parts: Vec<&str> = p.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    if parts.contains(&"..") || parts.first().is_some_and(|c| c.ends_with(':')) {
        bail!("{}", tr!("the installer has a path outside the mod: {p}", "o instalador tem um caminho fora do mod: {p}"));
    }
    Ok(parts.iter().collect())
}

/// The archive has an installer and nobody has chosen its options yet. Nothing was written.
pub struct Choose {
    pub module: Module,
    /// Keeps the extracted archive, which has the pictures of the options.
    pub _files: crate::install::TempDir,
    pub base: PathBuf,
}

impl std::fmt::Debug for Choose {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Choose({})", self.module.name)
    }
}

impl std::fmt::Display for Choose {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", tr!("this mod asks what to install", "este mod pergunta o que instalar"))
    }
}

impl std::error::Error for Choose {}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<config xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <moduleName>Sky</moduleName>
  <requiredInstallFiles><folder source="00 Core" destination=""/></requiredInstallFiles>
  <installSteps order="Explicit">
    <installStep name="Main"><optionalFileGroups order="Explicit">
      <group name="Size" type="SelectExactlyOne"><plugins order="Explicit">
        <plugin name="4K"><description>Big</description><image path="fomod\big.png"/><files><file source="Tex\4K.dds" destination="Textures\Sky.dds"/></files>
          <conditionFlags><flag name="big">On</flag></conditionFlags><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
        <plugin name="2K"><description/><files><file source="tex\2k.dds" destination="textures\sky.dds" priority="1"/></files><typeDescriptor><type name="Recommended"/></typeDescriptor></plugin>
      </plugins></group>
      <group name="Extras" type="SelectAny"><plugins>
        <plugin name="Z"><files/><typeDescriptor><type name="NotUsable"/></typeDescriptor></plugin>
        <plugin name="A"><files><file source="a.esp"/></files><typeDescriptor><dependencyType><defaultType name="Optional"/><patterns><pattern><dependencies><fileDependency file="Dawn.esm" state="Active"/></dependencies><type name="Required"/></pattern></patterns></dependencyType></typeDescriptor></plugin>
      </plugins></group>
    </optionalFileGroups></installStep>
    <installStep name="Only big"><visible><flagDependency flag="big" value="On"/></visible><optionalFileGroups>
      <group name="Moon" type="SelectAll"><plugins><plugin name="Moon"><files><file source="moon.esp" destination="moon.esp"/></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin></plugins></group>
    </optionalFileGroups></installStep>
  </installSteps>
  <conditionalFileInstalls><patterns><pattern><dependencies operator="And"><flagDependency flag="big" value="On"/></dependencies><files><file source="patch.esp" destination=""/></files></pattern></patterns></conditionalFileInstalls>
</config>"#;

    fn none(_: &str) -> bool {
        false
    }

    #[test]
    fn suggests_and_keeps_the_groups_rules() {
        let m = parse(XML).unwrap();
        let mut c = m.choose(&[], &none).unwrap();
        assert_eq!(m.describe(&c), ["Size=2K", "Moon=Moon"]);
        assert!(!m.is_visible(&c, 1, &none));
        m.click(&mut c, (0, 0, 1), &none);
        assert!(c.contains(&(0, 0, 1)), "one has to stay chosen");
        m.click(&mut c, (0, 0, 0), &none);
        assert!(c.contains(&(0, 0, 0)) && !c.contains(&(0, 0, 1)) && m.is_visible(&c, 1, &none));
        // Alphabetical order: A, Z. Z can't be used.
        assert_eq!(m.steps[0].groups[1].options[0].name, "A");
        m.click(&mut c, (0, 1, 1), &none);
        assert!(!c.contains(&(0, 1, 1)));
        let has = |f: &str| f == "Dawn.esm";
        assert!(m.choose(&[], &has).unwrap().contains(&(0, 1, 0)), "required by a file of the game");
        assert!(m.choose(&[("size".into(), "4k".into())], &none).unwrap().contains(&(0, 0, 0)));
        assert!(m.choose(&[("Size".into(), "8K".into())], &none).is_err());
    }

    #[test]
    fn stages_what_was_chosen() {
        let dir = std::env::temp_dir().join(format!("lin-mods-fomod-{}", std::process::id()));
        let (base, stage) = (dir.join("base"), dir.join("stage"));
        for f in ["00 core/core.esp", "Tex/4k.dds", "Tex/2K.dds", "a.esp", "moon.esp", "patch.esp"] {
            fs::create_dir_all(base.join(f).parent().unwrap()).unwrap();
            fs::write(base.join(f), f).unwrap();
        }
        let m = parse(XML).unwrap();
        let mut c = m.choose(&[], &none).unwrap();
        m.stage(&c, &base, &stage, &none).unwrap();
        assert_eq!(fs::read_to_string(stage.join("textures/sky.dds")).unwrap(), "Tex/2K.dds");
        assert!(stage.join("core.esp").is_file() && !stage.join("moon.esp").exists() && !stage.join("patch.esp").exists());
        fs::remove_dir_all(&stage).unwrap();
        m.click(&mut c, (0, 0, 0), &none);
        m.stage(&c, &base, &stage, &none).unwrap();
        assert_eq!(fs::read_to_string(stage.join("Textures/Sky.dds")).unwrap(), "Tex/4k.dds");
        assert!(stage.join("moon.esp").is_file() && stage.join("patch.esp").is_file());
        assert!(inside("..\\x").is_err() && inside("C:\\x").is_err() && inside("a\\b").is_ok());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_utf16() {
        let mut b = vec![0xff, 0xfe];
        b.extend(XML.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(parse(&decode(&b)).unwrap().name, "Sky");
        assert!(parse("<!DOCTYPE x [<!ENTITY a \"b\">]><config/>").is_err());
    }
}
