//! Lists of Wabbajack (.wabbajack): how to make a whole setup of Mod Organizer from files that
//! are downloaded from where they are. The app makes the same mods, in the same order, in a
//! profile of the game, without Mod Organizer.

use crate::bsa;
use crate::fetch::{self, Expected};
use crate::games::{Game, Loader};
use crate::install::{self, TempDir};
use crate::records::{self, is_safe};
use crate::{downloads, nexus, plugins, profiles, sets};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::hash::Hasher;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

// ---- The file ----------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawList {
    #[serde(default)]
    archives: Vec<RawArchive>,
    #[serde(default)]
    directives: Vec<RawDirective>,
    game_type: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawArchive {
    hash: String,
    #[serde(default)]
    name: String,
    size: u64,
    state: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawDirective {
    #[serde(rename = "$type")]
    kind: String,
    #[serde(default)]
    hash: String,
    #[serde(default)]
    to: String,
    archive_hash_path: Option<Vec<String>>,
    #[serde(rename = "SourceDataID")]
    source_data_id: Option<String>,
    #[serde(rename = "PatchID")]
    patch_id: Option<String>,
    #[serde(rename = "TempID")]
    temp_id: Option<String>,
}

/// Where an archive comes from.
#[derive(Debug, Clone, PartialEq)]
enum From {
    Nexus { domain: String, mod_id: u64, file_id: u64 },
    Http(String),
    /// Wabbajack's own server, in pieces.
    Cdn(String),
    /// A file of the game itself.
    Game(String),
    /// Sites that only a browser gets through: its address and what the list says about it.
    Hand(String),
}

#[derive(Debug, Clone)]
struct Archive {
    hash: u64,
    name: String,
    size: u64,
    from: From,
}

#[derive(Debug, Clone, PartialEq)]
enum Make {
    /// Written in the list; `true`: with paths to be changed to the ones of this computer.
    Inline(String, bool),
    /// Out of an archive (or of one inside it), maybe with a patch.
    Take { archive: u64, path: Vec<String>, patch: Option<String> },
}

#[derive(Debug, Clone)]
struct Item {
    /// Position in `mods`.
    owner: usize,
    /// In the game folder.
    rel: String,
    hash: u64,
    make: Make,
    /// A texture that Wabbajack would resize: the app uses it as it is.
    texture: bool,
}

#[derive(Debug, Clone)]
pub struct List {
    file: PathBuf,
    pub name: String,
    pub author: String,
    pub version: String,
    /// The game, as the Nexus calls it.
    pub domain: String,
    archives: HashMap<u64, Archive>,
    /// Names of the mods, the one that wins last.
    mods: Vec<String>,
    items: Vec<Item>,
    /// Files of the Mod Organizer profile, by lower-case name.
    profile: BTreeMap<String, Make>,
    /// Files the app doesn't know how to make.
    impossible: Vec<String>,
}

fn hash_of(text: &str) -> Result<u64> {
    let b = base64::engine::general_purpose::STANDARD.decode(text)?;
    Ok(u64::from_le_bytes(b.as_slice().try_into().context("hash")?))
}

/// The name of a type, without what older versions put after it.
fn kind_of(t: &str) -> &str {
    t.split([',', '+']).next().unwrap_or(t).trim()
}

pub fn domain_of(game: &str) -> String {
    match game.to_lowercase().as_str() {
        "falloutnewvegas" => "newvegas".into(),
        "skyrimvr" => "skyrimspecialedition".into(),
        "fallout4vr" => "fallout4".into(),
        "sims4" => "thesims4".into(),
        "moddingtools" => "site".into(),
        g => g.into(),
    }
}

fn source(v: &serde_json::Value) -> From {
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let number = |k: &str| v[k].as_u64().unwrap_or(0);
    match kind_of(v["$type"].as_str().unwrap_or_default()) {
        "NexusDownloader" | "Nexus" => From::Nexus { domain: domain_of(&text("GameName")), mod_id: number("ModID"), file_id: number("FileID") },
        "HttpDownloader" | "HTTPDownloader" | "Http" => From::Http(text("Url")),
        "WabbajackCDNDownloader" | "WabbajackCDN" => From::Cdn(text("Url")),
        "GameFileSourceDownloader" | "GameFileSource" => From::Game(text("GameFile").replace('\\', "/")),
        _ => From::Hand([text("Url"), text("Prompt")].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ")),
    }
}

pub fn is_list(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wabbajack"))
}

fn open(p: &Path) -> Result<zip::ZipArchive<fs::File>> {
    zip::ZipArchive::new(fs::File::open(p).with_context(|| tr!("opening {}", "abrindo {}", p.display()))?).context(tr!("this is not a Wabbajack list", "isto não é uma lista do Wabbajack"))
}

fn part(zip: &mut zip::ZipArchive<fs::File>, name: &str) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    zip.by_name(name).with_context(|| tr!("the list is damaged: {name} is missing", "a lista está com defeito: falta {name}"))?.read_to_end(&mut b)?;
    Ok(b)
}

/// Where the files that aren't of a mod go.
const GAME_FILES: &str = "Game files";
const OVERWRITE: &str = "Overwrite";

pub fn read(file: &Path) -> Result<List> {
    let mut zip = open(file)?;
    let raw: RawList = serde_json::from_reader(BufReader::new(zip.by_name("modlist").context(tr!("this is not a Wabbajack list", "isto não é uma lista do Wabbajack"))?))?;
    let domain = domain_of(&raw.game_type);
    let mut archives = HashMap::new();
    for a in &raw.archives {
        let hash = hash_of(&a.hash)?;
        // The name becomes a file: never a path.
        let name = a.name.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
        let name = if install::is_plain_name(&name) { name } else { format!("{hash:016x}") };
        archives.insert(hash, Archive { hash, name, size: a.size, from: source(&a.state) });
    }

    // The profile says which mods are on, and in which order.
    let parts = |to: &str| to.replace('\\', "/").split('/').map(String::from).collect::<Vec<_>>();
    let mut profiles: BTreeMap<String, BTreeMap<String, Make>> = BTreeMap::new();
    let mut ini = None;
    let mut unknown = Vec::new();
    let mut all = Vec::new();
    let mut packed: HashMap<String, String> = HashMap::new();
    for d in raw.directives {
        let to = parts(&d.to);
        let make = match kind_of(&d.kind) {
            "InlineFile" | "RemappedInlineFile" => Some(Make::Inline(d.source_data_id.context("SourceDataID")?, kind_of(&d.kind) != "InlineFile")),
            "FromArchive" | "PatchedFromArchive" | "TransformedTexture" => {
                let mut p = d.archive_hash_path.context("ArchiveHashPath")?.into_iter();
                Some(Make::Take { archive: hash_of(&p.next().context("ArchiveHashPath")?)?, path: p.collect(), patch: d.patch_id })
            }
            "CreateBSA" => {
                if let (Some(id), [m, name, ..]) = (d.temp_id, to.as_slice())
                    && m.eq_ignore_ascii_case("mods")
                {
                    packed.insert(id.to_lowercase(), name.clone());
                }
                continue;
            }
            // Notes of Mod Organizer about the downloads.
            "ArchiveMeta" | "PropertyFile" | "IgnoredDirectly" => continue,
            _ => None,
        };
        let Some(make) = make else {
            unknown.push(to);
            continue;
        };
        match to.as_slice() {
            [p, name, f] if p.eq_ignore_ascii_case("profiles") => {
                profiles.entry(name.clone()).or_default().insert(f.to_lowercase(), make);
            }
            [f] if f.eq_ignore_ascii_case("ModOrganizer.ini") => ini = Some(make),
            _ => all.push((to, d.hash, kind_of(&d.kind) == "TransformedTexture", make)),
        }
    }
    let inline = |zip: &mut zip::ZipArchive<fs::File>, m: &Make| match m {
        Make::Inline(id, _) => part(zip, id).map(|b| String::from_utf8_lossy(&b).to_string()),
        _ => Err(anyhow!("inline")),
    };
    // The one that Mod Organizer would open.
    let chosen = ini.and_then(|m| inline(&mut zip, &m).ok()).and_then(|t| {
        let v = t.lines().find_map(|l| l.trim().strip_prefix("selected_profile="))?.trim().to_string();
        Some(v.strip_prefix("@ByteArray(").and_then(|v| v.strip_suffix(')')).unwrap_or(&v).to_string())
    });
    let profile = chosen.and_then(|c| profiles.remove(&c)).or_else(|| profiles.into_values().find(|p| p.contains_key("modlist.txt"))).unwrap_or_default();
    let order = profile.get("modlist.txt").with_context(|| tr!("the list has no profile of Mod Organizer", "a lista não tem um perfil do Mod Organizer"))?;
    let text = inline(&mut zip, order)?;
    // In the file, the one that wins is at the top.
    let on: Vec<String> = text.lines().filter_map(|l| l.trim_end().strip_prefix('+')).map(String::from).rev().collect();

    // Files that would be in a .bsa come first: loose ones always win over them.
    let archived = |m: &str| tr!("{m} (archives)", "{m} (arquivos)");
    let mods: Vec<String> = on.iter().map(|m| archived(m)).chain([GAME_FILES.to_string()]).chain(on.iter().cloned()).chain([OVERWRITE.to_string()]).collect();
    let place: HashMap<String, usize> = mods.iter().enumerate().map(|(i, m)| (m.to_lowercase(), i)).collect();
    // Mods' own folder ("Data") is added when the game is known.
    let locate = |to: &[String]| -> Option<(usize, String)> {
        let (first, rest) = to.split_first()?;
        let find = |name: &str, rel: &[String]| Some((*place.get(&name.to_lowercase())?, rel.join("/")));
        match first.to_lowercase().as_str() {
            "mods" => match rest {
                [_, f] if f.eq_ignore_ascii_case("meta.ini") => None,
                // Of the plugin that puts files beside the game's program.
                [m, r, rel @ ..] if r.eq_ignore_ascii_case("root") && !rel.is_empty() => find(m, rel),
                [m, rel @ ..] if !rel.is_empty() => find(m, rel).map(|(i, r)| (i, format!("{DATA}/{r}"))),
                _ => None,
            },
            "temp_bsa_files" => {
                let (id, rel) = rest.split_first()?;
                find(&archived(packed.get(&id.to_lowercase())?), rel).map(|(i, r)| (i, format!("{DATA}/{r}")))
            }
            "overwrite" => match rest {
                [r, rel @ ..] if r.eq_ignore_ascii_case("root") && !rel.is_empty() => find(OVERWRITE, rel),
                rel => find(OVERWRITE, rel).map(|(i, r)| (i, format!("{DATA}/{r}"))),
            },
            "stock game" | "stockgame" | "stock folder" | "stock game folder" | "game root" | "root" => find(GAME_FILES, rest),
            _ => None,
        }
    };
    let impossible = unknown.iter().filter(|to| locate(to).is_some()).map(|to| to.join("/")).collect();
    let mut items = Vec::new();
    for (to, hash, texture, make) in all {
        let Some((owner, rel)) = locate(&to) else { continue };
        // A copy of the game's own files, unchanged.
        if owner == on.len()
            && let Make::Take { archive, patch: None, .. } = &make
            && archives.get(archive).is_some_and(|a| matches!(a.from, From::Game(_)))
        {
            continue;
        }
        if !is_safe(&rel) {
            bail!("{}", tr!("the list has a path that leaves the game folder: {rel}", "a lista tem um caminho que sai da pasta do jogo: {rel}"));
        }
        items.push(Item { owner, rel, hash: hash_of(&hash)?, make, texture });
    }
    Ok(List { file: file.to_path_buf(), name: raw.name, author: raw.author, version: raw.version, domain, archives, mods, items, profile, impossible })
}

/// Stands for the game's folder of mods until the game is known.
const DATA: &str = "\u{1}";

impl List {
    /// The archives it needs, without the ones that are only for Mod Organizer and its tools.
    fn needed(&self) -> Vec<&Archive> {
        let used: BTreeSet<u64> = self.items.iter().filter_map(|i| if let Make::Take { archive, .. } = &i.make { Some(*archive) } else { None }).collect();
        used.iter().filter_map(|h| self.archives.get(h)).collect()
    }

    /// What is still to be downloaded: how many files and how many bytes.
    pub fn missing(&self) -> (usize, u64) {
        let left: Vec<u64> = self.needed().into_iter().filter(|a| !matches!(a.from, From::Game(_)) && !is_kept(a)).map(|a| a.size).collect();
        (left.len(), left.iter().sum())
    }

    pub fn mod_count(&self) -> usize {
        self.items.iter().map(|i| i.owner).collect::<BTreeSet<_>>().len()
    }

    /// What the user should know before it starts.
    pub fn describe(&self) -> String {
        let (n, size) = self.missing();
        let mut t = tr!("{} mods, in a new profile. {n} files to download ({}).", "{} mods, num perfil novo. {n} arquivos para baixar ({}).", self.mod_count(), size_text(size));
        let hand = self.needed().iter().filter(|a| matches!(a.from, From::Hand(_)) && !is_kept(a)).count();
        if hand > 0 {
            t += &tr!(" You download {hand} of them with the browser: the app shows which.", " {hand} deles você baixa com o navegador: o app mostra quais.");
        }
        t += "\n\n";
        t += &tr!("It needs about three times that much free space while it installs.", "Precisa de umas três vezes esse espaço livre enquanto instala.");
        let textures = self.items.iter().filter(|i| i.texture).count();
        if textures > 0 {
            t += &tr!(" {textures} textures stay in their original size, instead of the smaller one the list asks for.", " {textures} texturas ficam no tamanho original, em vez do menor que a lista pede.");
        }
        if !self.impossible.is_empty() {
            t += "\n\n";
            t += &tr!("Files the app can't make, which will be missing: {}. For this list, use Jackify: it follows Wabbajack exactly.", "Arquivos que o app não sabe fazer, e que vão faltar: {}. Para esta lista, use o Jackify: ele segue o Wabbajack à risca.", self.impossible.len());
        }
        t
    }
}

pub fn size_text(n: u64) -> String {
    if n >= 1 << 30 { format!("{:.1} GB", n as f64 / (1u64 << 30) as f64) } else { format!("{:.0} MB", (n as f64 / (1 << 20) as f64).ceil()) }
}

// ---- The downloads -------------------------------------------------------------

/// Where the archives of the lists are. The ones downloaded by hand go here too.
pub fn store() -> PathBuf {
    downloads::dir().join("wabbajack")
}

struct Hashing(twox_hash::XxHash64);

impl Write for Hashing {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.write(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn hash_file(p: &Path) -> Result<u64> {
    let mut h = Hashing(twox_hash::XxHash64::with_seed(0));
    std::io::copy(&mut fs::File::open(p)?, &mut h)?;
    Ok(h.0.finish())
}

fn hash_bytes(b: &[u8]) -> u64 {
    twox_hash::XxHash64::oneshot(0, b)
}

/// A list has a hundred gigabytes: what was checked once isn't read whole again.
fn mark(p: &Path) -> PathBuf {
    let mut m = p.as_os_str().to_os_string();
    m.push(".checked");
    m.into()
}

fn is_marked(p: &Path, a: &Archive) -> bool {
    fs::metadata(p).is_ok_and(|m| m.len() == a.size) && fs::read_to_string(mark(p)).is_ok_and(|t| t.trim() == format!("{:016x}", a.hash))
}

fn is_kept(a: &Archive) -> bool {
    is_marked(&store().join(&a.name), a)
}

/// The file, when it is here and is the right one.
fn kept(a: &Archive) -> Option<PathBuf> {
    let dir = store();
    let at = dir.join(&a.name);
    if is_marked(&at, a) {
        return Some(at);
    }
    // One downloaded by hand may have come with another name.
    let same_size = fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == a.size));
    let found = std::iter::once(at.clone()).filter(|p| p.is_file()).chain(same_size).find(|p| fs::metadata(p).is_ok_and(|m| m.len() == a.size) && hash_file(p).is_ok_and(|h| h == a.hash))?;
    if found != at {
        fs::rename(&found, &at).ok()?;
    }
    let _ = fs::write(mark(&at), format!("{:016x}", a.hash));
    Some(at)
}

/// The game's file, from the copy kept when a mod has replaced it.
fn game_file(g: &Game, rel: &str) -> Option<PathBuf> {
    if !is_safe(rel) {
        return None;
    }
    let real = crate::deploy::Names::new(g.dir()).fit(Path::new(rel));
    let original = records::load(g.steam.appid).originals.get(&real.to_string_lossy().to_string()).filter(|k| is_safe(k)).map(|k| g.dir().join(k));
    original.into_iter().chain([g.dir().join(real)]).find(|p| p.is_file())
}

fn cdn(url: &str, to: &Path, size: u64, step: &dyn Fn(u64)) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Part {
        index: u64,
        offset: u64,
        size: u64,
        hash: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Definition {
        parts: Vec<Part>,
    }
    let mut url = url.to_string();
    for (old, new) in [("wabbajack.b-cdn.net", "authored-files.wabbajack.org"), ("wabbajack-mirror.b-cdn.net", "mirror.wabbajack.org"), ("wabbajack-patches.b-cdn.net", "patches.wabbajack.org")] {
        url = url.replace(&format!("//{old}/"), &format!("//{new}/"));
    }
    let get = |path: &str, limit: u64| -> Result<Vec<u8>> {
        let r = fetch::agent().get(&format!("{url}/{path}")).call().map_err(|e| anyhow!(nexus::redact(&e.to_string())))?;
        let mut b = Vec::new();
        r.into_reader().take(limit).read_to_end(&mut b)?;
        Ok(b)
    };
    let mut text = Vec::new();
    flate2::read::GzDecoder::new(&get("definition.json.gz", 64 << 20)?[..]).take(256 << 20).read_to_end(&mut text)?;
    let mut d: Definition = serde_json::from_slice(&text)?;
    d.parts.sort_by_key(|p| p.offset);
    let part = fetch::part(to);
    let mut f = fs::OpenOptions::new().create(true).append(true).open(&part)?;
    // What arrived before stays, up to the last whole piece.
    let mut have = f.metadata()?.len();
    let whole = d.parts.iter().map(|p| p.offset).filter(|o| *o <= have).max().unwrap_or(0);
    if have != size {
        f.set_len(whole)?;
        have = whole;
    }
    for p in d.parts.iter().filter(|p| p.offset >= have) {
        let b = get(&format!("parts/{}", p.index), p.size + 1)?;
        if b.len() as u64 != p.size || hash_bytes(&b) != hash_of(&p.hash)? {
            bail!("{}", tr!("the file arrived damaged; download it again", "o arquivo chegou com defeito; baixe de novo"));
        }
        f.write_all(&b)?;
        step(p.offset + p.size);
    }
    fs::rename(part, to)?;
    Ok(())
}

/// A list of the gallery, downloaded once.
pub fn fetch_list(url: &str, title: &str, size: u64, hash: &str, step: &dyn Fn(u64)) -> Result<PathBuf> {
    let plain: String = title.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(80).collect();
    let hash = hash_of(hash)?;
    let on_cdn = url.starts_with("https://authored-files.wabbajack.org/") || url.contains(".b-cdn.net/");
    let from = if on_cdn { From::Cdn(url.into()) } else { From::Http(url.into()) };
    let list = Archive { hash, name: format!("{}-{hash:016x}.wabbajack", plain.trim()), size, from };
    fs::create_dir_all(store())?;
    match kept(&list) {
        Some(p) => Ok(p),
        None => download(&list, None, step),
    }
}

fn download(a: &Archive, key: Option<&str>, step: &dyn Fn(u64)) -> Result<PathBuf> {
    let at = store().join(&a.name);
    let want = Expected { size: Some(a.size), ..Default::default() };
    match &a.from {
        From::Nexus { domain, mod_id, file_id } => {
            let link = nexus::NxmLink { domain: domain.clone(), mod_id: *mod_id, file_id: *file_id, key: None, expires: None };
            let key = key.with_context(|| tr!("the Nexus API key is missing: see Settings", "falta a chave da API do Nexus: veja em Configurações"))?;
            fetch::file(&nexus::address(&link, key)?, &at, &want, &|| true, &mut |n, _| step(n))?;
        }
        From::Http(url) if url.starts_with("https://") || url.starts_with("http://") => fetch::file(url, &at, &want, &|| true, &mut |n, _| step(n))?,
        From::Cdn(url) => cdn(url, &at, a.size, step)?,
        _ => bail!("{}", tr!("it has to be downloaded with the browser", "precisa ser baixado com o navegador")),
    }
    kept(a).with_context(|| {
        // Not the file of the list: the author of the mod put another one in its place.
        let _ = fs::remove_file(&at);
        tr!("the site has another file now: the list needs an update from its author", "o site tem outro arquivo agora: a lista precisa ser atualizada pelo autor")
    })
}

/// Files that the user has to put in `store()`: name and where to get each.
#[derive(Debug)]
pub struct ByHand(pub Vec<(String, String)>);

impl std::fmt::Display for ByHand {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let list: Vec<String> = self.0.iter().map(|(n, u)| format!("{n}\n  {u}")).collect();
        write!(f, "{}", tr!("Download these with the browser, put them in {} and import the list again:\n{}", "Baixe estes com o navegador, ponha em {} e importe a lista de novo:\n{}", store().display(), list.join("\n")))
    }
}

impl std::error::Error for ByHand {}

fn gather(g: &Game, l: &List, step: &dyn Fn(String)) -> Result<HashMap<u64, PathBuf>> {
    fs::create_dir_all(store())?;
    let key = nexus::load_key();
    let needed = l.needed();
    let premium = needed.iter().any(|a| matches!(a.from, From::Nexus { .. }) && !is_kept(a)) && key.as_deref().is_some_and(|k| nexus::validate(k).is_ok_and(|(_, p)| p));
    let (mut out, mut hand, mut failed) = (HashMap::new(), Vec::new(), Vec::new());
    for (n, a) in needed.iter().enumerate() {
        let say = |done: u64| step(tr!("Downloading {} ({}/{}, {}%)…", "Baixando {} ({}/{}, {}%)…", a.name, n + 1, needed.len(), (done * 100).checked_div(a.size).unwrap_or(0).min(100)));
        if let From::Game(rel) = &a.from {
            match game_file(g, rel).filter(|p| hash_file(p).is_ok_and(|h| h == a.hash)) {
                Some(p) => drop(out.insert(a.hash, p)),
                None => failed.push(tr!("{rel}: the game's file isn't the one the list was made for (another version, language or edition)", "{rel}: o arquivo do jogo não é o que a lista espera (outra versão, idioma ou edição)")),
            }
            continue;
        }
        step(tr!("Checking {} ({}/{})…", "Conferindo {} ({}/{})…", a.name, n + 1, needed.len()));
        if let Some(p) = kept(a) {
            out.insert(a.hash, p);
            continue;
        }
        match &a.from {
            From::Hand(url) => hand.push((a.name.clone(), url.clone())),
            // Free accounts download with the site's button.
            From::Nexus { domain, mod_id, file_id } if !premium => hand.push((a.name.clone(), format!("https://www.nexusmods.com/{domain}/mods/{mod_id}?tab=files&file_id={file_id}"))),
            _ => match download(a, key.as_deref(), &say) {
                Ok(p) => drop(out.insert(a.hash, p)),
                Err(e) => failed.push(format!("{}: {e:#}", a.name)),
            },
        }
    }
    if !failed.is_empty() {
        bail!("{}", tr!("nothing was installed. These files are missing:\n{}", "nada foi instalado. Faltam estes arquivos:\n{}", failed.join("\n")));
    }
    if !hand.is_empty() {
        return Err(ByHand(hand).into());
    }
    Ok(out)
}

// ---- Making the files -----------------------------------------------------------

/// A file that came out of an archive.
enum Got<'a> {
    File(&'a Path),
    Bytes(Vec<u8>),
}

/// Takes files out of an archive, or of archives inside it. `wanted`: the path in each level, and
/// a number to say which it is. `put` gets the last flag when the bytes may differ a little.
fn take(at: &Path, wanted: &[(&[String], usize)], work: &Path, put: &mut dyn FnMut(usize, Got, bool) -> Result<()>) -> Result<()> {
    let key = |p: &str| p.replace('\\', "/").to_lowercase();
    let (whole, inside): (Vec<_>, Vec<_>) = wanted.iter().partition(|(p, _)| p.is_empty());
    for (_, i) in whole {
        put(i, Got::File(at), false)?;
    }
    if inside.is_empty() {
        return Ok(());
    }
    if bsa::is_archive(&at.to_string_lossy()) {
        let mut a = bsa::Archive::open(at).with_context(|| at.display().to_string())?;
        for (p, i) in inside {
            let [p] = p else { bail!("archive in a .bsa") };
            put(i, Got::Bytes(a.read(p)?), a.is_rebuilt(p))?;
        }
        return Ok(());
    }
    let dir = TempDir::within(work)?;
    install::extract(at, &dir.0)?;
    let mut files = Vec::new();
    install::walk(&dir.0, &mut files);
    let files: HashMap<String, PathBuf> = files.into_iter().filter_map(|f| Some((key(&f.strip_prefix(&dir.0).ok()?.to_string_lossy()), f))).collect();
    let mut by_file: BTreeMap<String, Vec<(&[String], usize)>> = BTreeMap::new();
    for (p, i) in inside {
        by_file.entry(key(&p[0])).or_default().push((&p[1..], i));
    }
    for (name, list) in by_file {
        let f = files.get(&name).with_context(|| tr!("{name} isn't in {}", "{name} não está em {}", at.display()))?;
        take(f, &list, work, put)?;
    }
    Ok(())
}

/// Applies a patch of Octodiff, or of bsdiff in older lists.
fn patched(old: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    let Some(p) = patch.strip_prefix(b"OCTODELTA\x01") else { return crate::curated::bspatch(old, patch) };
    let end = || anyhow!("the patch ends too early");
    // The name of the hash and the hash: the list has its own.
    let name = *p.first().ok_or_else(end)? as usize;
    let p = p.get(1 + name..).ok_or_else(end)?;
    let len = u32::from_le_bytes(p.get(..4).ok_or_else(end)?.try_into()?) as usize;
    let mut p = p.get(4..).and_then(|p| p.get(len..)).and_then(|p| p.strip_prefix(b">>>")).ok_or_else(end)?;
    let mut out = Vec::new();
    while let Some((op, rest)) = p.split_first() {
        let mut at = 0;
        let mut long = || -> Result<usize> {
            let b = rest.get(at..at + 8).ok_or_else(end)?;
            at += 8;
            Ok(usize::try_from(i64::from_le_bytes(b.try_into()?))?)
        };
        match op {
            0x60 => {
                let (from, n) = (long()?, long()?);
                out.extend(old.get(from..from.saturating_add(n)).ok_or_else(end)?);
                p = &rest[16..];
            }
            0x80 => {
                let n = long()?;
                out.extend(rest.get(8..8usize.saturating_add(n)).ok_or_else(end)?);
                p = &rest[8 + n..];
            }
            _ => bail!("unknown command in the patch"),
        }
    }
    Ok(out)
}

/// Changes the marks that stand for paths. Mod Organizer's folders are the game's own here.
fn remapped(text: &str, g: &Game) -> String {
    let game = format!("Z:{}", g.dir().display());
    let mut t = text.to_string();
    for (style, sep) in [("BACK", "\\"), ("DOUBLE_BACK", "\\\\"), ("FORWARD", "/")] {
        let (root, mods) = (game.replace('/', sep), g.mods_rel().replace('/', sep));
        let mark = |what: &str| format!("{{--||{what}_PATH_MAGIC_{style}||--}}");
        // "<MO2>\mods\<mod>\x" is "<game>\Data\x".
        let folder = format!("{}{sep}mods{sep}", mark("MO2"));
        while let Some(i) = t.find(&folder) {
            let rest = &t[i + folder.len()..];
            let name = rest.find(['\\', '/', '"', '\r', '\n']).unwrap_or(rest.len());
            t = format!("{}{root}{sep}{mods}{}", &t[..i], &rest[name..]);
        }
        for what in ["GAME", "MO2", "DOWNLOAD"] {
            t = t.replace(&mark(what), &root);
        }
    }
    t
}

/// Makes every file in `out`, named by its position in the list.
fn build(g: &Game, l: &List, archives: &HashMap<u64, PathBuf>, work: &Path, out: &Path, step: &dyn Fn(String)) -> Result<()> {
    let mut zip = open(&l.file)?;
    let mut by_archive: BTreeMap<u64, Vec<(&[String], usize)>> = BTreeMap::new();
    for (i, item) in l.items.iter().enumerate() {
        match &item.make {
            Make::Inline(id, remap) => {
                let b = part(&mut zip, id)?;
                let b = match std::str::from_utf8(&b) {
                    Ok(t) if *remap => remapped(t, g).into_bytes(),
                    _ => b,
                };
                fs::write(out.join(i.to_string()), b)?;
            }
            Make::Take { archive, path, .. } => by_archive.entry(*archive).or_default().push((path, i)),
        }
    }
    let total = by_archive.len();
    for (n, (hash, wanted)) in by_archive.into_iter().enumerate() {
        let a = &l.archives[&hash];
        step(tr!("Unpacking {} ({}/{total})…", "Extraindo {} ({}/{total})…", a.name, n + 1));
        let mut put = |i: usize, got: Got, rebuilt: bool| -> Result<()> {
            let (item, to) = (&l.items[i], out.join(i.to_string()));
            let Make::Take { patch, .. } = &item.make else { return Ok(()) };
            let hash = match (patch, got) {
                (None, Got::File(p)) => {
                    fs::copy(p, &to)?;
                    hash_file(&to)?
                }
                (None, Got::Bytes(b)) => {
                    fs::write(&to, &b)?;
                    hash_bytes(&b)
                }
                (Some(id), got) => {
                    let old = match got {
                        Got::File(p) => fs::read(p)?,
                        Got::Bytes(b) => b,
                    };
                    let new = patched(&old, &part(&mut zip, id)?).with_context(|| item.rel.replace(DATA, g.mods_rel()))?;
                    fs::write(&to, &new)?;
                    hash_bytes(&new)
                }
            };
            if hash != item.hash && !item.texture && !(rebuilt && patch.is_none()) {
                bail!("{}", tr!("{} came out different from the list", "{} saiu diferente do que está na lista", item.rel.replace(DATA, g.mods_rel())));
            }
            Ok(())
        };
        take(&archives[&hash], &wanted, work, &mut put).with_context(|| a.name.clone())?;
    }
    Ok(())
}

// ---- Installing --------------------------------------------------------------

/// Can this list go in this game?
pub fn check(g: &Game, l: &List) -> Result<()> {
    if !g.matches_nexus(&l.domain) {
        bail!("{}", tr!("this list is for another game ({})", "esta lista é de outro jogo ({})", l.domain));
    }
    if g.loader != Loader::Files {
        bail!("{}", tr!("lists of Wabbajack only work in games like Skyrim and Fallout", "listas do Wabbajack só funcionam em jogos como Skyrim e Fallout"));
    }
    Ok(())
}

/// Installs the list in a new profile. Returns what the user should know.
pub fn install(g: &Game, l: &List, step: &dyn Fn(String)) -> Result<Vec<String>> {
    check(g, l)?;
    let archives = gather(g, l, step)?;
    let work = TempDir::within(&store())?;
    let out = work.0.join("out");
    fs::create_dir(&out)?;
    build(g, l, &archives, &work.0, &out, step)?;

    let mut notes = Vec::new();
    let mut note = |r: Result<()>| {
        if let Err(e) = r {
            notes.push(format!("{e:#}"));
        }
    };
    profiles::create(g, &profiles::free_name(g, &l.name), true)?;
    let mut by_mod: BTreeMap<usize, BTreeMap<String, (PathBuf, PathBuf)>> = BTreeMap::new();
    for (i, item) in l.items.iter().enumerate() {
        let rel = item.rel.replace(DATA, g.mods_rel()).trim_start_matches('/').to_string();
        // The same file with another letter case is the same file for the game.
        by_mod.entry(item.owner).or_default().insert(rel.to_lowercase(), (out.join(i.to_string()), rel.into()));
    }
    let total = by_mod.len();
    for (n, (owner, files)) in by_mod.into_iter().enumerate() {
        let name = &l.mods[owner];
        step(tr!("Installing {name} ({}/{total})…", "Instalando {name} ({}/{total})…", n + 1));
        let files: Vec<(PathBuf, PathBuf)> = files.into_values().collect();
        let made: Vec<PathBuf> = files.iter().map(|(f, _)| f.clone()).collect();
        install::install_files(g, name, &l.name, files).with_context(|| name.clone())?;
        made.iter().for_each(|f| drop(fs::remove_file(f)));
    }
    let mut zip = open(&l.file)?;
    let mut text = |name: &str| match l.profile.get(name) {
        Some(Make::Inline(id, remap)) => part(&mut zip, id).ok().map(|b| String::from_utf8_lossy(&b).to_string()).map(|t| if *remap { remapped(&t, g) } else { t }),
        _ => None,
    };
    if plugins::kind(g).is_some() {
        note(set_plugins(g, &text("plugins.txt").unwrap_or_default(), &text("loadorder.txt").unwrap_or_default()));
    }
    let settings: BTreeMap<String, String> = l.profile.keys().filter(|n| n.ends_with(".ini")).filter_map(|n| Some((n.clone(), text(n)?))).collect();
    note(sets::replace(g, &settings));
    note(crate::bethesda::prepare(g));
    Ok(notes)
}

fn set_plugins(g: &Game, active: &str, order: &str) -> Result<()> {
    let lines = |t: &str| t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect::<Vec<_>>();
    // Newer games mark the ones that are on; in older ones, all of the list are.
    let marked = active.lines().any(|l| l.starts_with('*'));
    let on: BTreeSet<String> = lines(active).iter().filter_map(|l| if marked { l.strip_prefix('*') } else { Some(l) }).map(str::to_lowercase).collect();
    let mut all = lines(order);
    if all.is_empty() {
        all = lines(active).iter().map(|l| l.trim_start_matches('*').to_string()).collect();
    }
    plugins::set_order(g, &all.into_iter().map(|n| (n.clone(), on.contains(&n.to_lowercase()))).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_octodiff_patches() {
        let long = |n: i64| n.to_le_bytes().to_vec();
        let p = [b"OCTODELTA\x01\x04SHA1".to_vec(), 2u32.to_le_bytes().to_vec(), b"xx>>>".to_vec(), vec![0x60], long(6), long(5), vec![0x80], long(2), b", ".to_vec(), vec![0x60], long(0), long(5)].concat();
        assert_eq!(patched(b"hello world", &p).unwrap(), b"world, hello");
        for cut in [12, 20, p.len() - 3] {
            assert!(patched(b"hello world", &p[..cut]).is_err(), "{cut}");
        }
        assert!(patched(b"hi", &p).is_err());
    }

    #[test]
    fn reads_types_of_old_and_new_lists() {
        let s = |t: &str| source(&serde_json::json!({"$type": t, "GameName": "FalloutNewVegas", "ModID": 1, "FileID": 2, "Url": "https://x/y", "GameFile": "Data\\A.esm"}));
        assert_eq!(s("NexusDownloader, Wabbajack.Lib"), From::Nexus { domain: "newvegas".into(), mod_id: 1, file_id: 2 });
        assert_eq!(s("WabbajackCDNDownloader+State, Wabbajack.Lib"), From::Cdn("https://x/y".into()));
        assert_eq!(s("GameFileSource"), From::Game("Data/A.esm".into()));
        assert_eq!(s("MegaDownloader, Wabbajack.Lib"), From::Hand("https://x/y".into()));
    }
}
