//! A library game's display name, chosen on evidence.
//!
//! The service names a game's folder from its executable: the version resource's
//! product name, else its description, else the file name (`left4dead2`). What
//! installed the game knows better. The shell reads the Steam and Epic manifests,
//! Windows' Uninstall rows and the executable's version strings, and hands their text
//! here; [`resolve`] picks the name, strongest evidence first:
//!
//! 1. an install whose folder holds the executable, or that names it as its own;
//! 2. the executable's product name or description, unless it is an engine's or a
//!    runtime's ([`GENERIC_NAMES`]);
//! 3. an install whose name is the game's, case, spaces and punctuation aside;
//! 4. the name as it is.
//!
//! Display only: a clip's folder and files are never renamed. Pure: no files, no
//! registry, no clock.

use serde::{Deserialize, Serialize};

/// How many folders below an install's folder its executable may sit
/// (`ShooterGame\Binaries\Win64` is three). The shell's search stops here too.
pub const DEPTH: usize = 5;

/// Product names that name an engine, a runtime or a bootstrapper, not a game.
/// Compared with case, spaces and punctuation aside.
pub const GENERIC_NAMES: &[&str] = &[
    "Unreal Engine",
    "Unreal Engine 4",
    "Unreal Engine 5",
    "UE4",
    "UE4Game",
    "UE5",
    "UnrealGame",
    "BootstrapPackagedGame",
    "Unity",
    "Unity Player",
    "Godot Engine",
    "Java(TM) Platform SE binary",
    "Java Platform SE binary",
    "OpenJDK Platform binary",
    "Electron",
    "NW.js",
    "Chromium",
    "Python",
    "MonoGame",
    "Game",
    "Launcher",
    "Application",
];

/// Executables that run games written for them: their names, version strings,
/// folders and icons are the runtime's (Java's `javaw.exe` reads `Azul Zulu 21`).
pub const RUNTIMES: &[&str] = &[
    "java.exe",
    "javaw.exe",
    "python.exe",
    "pythonw.exe",
    "node.exe",
    "electron.exe",
    "nw.exe",
    "love.exe",
];

/// Folder names that hold many programs, never one: an install there is too broad
/// to say whose an executable below it is (Steam's own row holds every Steam game).
const BROAD_FOLDERS: &[&str] = &[
    "program files",
    "program files (x86)",
    "programdata",
    "appdata",
    "local",
    "locallow",
    "roaming",
    "users",
    "windows",
    "windowsapps",
    "games",
    "steam",
    "steamapps",
    "common",
    "steamlibrary",
    "xboxgames",
    "epic games",
];

/// Folders that are game libraries: an executable reached through one belongs to a
/// game inside it, not to the install above it.
const LIBRARY_FOLDERS: &[&str] = &["steamapps", "steamlibrary", "xboxgames"];

/// Executable names, squashed and without `.exe`, that many games share (every RPG
/// Maker game is `Game.exe`): they say nothing of which game they are.
const COMMON_EXES: &[&str] = &[
    "game", "launcher", "start", "play", "player", "client", "main", "app", "run", "bin",
];

/// Endings an Unreal or a 64-bit build adds to an executable's name
/// (`VALORANT-Win64-Shipping`), squashed.
const EXE_ENDINGS: &[&str] = &[
    "win64shipping",
    "wingdkshipping",
    "shipping",
    "win64",
    "x64",
];

/// Where an install was read from, in the order a tie is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// A Steam `appmanifest_*.acf`.
    Steam,
    /// An Epic Games Launcher `*.item` manifest.
    Epic,
    /// A row under Windows' `Uninstall` keys.
    Uninstall,
}

/// One installed program, as a store or Windows lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Install {
    /// Where it was read from.
    pub source: Source,
    /// Its name as the store shows it.
    pub name: String,
    /// The folder it is installed in; empty when not given.
    pub folder: String,
    /// An executable it names as its own, full path: Epic's launch executable, an
    /// Uninstall row's icon file when that is an `.exe`; empty for none.
    pub exe: String,
    /// A file its icon can be read from (an `.exe` or an `.ico`), full path; empty
    /// for none.
    pub icon: String,
}

/// An executable's version strings; empty when it has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    /// `ProductName`.
    pub product: String,
    /// `FileDescription`.
    pub description: String,
}

impl Version {
    /// The first of the product name and the description that names a game: not
    /// empty, not an engine's or a runtime's, not a file name.
    pub fn name(&self) -> Option<String> {
        [&self.product, &self.description]
            .into_iter()
            .map(|s| clean(s))
            .find(|s| !s.is_empty() && !is_generic(s))
    }
}

/// What the shell found for one executable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Where it is, full path; empty when it was not found.
    pub path: String,
    /// Its version strings, when it was found and has them.
    pub version: Option<Version>,
}

/// What decided a game's name, strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// An install whose folder holds the executable, or that names it.
    Install(Source),
    /// The executable's own product name or description.
    Version,
    /// An install whose name is the game's, case, spaces and punctuation aside.
    Named(Source),
    /// Nothing: the name as it was.
    Raw,
}

/// A game's display name and what decided it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolved {
    /// The name to show.
    pub name: String,
    /// Why.
    pub evidence: Evidence,
}

/// The name to show for `game`, whose executable is `exe` (a file name, empty when
/// unknown), from the installs on this machine and what the shell found for the
/// executable. The Desktop is never renamed.
pub fn resolve(game: &str, exe: &str, installs: &[Install], found: &Found) -> Resolved {
    let named = |name: String, evidence| Resolved { name, evidence };
    if game == crate::games::DESKTOP {
        return named(game.to_owned(), Evidence::Raw);
    }
    // A clip filed under an engine's name by an older build is its executable's
    // game, named as one filed under the executable is: never the
    // engine's install by its name, nor the engine's name at the last.
    let game = match bare(exe) {
        own if is_generic(game) && !own.is_empty() => own,
        _ => game,
    };
    // A runtime's executable (Java's, for Minecraft) speaks for the runtime.
    let found = if speaks_for_game(exe) {
        found
    } else {
        &Found::default()
    };
    let own = found.version.as_ref().and_then(Version::name);
    if let Some(install) = holder(&found.path, installs) {
        let name = clean(&install.name);
        if !name.is_empty() {
            let name = match own {
                Some(own) if install.source == Source::Uninstall && decorates(&name, &own) => own,
                _ => name,
            };
            return named(name, Evidence::Install(install.source));
        }
    }
    if let Some(name) = own {
        return named(name, Evidence::Version);
    }
    if let Some(install) = namesake(game, exe, installs) {
        return named(clean(&install.name), Evidence::Named(install.source));
    }
    named(game.to_owned(), Evidence::Raw)
}

/// Whether an Uninstall row's name is the executable's own name with words added
/// (`Roblox Player for <user>` for `Roblox`): then the plainer name is shown. A
/// store's manifest names a game plainly already.
fn decorates(row: &str, own: &str) -> bool {
    let (row, own) = (row.to_lowercase(), own.to_lowercase());
    row.len() > own.len() && row.starts_with(&own) && row[own.len()..].starts_with(' ')
}

/// Whether an executable can say which game it is: a known one, not a runtime that
/// runs games written for it ([`RUNTIMES`]).
pub fn speaks_for_game(exe: &str) -> bool {
    let name = file_name(exe);
    !name.is_empty() && !RUNTIMES.iter().any(|r| r.eq_ignore_ascii_case(name))
}

/// The install an executable at `path` belongs to: one that names it as its own,
/// else the one whose folder holds it most closely ([`DEPTH`] folders at most, not
/// through another game library, not a broad folder). Ties go by source, then name
/// and folder, so the order the installs come in does not matter.
pub fn holder<'a>(path: &str, installs: &'a [Install]) -> Option<&'a Install> {
    let path = path_key(path);
    if path.is_empty() {
        return None;
    }
    installs
        .iter()
        .filter(|i| !i.name.trim().is_empty())
        .filter_map(|i| closeness(&path, i).map(|c| (c, i)))
        .min_by(|(a, x), (b, y)| {
            a.cmp(b)
                .then(x.source.cmp(&y.source))
                .then(x.name.cmp(&y.name))
                .then(x.folder.cmp(&y.folder))
        })
        .map(|(_, i)| i)
}

/// How closely `install` holds the executable at `path` (a [`path_key`]): 0 when it
/// names it, else 1 plus the folders between; `None` when it does not hold it.
fn closeness(path: &str, install: &Install) -> Option<usize> {
    if !install.exe.trim().is_empty() && path_key(&install.exe) == path {
        return Some(0);
    }
    let folder = path_key(&install.folder);
    if folder.is_empty() || broad(&folder) {
        return None;
    }
    let rest = path.strip_prefix(&folder)?.strip_prefix('\\')?;
    let mut parts: Vec<&str> = rest.split('\\').collect();
    parts.pop();
    let through_library = parts.iter().any(|p| LIBRARY_FOLDERS.contains(p));
    (parts.len() <= DEPTH && !through_library && !rest.is_empty()).then_some(parts.len() + 1)
}

/// An install named as `game` is, when nothing holds its executable: with no
/// executable known (an old clip), or one found nowhere. Ties go by source, then
/// name. Too short a name (`GTA`) needs more than its spelling.
fn namesake<'a>(game: &str, exe: &str, installs: &'a [Install]) -> Option<&'a Install> {
    let ours = squash(game);
    let stem = stem(exe);
    if ours.chars().count() < 4 && stem != ours {
        return None;
    }
    installs
        .iter()
        .filter(|i| !clean(&i.name).is_empty() && squash(&i.name) == ours)
        .min_by(|x, y| x.source.cmp(&y.source).then(x.name.cmp(&y.name)))
}

/// The files to read a game's icon from, best first: its executable, the icon of the
/// install that holds it, then the icons of the installs named as the game now is
/// (Steam's own `.ico` for a game it installed). A name nothing vouched for borrows
/// no other program's icon. Each once; the shell takes the first that has one.
pub fn icon_files(resolved: &Resolved, installs: &[Install], found: &Found) -> Vec<String> {
    let mut files: Vec<&str> = Vec::new();
    if speaks_for_game(&found.path) {
        files.push(&found.path);
        if let Some(install) = holder(&found.path, installs) {
            files.push(&install.icon);
        }
    }
    if resolved.evidence != Evidence::Raw {
        let ours = squash(&resolved.name);
        let mut named: Vec<(Source, &str)> = installs
            .iter()
            .filter(|i| !ours.is_empty() && squash(&i.name) == ours)
            .map(|i| (i.source, i.icon.as_str()))
            .collect();
        named.sort_unstable();
        files.extend(named.into_iter().map(|(_, icon)| icon));
    }
    let mut seen = std::collections::BTreeSet::new();
    files
        .into_iter()
        .filter(|f| !f.trim().is_empty() && seen.insert(path_key(f)))
        .map(str::to_owned)
        .collect()
}

/// The paths to try first for `exe`: the installs' own executables of that name,
/// then Windows' game list (`listed`, full paths). Each once, in a set order; the
/// shell takes the first that exists.
pub fn named_paths(game: &str, exe: &str, installs: &[Install], listed: &[String]) -> Vec<String> {
    let mut paths = exact_paths(exe, installs, listed);
    // A common name (`Game.exe`), or one found in several places, may be another
    // game's: then only a path that reads like this game's name will do.
    if paths.len() > 1 || is_common(exe) {
        let ours = squash(game);
        paths.retain(|p| {
            ours.chars().count() >= 3
                && path_key(p)
                    .split('\\')
                    .any(|part| squash(part).contains(ours.as_str()))
        });
    }
    paths
}

/// Whether an executable's name is too common to say which game it is.
fn is_common(exe: &str) -> bool {
    COMMON_EXES.contains(&stem(exe).as_str())
}

/// Every path named `exe` that the installs or Windows' list give, each once.
fn exact_paths(exe: &str, installs: &[Install], listed: &[String]) -> Vec<String> {
    if !speaks_for_game(exe) {
        return Vec::new();
    }
    let mut own: Vec<(Source, &str)> = installs
        .iter()
        .filter(|i| file_name(&i.exe).eq_ignore_ascii_case(exe))
        .map(|i| (i.source, i.exe.as_str()))
        .collect();
    own.sort_unstable();
    let mut seen = std::collections::BTreeSet::new();
    let mut listed: Vec<&str> = listed
        .iter()
        .map(String::as_str)
        .filter(|p| file_name(p).eq_ignore_ascii_case(exe))
        .collect();
    listed.sort_unstable();
    own.into_iter()
        .map(|(_, p)| p)
        .chain(listed)
        .filter(|p| seen.insert(path_key(p)))
        .map(str::to_owned)
        .collect()
}

/// The installs whose folders to search for `exe`, most likely first: only those
/// whose name or folder reads like the game's or the executable's. Searching every
/// game folder for a name found nowhere would read the whole library off the disk
/// (one game here holds 36 000 files); Windows' game list and the installs' own
/// executables ([`named_paths`]) reach the rest without a search.
pub fn search_order(game: &str, exe: &str, installs: &[Install]) -> Vec<usize> {
    if !speaks_for_game(exe) {
        return Vec::new();
    }
    let mut scored: Vec<(u8, Source, usize)> = installs
        .iter()
        .enumerate()
        .filter(|(_, i)| {
            let folder = path_key(&i.folder);
            !folder.is_empty() && !broad(&folder)
        })
        .map(|(n, i)| (likeness(game, exe, i), i.source, n))
        .filter(|(score, _, _)| *score > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    scored.into_iter().map(|(_, _, n)| n).collect()
}

/// How much an install reads like the game: 3 the same, 2 one inside the other,
/// 0 neither. Compared squashed, against both the game's name and the executable's.
fn likeness(game: &str, exe: &str, install: &Install) -> u8 {
    let ours = [
        squash(game),
        if is_common(exe) {
            String::new()
        } else {
            stem(exe)
        },
    ];
    let theirs = [squash(&install.name), squash(file_name(&install.folder))];
    let mut best = 0;
    for a in ours.iter().filter(|a| a.chars().count() >= 2) {
        for b in theirs.iter().filter(|b| !b.is_empty()) {
            let shorter = a.chars().count().min(b.chars().count());
            let score = if a == b {
                3
            } else if shorter >= 4 && (a.contains(b.as_str()) || b.contains(a.as_str())) {
                2
            } else {
                0
            };
            best = best.max(score);
        }
    }
    best
}

/// The name a new clip of the executable at `exe` (a full path) is filed under: its
/// product name, else its description, else its file name without the extension.
/// A name that is blank or [`is_generic`] is passed over, so a game is never filed
/// under its engine's name. Kept as read, not cleaned, so a game's new
/// clips join the folder its earlier ones are in.
pub fn filed_name(version: &Version, exe: &str) -> String {
    [&version.product, &version.description]
        .into_iter()
        .find(|name| !name.trim().is_empty() && !is_generic(name))
        .cloned()
        .unwrap_or_else(|| bare(exe).to_owned())
}

/// An executable's file name without its extension, as written: what a game with
/// no name of its own is filed under.
fn bare(exe: &str) -> &str {
    let name = file_name(exe);
    name.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map_or(name, |(stem, _)| stem)
}

/// Whether a product name names an engine, a runtime or a file rather than a game.
pub fn is_generic(name: &str) -> bool {
    let squashed = squash(name);
    squashed.is_empty()
        || name.trim().to_ascii_lowercase().ends_with(".exe")
        || GENERIC_NAMES.iter().any(|g| squash(g) == squashed)
}

/// A name as shown: no trademark signs, one space between words, at most 120
/// characters.
pub fn clean(name: &str) -> String {
    let mut out = String::new();
    for word in name
        .split(|c: char| c.is_whitespace() || c.is_control())
        .map(|w| w.replace(['\u{2122}', '\u{00AE}', '\u{00A9}'], ""))
        .filter(|w| !w.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
    }
    out.chars().take(120).collect()
}

/// Letters and digits only, lowercased: how names are compared.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// An executable's name squashed, without `.exe` or a build's ending.
fn stem(exe: &str) -> String {
    let name = file_name(exe);
    let name = name
        .len()
        .checked_sub(4)
        .filter(|&at| name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".exe"))
        .map_or(name, |at| &name[..at]);
    let squashed = squash(name);
    EXE_ENDINGS
        .iter()
        .find_map(|end| {
            squashed
                .strip_suffix(end)
                .filter(|rest| rest.chars().count() >= 2)
        })
        .unwrap_or(&squashed)
        .to_owned()
}

/// A path's last part.
fn file_name(path: &str) -> &str {
    let path = path.trim().trim_end_matches(['\\', '/']);
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// A path as compared: backslashes, no trailing one, lowercased.
fn path_key(path: &str) -> String {
    path.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Whether a folder (a [`path_key`]) is a drive or one that holds many programs.
fn broad(folder: &str) -> bool {
    let parts: Vec<&str> = folder.split('\\').filter(|p| !p.is_empty()).collect();
    parts.len() < 2
        || parts
            .last()
            .is_some_and(|last| BROAD_FOLDERS.contains(last))
}

/// A Steam `libraryfolders.vdf`'s library folders: both the current form (an entry
/// per library, with a `path`) and the older one (the path as the entry).
pub fn steam_libraries(text: &str) -> Vec<String> {
    let root = vdf(text);
    let Some(Node::Keys(folders)) = root.get("libraryfolders") else {
        return Vec::new();
    };
    folders
        .iter()
        .filter(|(key, _)| !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|(_, value)| match value {
            Node::Text(path) => Some(path.as_str()),
            Node::Keys(_) => value.get("path").and_then(Node::text),
        })
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect()
}

/// A Steam `appmanifest_*.acf` in the library at `library`: the game's name and its
/// folder, `<library>\steamapps\common\<installdir>`.
pub fn steam_app(text: &str, library: &str) -> Option<Install> {
    let root = vdf(text);
    let app = root.get("AppState")?;
    let name = clean(app.get("name")?.text()?);
    let dir = app.get("installdir")?.text()?.trim();
    let library = library.trim().trim_end_matches(['\\', '/']);
    (!name.is_empty() && !dir.is_empty() && !library.is_empty()).then(|| Install {
        source: Source::Steam,
        name,
        folder: format!(r"{library}\steamapps\common\{dir}"),
        exe: String::new(),
        icon: String::new(),
    })
}

/// The fields of an Epic `*.item` manifest that name a game and where it is.
#[derive(Deserialize)]
struct EpicItem {
    #[serde(rename = "DisplayName", default)]
    display_name: String,
    #[serde(rename = "InstallLocation", default)]
    install_location: String,
    #[serde(rename = "LaunchExecutable", default)]
    launch_executable: String,
}

/// An Epic Games Launcher `*.item` manifest (JSON): its name, folder and launch
/// executable.
pub fn epic_item(text: &str) -> Option<Install> {
    let item: EpicItem = serde_json::from_str(text).ok()?;
    let name = clean(&item.display_name);
    let folder = item.install_location.trim().trim_end_matches(['\\', '/']);
    let launch = item
        .launch_executable
        .trim()
        .trim_start_matches(['\\', '/']);
    let exe = if folder.is_empty() || launch.is_empty() {
        String::new()
    } else {
        format!(r"{folder}\{}", launch.replace('/', "\\"))
    };
    (!name.is_empty() && !folder.is_empty()).then(|| Install {
        source: Source::Epic,
        name,
        folder: folder.to_owned(),
        icon: exe.clone(),
        exe,
    })
}

/// One row under an `Uninstall` key, from its `DisplayName`, `InstallLocation` and
/// `DisplayIcon` values (empty when missing). Its own executable is its icon's file,
/// when that is an `.exe`. A row with neither a folder nor an icon says nothing.
pub fn uninstall_row(name: &str, location: &str, icon: &str) -> Option<Install> {
    let name = clean(name);
    let folder = location
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/']);
    let icon = icon_path(icon);
    let lower = icon.to_ascii_lowercase();
    let exe = if lower.ends_with(".exe") {
        icon.clone()
    } else {
        String::new()
    };
    let icon = if lower.ends_with(".exe") || lower.ends_with(".ico") {
        icon
    } else {
        String::new()
    };
    (!name.is_empty() && !(folder.is_empty() && icon.is_empty())).then(|| Install {
        source: Source::Uninstall,
        name,
        folder: folder.to_owned(),
        exe,
        icon,
    })
}

/// A `DisplayIcon` value's file: without quotes or a trailing icon index (`,0`).
pub fn icon_path(value: &str) -> String {
    let value = value.trim();
    if let Some(quoted) = value.strip_prefix('"') {
        return quoted.split('"').next().unwrap_or("").trim().to_owned();
    }
    match value.rsplit_once(',') {
        Some((file, index)) if index.trim().parse::<i32>().is_ok() => file.trim().to_owned(),
        _ => value.to_owned(),
    }
}

/// A Valve KeyValues (VDF) value: text, or keys in the order written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// A quoted or bare word.
    Text(String),
    /// A braced block.
    Keys(Vec<(String, Node)>),
}

impl Node {
    /// The first value under `key`, in any case.
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Keys(keys) => keys
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v),
            Self::Text(_) => None,
        }
    }

    /// The text, when this is text.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Keys(_) => None,
        }
    }
}

/// How deep blocks are kept; deeper ones are skipped whole. Steam's files nest four.
const VDF_DEPTH: usize = 16;

/// One VDF token.
enum Token {
    Word(String),
    Open,
    Close,
}

/// Parses Valve KeyValues text. Never fails: what does not parse is skipped, an
/// unclosed block is closed at the end, and blocks past [`VDF_DEPTH`] are dropped.
pub fn vdf(text: &str) -> Node {
    let mut stack: Vec<(String, Vec<(String, Node)>)> = vec![(String::new(), Vec::new())];
    let mut key: Option<String> = None;
    let mut skipped = 0usize;
    for token in tokens(text) {
        match token {
            Token::Open if skipped > 0 || stack.len() > VDF_DEPTH => {
                skipped += 1;
                key = None;
            }
            Token::Close if skipped > 0 => skipped -= 1,
            Token::Word(_) if skipped > 0 => {}
            Token::Word(word) => match key.take() {
                None => key = Some(word),
                Some(k) => {
                    if let Some(top) = stack.last_mut() {
                        top.1.push((k, Node::Text(word)));
                    }
                }
            },
            Token::Open => stack.push((key.take().unwrap_or_default(), Vec::new())),
            Token::Close => {
                key = None;
                close(&mut stack);
            }
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    Node::Keys(stack.pop().map(|(_, keys)| keys).unwrap_or_default())
}

/// Ends the innermost open block, adding it to its parent. The outermost stays.
fn close(stack: &mut Vec<(String, Vec<(String, Node)>)>) {
    if stack.len() < 2 {
        return;
    }
    if let Some((key, keys)) = stack.pop()
        && let Some(top) = stack.last_mut()
    {
        top.1.push((key, Node::Keys(keys)));
    }
}

/// VDF's tokens: quoted words (with `\\`, `\"`, `\n`, `\t` escapes; any other
/// backslash is kept, as in a path written plainly), bare words, braces. `//`
/// comments and `[$WIN32]`-style conditions are skipped.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => out.push(Token::Open),
            '}' => out.push(Token::Close),
            '"' => out.push(Token::Word(quoted(&mut chars))),
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '[' => {
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => {}
            c => {
                let mut word = String::from(c);
                while let Some(&next) = chars.peek() {
                    if next.is_whitespace() || matches!(next, '"' | '{' | '}') {
                        break;
                    }
                    word.push(next);
                    chars.next();
                }
                out.push(Token::Word(word));
            }
        }
    }
    out
}

/// The rest of a quoted word, after its opening quote.
fn quoted(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut word = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.peek().copied() {
                Some(e @ ('\\' | '"')) => {
                    word.push(e);
                    chars.next();
                }
                Some('n') => {
                    word.push('\n');
                    chars.next();
                }
                Some('t') => {
                    word.push('\t');
                    chars.next();
                }
                _ => word.push('\\'),
            },
            c => word.push(c),
        }
    }
    word
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARIES: &str = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"0"
			"550"		"13700000000"
		}
	}
	"1"
	{
		"path"		"D:\\SteamLibrary"
	}
}
"#;

    const OLD_LIBRARIES: &str = r#"
"LibraryFolders"
{
	"TimeNextStatsReport"		"1700000000"
	"ContentStatsID"		"-123"
	"1"		"E:\\Games\\Steam"
}
"#;

    const L4D2: &str = r#"
"AppState"
{
	"appid"		"550"
	"Universe"		"1"
	"name"		"Left 4 Dead 2"
	"StateFlags"		"4"
	"installdir"		"Left 4 Dead 2"
	"InstalledDepots" { "551" { "manifest" "1" } }
}
"#;

    const READY_OR_NOT: &str =
        r#""AppState" { "appid" "1144200" "name" "Ready or Not" "installdir" "Ready Or Not" }"#;

    fn steam(name: &str, folder: &str) -> Install {
        Install {
            source: Source::Steam,
            name: name.into(),
            folder: folder.into(),
            exe: String::new(),
            icon: String::new(),
        }
    }

    fn row(name: &str, folder: &str, icon: &str) -> Install {
        uninstall_row(name, folder, icon).expect("a row")
    }

    fn at(path: &str) -> Found {
        Found {
            path: path.into(),
            version: None,
        }
    }

    fn versioned(path: &str, product: &str, description: &str) -> Found {
        Found {
            path: path.into(),
            version: Some(Version {
                product: product.into(),
                description: description.into(),
            }),
        }
    }

    /// a clip is filed under the executable's own product name, as read;
    /// an engine's or a runtime's name is passed over for the description, then
    /// for the file name.
    #[test]
    fn a_clip_is_never_filed_under_an_engine_s_name() {
        let exe = r"D:\Games\Shooter\ShooterGame\Binaries\Win64\ShooterGame-Win64-Shipping.exe";
        let filed = |product: &str, description: &str| {
            let version = Version {
                product: product.into(),
                description: description.into(),
            };
            filed_name(&version, exe)
        };
        assert_eq!(filed("VALORANT", "Riot"), "VALORANT");
        assert_eq!(
            filed("Ready Or Not\u{2122}", ""),
            "Ready Or Not\u{2122}",
            "as read"
        );
        assert_eq!(filed("Unreal Engine", "Shooter"), "Shooter");
        assert_eq!(
            filed("UE4Game", "BootstrapPackagedGame"),
            "ShooterGame-Win64-Shipping"
        );
        assert_eq!(filed("Unity Player", "Unity"), "ShooterGame-Win64-Shipping");
        assert_eq!(filed("  ", ""), "ShooterGame-Win64-Shipping");
        assert_eq!(filed("Shooter.exe", ""), "ShooterGame-Win64-Shipping");
        let none = Version::default();
        assert_eq!(filed_name(&none, r"C:\L4D2\left4dead2.exe"), "left4dead2");
        assert_eq!(filed_name(&none, "game.v2.exe"), "game.v2");
        assert_eq!(filed_name(&none, r"C:\Tools\.hidden"), ".hidden");
    }

    #[test]
    fn steam_lists_its_libraries_in_both_forms() {
        assert_eq!(
            steam_libraries(LIBRARIES),
            vec![r"C:\Program Files (x86)\Steam", r"D:\SteamLibrary"]
        );
        assert_eq!(steam_libraries(OLD_LIBRARIES), vec![r"E:\Games\Steam"]);
        assert!(steam_libraries("").is_empty());
        assert!(steam_libraries("\"libraryfolders\" \"text\"").is_empty());
    }

    #[test]
    fn a_steam_manifest_names_its_game_and_folder() {
        let app = steam_app(L4D2, r"C:\Program Files (x86)\Steam\").expect("an app");
        assert_eq!(app.name, "Left 4 Dead 2");
        assert_eq!(
            app.folder,
            r"C:\Program Files (x86)\Steam\steamapps\common\Left 4 Dead 2"
        );
        assert_eq!(app.source, Source::Steam);
        assert_eq!(steam_app("\"AppState\" { \"name\" \"x\" }", "C:"), None);
        assert_eq!(steam_app(L4D2, ""), None);
    }

    #[test]
    fn vdf_keeps_escapes_comments_and_odd_text_in_hand() {
        let node =
            vdf("// a comment\n\"a\" { \"b\" \"x\\\\y\\\"z\\q\" [$WIN32] bare word \"c\" { } }");
        let a = node.get("A").expect("a");
        assert_eq!(a.get("b").and_then(Node::text), Some("x\\y\"z\\q"));
        assert_eq!(a.get("bare").and_then(Node::text), Some("word"));
        assert_eq!(a.get("c"), Some(&Node::Keys(Vec::new())));
        // Unclosed blocks close at the end; a stray brace is ignored.
        let open = vdf("} \"a\" { \"b\" { \"c\" \"d\"");
        assert_eq!(
            open.get("a")
                .and_then(|a| a.get("b"))
                .and_then(|b| b.get("c")),
            Some(&Node::Text("d".into()))
        );
        // Deep nesting is dropped, not recursed into.
        let deep = format!("\"k\" \"v\" {}{}", "{".repeat(10_000), "}".repeat(10_000));
        assert_eq!(vdf(&deep).get("k").and_then(Node::text), Some("v"));
    }

    #[test]
    fn an_epic_manifest_names_its_game_folder_and_executable() {
        let item = epic_item(
            r#"{"FormatVersion":0,"DisplayName":"Fortnite","InstallLocation":"C:\\Program Files\\Epic Games\\Fortnite",
                "LaunchExecutable":"FortniteGame/Binaries/Win64/FortniteLauncher.exe","AppName":"Fortnite"}"#,
        )
        .expect("an item");
        assert_eq!(item.name, "Fortnite");
        assert_eq!(item.folder, r"C:\Program Files\Epic Games\Fortnite");
        assert_eq!(
            item.exe,
            r"C:\Program Files\Epic Games\Fortnite\FortniteGame\Binaries\Win64\FortniteLauncher.exe"
        );
        assert_eq!(epic_item("{}"), None);
        assert_eq!(epic_item("not json"), None);
        assert_eq!(epic_item(r#"{"DisplayName": 5}"#), None);
    }

    #[test]
    fn an_uninstall_row_takes_its_icon_file_as_its_own() {
        let r = row(
            "VALORANT",
            r"C:\Riot Games\VALORANT\live",
            r"C:\Riot Games\Riot Client\RiotClientServices.exe,0",
        );
        assert_eq!(r.exe, r"C:\Riot Games\Riot Client\RiotClientServices.exe");
        assert_eq!(icon_path(r#""C:\a b\g.exe",-101"#), r"C:\a b\g.exe");
        assert_eq!(icon_path(r"C:\a\icon.ico"), r"C:\a\icon.ico");
        assert_eq!(icon_path(r"C:\a,b\g.exe"), r"C:\a,b\g.exe");
        assert_eq!(row("Tool", r"C:\t", r"C:\t\tool.ico").exe, "");
        assert_eq!(uninstall_row("", r"C:\x", ""), None);
        assert_eq!(uninstall_row("Nothing", "", r"C:\x\a.dll,3"), None);
        let icon_only = row("Left 4 Dead 2", "", r"C:\S\steam\games\1a8d.ico");
        assert_eq!(
            (icon_only.exe.as_str(), icon_only.icon.as_str()),
            ("", r"C:\S\steam\games\1a8d.ico")
        );
    }

    #[test]
    fn the_install_that_holds_the_executable_names_the_game() {
        let installs = vec![
            steam_app(L4D2, r"C:\Program Files (x86)\Steam").expect("l4d2"),
            steam_app(READY_OR_NOT, r"D:\SteamLibrary").expect("ron"),
            // Steam's own row holds every Steam game: too broad to name one.
            row(
                "Steam",
                r"C:\Program Files (x86)\Steam",
                r"C:\Program Files (x86)\Steam\steam.exe",
            ),
            row(
                "VALORANT",
                r"C:\Riot Games\VALORANT\live",
                r"C:\Riot Games\Riot Client\RiotClientServices.exe,0",
            ),
            row("Riot Client", r"C:\Riot Games\Riot Client", ""),
        ];
        let l4d2 = resolve(
            "left4dead2",
            "left4dead2.exe",
            &installs,
            &at(r"C:\Program Files (x86)\Steam\steamapps\common\Left 4 Dead 2\left4dead2.exe"),
        );
        assert_eq!(l4d2.name, "Left 4 Dead 2");
        assert_eq!(l4d2.evidence, Evidence::Install(Source::Steam));
        let ron = resolve(
            "Ready Or Not",
            "ReadyOrNot-Win64-Shipping.exe",
            &installs,
            &versioned(
                r"d:/steamlibrary/steamapps/common/ready or not/ReadyOrNot/Binaries/Win64/ReadyOrNot-Win64-Shipping.exe",
                "BootstrapPackagedGame",
                "",
            ),
        );
        assert_eq!(ron.name, "Ready or Not");
        let valorant = resolve(
            "VALORANT",
            "VALORANT-Win64-Shipping.exe",
            &installs,
            &at(
                r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe",
            ),
        );
        assert_eq!(valorant.evidence, Evidence::Install(Source::Uninstall));
        // Through another library, or deeper than the search goes, is not held.
        let tool = row("Tool", r"C:\Tools", "");
        assert_eq!(
            holder(
                r"C:\Tools\steamapps\common\G\g.exe",
                std::slice::from_ref(&tool)
            ),
            None
        );
        assert_eq!(
            holder(r"C:\Tools\1\2\3\4\5\6\g.exe", std::slice::from_ref(&tool)),
            None
        );
        assert!(holder(r"C:\Tools\1\2\3\4\5\g.exe", std::slice::from_ref(&tool)).is_some());
        assert_eq!(
            holder(r"C:\Toolsmith\g.exe", std::slice::from_ref(&tool)),
            None
        );
    }

    #[test]
    fn an_install_that_names_the_executable_holds_it_wherever_it_is() {
        let installs = [row(
            "osu!",
            "",
            r#""C:\Users\p\AppData\Local\osu!\osu!.exe",0"#,
        )];
        let osu = resolve(
            "osu",
            "osu!.exe",
            &installs,
            &at(r"C:\Users\p\AppData\Local\osu!\osu!.exe"),
        );
        assert_eq!(
            (osu.name.as_str(), osu.evidence),
            ("osu!", Evidence::Install(Source::Uninstall))
        );
    }

    #[test]
    fn the_executables_own_name_counts_unless_an_engine_wrote_it() {
        let path = r"C:\Games\Indie\indie.exe";
        let named = resolve(
            "indie",
            "indie.exe",
            &[],
            &versioned(path, "Indie Game™", ""),
        );
        assert_eq!(
            (named.name.as_str(), named.evidence),
            ("Indie Game", Evidence::Version)
        );
        let described = resolve("x", "x.exe", &[], &versioned(path, "  ", "Some Game"));
        assert_eq!(described.name, "Some Game");
        for engine in [
            "Unreal Engine",
            "UnrealGame",
            "BootstrapPackagedGame",
            "Unity",
            "Java(TM) Platform SE binary",
            "OpenJDK Platform binary",
            "indie.exe",
        ] {
            let r = resolve("indie", "indie.exe", &[], &versioned(path, engine, engine));
            assert_eq!(r.evidence, Evidence::Raw, "{engine}");
            assert_eq!(r.name, "indie");
        }
    }

    /// a clip filed under an engine's name by an older build is named as
    /// its executable's clips are now: by its own version strings, else by its
    /// executable, never by the engine's install or the engine's name; so the old
    /// folder and the new one name the same game alike, and two games in one
    /// engine's folder apart.
    #[test]
    fn a_clip_in_an_engine_s_folder_is_named_by_its_executable() {
        let installs = [Install {
            source: Source::Epic,
            name: "Unreal Engine".into(),
            folder: r"C:\Program Files\Epic Games\UE_5.4".into(),
            exe: String::new(),
            icon: String::new(),
        }];
        let exe = "ShooterGame-Win64-Shipping.exe";
        let old = resolve("Unreal Engine", exe, &installs, &Found::default());
        let new = resolve(
            "ShooterGame-Win64-Shipping",
            exe,
            &installs,
            &Found::default(),
        );
        assert_eq!(
            (old.name.as_str(), old.evidence),
            ("ShooterGame-Win64-Shipping", Evidence::Raw)
        );
        assert_eq!(old, new, "the old folder and the new one, alike");
        // Its own words, where the executable has them past the engine's.
        let path = r"C:\Games\Shooter\ShooterGame-Win64-Shipping.exe";
        let found = versioned(path, "Unreal Engine", "Shooter Game");
        let old = resolve("Unreal Engine", exe, &installs, &found);
        assert_eq!(
            (old.name.as_str(), old.evidence),
            ("Shooter Game", Evidence::Version)
        );
        // Another game in the same folder is named apart.
        let other = resolve("Unreal Engine", "Racer.exe", &installs, &Found::default());
        assert_eq!(other.name, "Racer");
        // Without an executable, nothing better is known: the folder's name.
        let none = resolve("Unreal Engine", "", &installs, &Found::default());
        assert_eq!(none.name, "Unreal Engine");
        // A game's own name is never taken for its executable's.
        let own = resolve("Left 4 Dead 2", "left4dead2.exe", &[], &Found::default());
        assert_eq!(own.name, "Left 4 Dead 2");
    }

    #[test]
    fn a_namesake_install_names_an_old_clip_without_an_executable() {
        let installs = [steam(
            "Left 4 Dead 2",
            r"C:\Program Files (x86)\Steam\steamapps\common\Left 4 Dead 2",
        )];
        let old = resolve("left4dead2", "", &installs, &Found::default());
        assert_eq!(
            (old.name.as_str(), old.evidence),
            ("Left 4 Dead 2", Evidence::Named(Source::Steam))
        );
        // A short name needs its executable to agree.
        let short = [steam("GTA", r"C:\S\steamapps\common\GTA")];
        assert_eq!(
            resolve("gta", "", &short, &Found::default()).evidence,
            Evidence::Raw
        );
        assert_eq!(
            resolve("gta", "gta.exe", &short, &Found::default()).evidence,
            Evidence::Named(Source::Steam)
        );
    }

    #[test]
    fn a_decorated_uninstall_name_gives_way_to_the_executables_own() {
        let installs = [row(
            "Roblox Player for someone",
            r"C:\Users\p\AppData\Local\Roblox",
            "",
        )];
        let path = r"C:\Users\p\AppData\Local\Roblox\Versions\version-1\RobloxPlayerBeta.exe";
        let roblox = resolve(
            "Roblox",
            "RobloxPlayerBeta.exe",
            &installs,
            &versioned(path, "Roblox", "Roblox Game Client"),
        );
        assert_eq!(
            (roblox.name.as_str(), roblox.evidence),
            ("Roblox", Evidence::Install(Source::Uninstall))
        );
        // Not a word boundary, or no own name: the row's name stands.
        let row_name = |product: &str| {
            resolve(
                "x",
                "RobloxPlayerBeta.exe",
                &installs,
                &versioned(path, product, ""),
            )
            .name
        };
        assert_eq!(row_name("Rob"), "Roblox Player for someone");
        assert_eq!(row_name("Unity"), "Roblox Player for someone");
        assert!(
            decorates("Left 4 Dead 2", "Left 4 Dead"),
            "a sequel's stale name would"
        );
        // ...but a store's manifest is never trimmed.
        let steam_install = [steam(
            "Left 4 Dead 2",
            r"C:\S\steamapps\common\Left 4 Dead 2",
        )];
        let l4d2 = resolve(
            "left4dead2",
            "left4dead2.exe",
            &steam_install,
            &versioned(
                r"C:\S\steamapps\common\Left 4 Dead 2\left4dead2.exe",
                "Left 4 Dead",
                "",
            ),
        );
        assert_eq!(l4d2.name, "Left 4 Dead 2");
    }

    #[test]
    fn a_runtimes_executable_says_nothing_of_the_game() {
        let java = r"C:\Users\p\AppData\Roaming\ModrinthApp\java\bin\javaw.exe";
        let installs = [
            row(
                "Modrinth App",
                r"C:\Users\p\AppData\Roaming\ModrinthApp",
                "",
            ),
            steam(
                "Minecraft Dungeons",
                r"C:\S\steamapps\common\Minecraft Dungeons",
            ),
        ];
        let found = versioned(java, "Azul Zulu 21", "Zulu Platform x64 Architecture");
        let minecraft = resolve("Minecraft", "javaw.exe", &installs, &found);
        assert_eq!(
            (minecraft.name.as_str(), minecraft.evidence),
            ("Minecraft", Evidence::Raw)
        );
        assert!(icon_files(&minecraft, &installs, &found).is_empty());
        assert!(named_paths("Minecraft", "JAVAW.EXE", &installs, &[java.to_owned()]).is_empty());
        assert!(search_order("Modrinth App", "javaw.exe", &installs).is_empty());
        assert!(speaks_for_game("javaw.exe.bak") && !speaks_for_game(""));
    }

    #[test]
    fn a_made_up_game_and_the_desktop_keep_their_names() {
        let installs = [steam(
            "Left 4 Dead 2",
            r"C:\S\steamapps\common\Left 4 Dead 2",
        )];
        let made_up = resolve("Zyxwv Quest", "zyxwv.exe", &installs, &Found::default());
        assert_eq!(
            (made_up.name.as_str(), made_up.evidence),
            ("Zyxwv Quest", Evidence::Raw)
        );
        let desktop = resolve(
            crate::games::DESKTOP,
            "",
            &[steam("Desktop", r"C:\S\steamapps\common\Desktop")],
            &Found::default(),
        );
        assert_eq!(desktop.evidence, Evidence::Raw);
    }

    #[test]
    fn the_search_goes_only_where_the_game_looks_likely() {
        let installs = vec![
            steam(
                "Counter-Strike 2",
                r"C:\S\steamapps\common\Counter-Strike Global Offensive",
            ),
            row("Some Tool", r"C:\Tools\Some Tool", ""),
            steam("Ready or Not", r"D:\L\steamapps\common\Ready Or Not"),
            row("Ready or Not Mod Manager", r"C:\Mods\RON", ""),
            steam("Broad", r"C:\Program Files"),
        ];
        assert_eq!(
            search_order(
                "Ready Or Not",
                "ReadyOrNotSteam-Win64-Shipping.exe",
                &installs
            ),
            vec![2, 3]
        );
        assert!(search_order("zyxwv", "zyxwv.exe", &installs).is_empty());
        // The executable's name alone is enough to look.
        assert_eq!(
            search_order("cs2", "Counter-Strike 2.exe", &installs),
            vec![0]
        );
    }

    #[test]
    fn named_paths_come_from_the_installs_then_windows_list() {
        let installs = [Install {
            source: Source::Epic,
            name: "Fortnite".into(),
            folder: r"C:\E\Fortnite".into(),
            exe: r"C:\E\Fortnite\FortniteGame\Binaries\Win64\FortniteLauncher.exe".into(),
            icon: String::new(),
        }];
        let listed = vec![
            r"C:\E\Fortnite\FortniteGame\Binaries\Win64\FortniteLauncher.exe".to_owned(),
            r"C:\Other\fortnitelauncher.EXE".to_owned(),
            r"C:\Other\else.exe".to_owned(),
        ];
        assert_eq!(
            named_paths("Fortnite", "FortniteLauncher.exe", &installs, &listed),
            vec![
                r"C:\E\Fortnite\FortniteGame\Binaries\Win64\FortniteLauncher.exe".to_owned(),
                r"C:\Other\fortnitelauncher.EXE".to_owned()
            ]
        );
        assert!(named_paths("Fortnite", "", &installs, &listed).is_empty());
    }

    #[test]
    fn a_common_executable_name_needs_a_path_that_reads_like_the_game() {
        let listed = vec![
            r"D:\Games\To the Moon\Game.exe".to_owned(),
            r"D:\Games\OneShot\Game.exe".to_owned(),
        ];
        assert_eq!(
            named_paths("To the Moon", "Game.exe", &[], &listed),
            vec![listed[0].clone()]
        );
        assert!(named_paths("Unknown RPG", "Game.exe", &[], &listed).is_empty());
        let one = &listed[1..];
        assert!(
            named_paths("Unknown RPG", "Game.exe", &[], one).is_empty(),
            "common, even alone"
        );
        assert_eq!(named_paths("OneShot", "Game.exe", &[], one), one.to_vec());
        // Found twice, a distinctive name needs the game's name in its path too.
        let twice = vec![
            r"D:\Games\A\abc.exe".to_owned(),
            r"D:\Games\Abc Saga\abc.exe".to_owned(),
        ];
        assert_eq!(
            named_paths("Abc Saga", "abc.exe", &[], &twice),
            vec![twice[1].clone()]
        );
        // Nor does a common name make an install look likely.
        let installs = [steam(
            "Game Dev Tycoon",
            r"C:\S\steamapps\common\Game Dev Tycoon",
        )];
        assert!(search_order("Unknown RPG", "Game.exe", &installs).is_empty());
    }

    #[test]
    fn an_icon_comes_from_the_executable_then_the_installs_that_vouch_for_it() {
        let game = r"C:\S\steamapps\common\Left 4 Dead 2\left4dead2.exe";
        let installs = vec![
            steam("Left 4 Dead 2", r"C:\S\steamapps\common\Left 4 Dead 2"),
            // Steam's row for the game: no folder, its own icon.
            row("Left 4 Dead 2", "", r"C:\S\steam\games\1a8d.ico"),
            row(
                "VALORANT",
                r"E:/Games/Riot Games/VALORANT/live",
                r"C:/ProgramData/Riot Games/Metadata/valorant.live/valorant.live.ico",
            ),
            row(
                "Notepad",
                r"C:\Tools\Notepad",
                r"C:\Tools\Notepad\notepad.exe",
            ),
        ];
        let found = at(game);
        let l4d2 = resolve("left4dead2", "left4dead2.exe", &installs, &found);
        assert_eq!(
            icon_files(&l4d2, &installs, &found),
            vec![game.to_owned(), r"C:\S\steam\games\1a8d.ico".to_owned()]
        );
        let shipping = r"E:\Games\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe";
        let found = at(shipping);
        let valorant = resolve("VALORANT", "VALORANT-Win64-Shipping.exe", &installs, &found);
        assert_eq!(
            icon_files(&valorant, &installs, &found),
            vec![
                shipping.to_owned(),
                r"C:/ProgramData/Riot Games/Metadata/valorant.live/valorant.live.ico".to_owned()
            ]
        );
        // Nothing vouched for the name: no other program lends its icon.
        let raw = resolve("Notepad", "", &[], &Found::default());
        assert!(icon_files(&raw, &installs, &Found::default()).is_empty());
    }

    #[test]
    fn stems_lose_their_builds_endings() {
        assert_eq!(stem("VALORANT-Win64-Shipping.exe"), "valorant");
        assert_eq!(stem("ReadyOrNot-Win64-Shipping.exe"), "readyornot");
        assert_eq!(stem("left4dead2.exe"), "left4dead2");
        assert_eq!(stem("x64.exe"), "x64");
        assert_eq!(stem("Ｇａｍｅ.exe"), "ｇａｍｅ");
        assert_eq!(
            clean("  Tom  Clancy's\tRainbow Six® Siege "),
            "Tom Clancy's Rainbow Six Siege"
        );
    }
}
