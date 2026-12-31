//! The clip library, pure: entries made from sidecars, the index
//! that caches them, the edits a user makes, and the questions the Clips tab and
//! the service ask of it: the arrangement shown (search, filters, sections by game
//! and their orders), and which clips the auto-clean takes.
//!
//! The index is a cache. The sidecars (and the video files themselves) are the
//! source of truth: an index of another version, or none, is rebuilt from them, so
//! deleting it loses nothing.

use serde::{Deserialize, Serialize};

use crate::calendar::{ClockWatch, DAY_MS};
use crate::config::{ClipOrder, GameOrder, Library, TrackRole};
use crate::media::Codec;
use crate::sidecar::Sidecar;

/// The index cache's own version: a different one is thrown away and rebuilt, never
/// migrated (it holds nothing the sidecars do not). 2: each track says whether it is
/// a derived mix. 3: each clip's executable and when it was last opened.
/// 4: the bytes each clip takes on disk, for the clean-up's size limit.
pub const INDEX_VERSION: u32 = 4;

/// Longest title kept, in characters.
pub const TITLE_MAX: usize = 120;
/// Longest tag kept, in characters.
pub const TAG_MAX: usize = 40;
/// Most tags kept on one clip.
pub const TAGS_MAX: usize = 16;

/// A clip's id: its video's path under the clip root, `/`-separated, like
/// `Clips/Roblox/2026-12-06_10-00-00.mp4`. Stable while the file stays put.
pub type ClipId = String;

/// Where a clip came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Saved from the buffer (`Clips\`).
    #[default]
    Clip,
    /// Rendered by the editor (`Exports\`).
    Export,
}

/// An audio track, as a card shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// What it recorded.
    pub role: TrackRole,
    /// The game, device or app name.
    pub name: String,
    /// It only mixes tracks the clip also holds: never heard or shown,
    /// and made again from them on export.
    pub derived: bool,
}

/// A sidecar's size and change time when it was read, so a rebuild reads again only
/// what changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    /// Bytes.
    pub len: u64,
    /// Last write, ms since 1970 (any monotonic file time works; it is only compared).
    pub modified_ms: i64,
}

/// One clip in the library.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Its id.
    pub id: ClipId,
    /// Clip or export.
    pub kind: Kind,
    /// The name the user gave it; empty for none.
    pub title: String,
    /// The game's name.
    pub game: String,
    /// The game's executable file name, like `Game.exe`; empty when unknown.
    pub exe: String,
    /// Wall-clock time of its first frame, ms since 1970 UTC.
    pub started_unix_ms: i64,
    /// The same instant as local time, `YYYY-MM-DDTHH:MM:SS`: its date is the day the
    /// clip is grouped under.
    pub started_local: String,
    /// Length, ms; 0 when unknown (a video without a sidecar).
    pub duration_ms: u64,
    /// Video codec.
    pub codec: Codec,
    /// Width, pixels.
    pub width: u32,
    /// Height, pixels.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Audio tracks in file order.
    pub tracks: Vec<Track>,
    /// Whether the raw camera file is beside it.
    pub webcam: bool,
    /// Its thumbnail's path under the root, `/`-separated.
    pub thumbnail: Option<String>,
    /// Starred: kept by the auto-clean.
    pub favorite: bool,
    /// When it was last opened in the player, ms since 1970 UTC; `None` if never.
    pub viewed_unix_ms: Option<i64>,
    /// The user's tags.
    pub tags: Vec<String>,
    /// For an export: the clip it was made from.
    pub source: Option<ClipId>,
    /// Markers, ms from the start.
    pub markers: Vec<u64>,
    /// The sidecar as read (absent: none was found).
    pub stamp: Option<Stamp>,
    /// Bytes the video and its companions take on disk, when last read.
    pub bytes: u64,
}

/// The library as last read: the cache the Clips tab paints from first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    /// [`INDEX_VERSION`] when written.
    pub version: u32,
    /// The clip root it describes; another root means a rebuild.
    pub root: String,
    /// Bumped on every change, so a client knows when to ask again.
    pub revision: u64,
    /// Every clip and export, newest first.
    pub entries: Vec<Entry>,
    /// The wall clock as the service last saw it, kept here from one run to the next.
    pub clock: ClockWatch,
}

impl Index {
    /// An empty index for `root`.
    pub fn new(root: &str) -> Self {
        Self {
            version: INDEX_VERSION,
            root: root.to_owned(),
            revision: 0,
            entries: Vec::new(),
            clock: ClockWatch::default(),
        }
    }

    /// Whether this index can be used for `root`, or must be rebuilt.
    pub fn usable_for(&self, root: &str) -> bool {
        self.version == INDEX_VERSION && self.root == root
    }

    /// The entry with `id`.
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Puts the entries newest first (ties by id, so the order is stable).
    pub fn sort(&mut self) {
        self.entries.sort_by(|a, b| {
            b.started_unix_ms
                .cmp(&a.started_unix_ms)
                .then_with(|| b.id.cmp(&a.id))
        });
    }
}

/// The kind a clip id says: `Exports/...` is an export, anything else a clip.
pub fn kind_of(id: &str) -> Kind {
    if id.split('/').next() == Some("Exports") {
        Kind::Export
    } else {
        Kind::Clip
    }
}

/// Whether a file in a game folder is a clip's video: an `.mp4` that is not a raw
/// camera file (`.webcam.mp4`) or a hidden one (a save's temporary file).
pub fn is_video_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".mp4") && !lower.ends_with(".webcam.mp4") && !lower.starts_with('.')
}

/// The file an id names under `root`. `None` for an id that could leave the root
/// (`..`, a drive or an absolute path) or names nothing.
pub fn path_of(root: &std::path::Path, id: &str) -> Option<std::path::PathBuf> {
    let parts: Vec<&str> = id.split('/').collect();
    let safe = !parts.is_empty()
        && parts
            .iter()
            .all(|p| !p.is_empty() && *p != "." && *p != ".." && !p.contains(['\\', ':']));
    safe.then(|| {
        parts
            .iter()
            .fold(root.to_path_buf(), |path, p| path.join(p))
    })
}

/// The folder part of an id (`Clips/Roblox`), empty for none.
pub fn folder_of(id: &str) -> &str {
    id.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The file stem of an id (`2026-12-06_10-00-00`).
pub fn stem_of(id: &str) -> &str {
    let name = id.rsplit_once('/').map_or(id, |(_, name)| name);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

impl Entry {
    /// The entry for the clip `id` described by `sidecar`.
    pub fn from_sidecar(id: &str, sidecar: &Sidecar, stamp: Stamp) -> Self {
        let folder = folder_of(id);
        Self {
            id: id.to_owned(),
            kind: kind_of(id),
            title: sidecar.title.clone(),
            game: if sidecar.game.name.is_empty() {
                game_from_folder(folder)
            } else {
                sidecar.game.name.clone()
            },
            exe: sidecar.game.exe.clone(),
            started_unix_ms: sidecar.started_unix_ms,
            started_local: sidecar.started_local.clone(),
            duration_ms: sidecar.duration_ms,
            codec: sidecar.video.codec,
            width: sidecar.video.width,
            height: sidecar.video.height,
            fps: sidecar.video.fps,
            tracks: sidecar
                .audio
                .iter()
                .map(|a| Track {
                    role: a.role,
                    name: a.name.clone(),
                    derived: a.derived(&sidecar.audio),
                })
                .collect(),
            webcam: sidecar.webcam.is_some(),
            thumbnail: sidecar
                .thumbnail
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| join(folder, t)),
            favorite: sidecar.favorite,
            viewed_unix_ms: sidecar.viewed_unix_ms,
            tags: sidecar.tags.clone(),
            source: sidecar.source.clone().filter(|s| !s.is_empty()),
            markers: sidecar.markers.clone(),
            stamp: Some(stamp),
            // Measured on disk by whoever reads the library.
            bytes: 0,
        }
    }

    /// The entry for a video with no sidecar (its write failed, or the file was put
    /// there by hand): the game from its folder, the time from its name if it is a
    /// Glint name, and nothing else known.
    pub fn bare(id: &str, modified_unix_ms: i64) -> Self {
        let local = local_from_stem(stem_of(id));
        Self {
            id: id.to_owned(),
            kind: kind_of(id),
            game: game_from_folder(folder_of(id)),
            started_unix_ms: modified_unix_ms,
            started_local: local.unwrap_or_default(),
            ..Self::default()
        }
    }

    /// The local date it is grouped under, `YYYY-MM-DD` (empty when unknown).
    pub fn date(&self) -> &str {
        self.started_local.get(..10).unwrap_or("")
    }

    /// The name shown: the title, else nothing (the card shows its picture).
    pub fn has_title(&self) -> bool {
        !self.title.is_empty()
    }
}

/// The game a folder is named for: its last part (`Clips/Roblox` is Roblox).
fn game_from_folder(folder: &str) -> String {
    folder.rsplit('/').next().unwrap_or("").to_owned()
}

/// `YYYY-MM-DDTHH:MM:SS` from a Glint file stem `YYYY-MM-DD_HH-MM-SS[_n]`.
fn local_from_stem(stem: &str) -> Option<String> {
    let b = stem.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    let shaped = b.len() >= 19
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10)
        && b[10] == b'_'
        && digits(11..13)
        && b[13] == b'-'
        && digits(14..16)
        && b[16] == b'-'
        && digits(17..19);
    shaped.then(|| {
        format!(
            "{}T{}:{}:{}",
            &stem[..10],
            &stem[11..13],
            &stem[14..16],
            &stem[17..19]
        )
    })
}

/// A change to a clip the user makes in the library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipEdit {
    /// Its title; empty takes it away.
    Title(String),
    /// Starred or not.
    Favorite(bool),
    /// Its tags, all of them.
    Tags(Vec<String>),
    /// Opened in the player at this wall-clock time, ms since 1970 UTC.
    Viewed(i64),
}

/// A title as kept: trimmed, inner runs of space made one, at most [`TITLE_MAX`]
/// characters.
pub fn tidy_title(title: &str) -> String {
    let joined = title.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(TITLE_MAX).collect()
}

/// Tags as kept: each tidied like a title (and cut at [`TAG_MAX`]), empty ones and
/// repeats (ignoring case) dropped, first spelling kept, at most [`TAGS_MAX`].
pub fn tidy_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag: String = tidy_title(tag).chars().take(TAG_MAX).collect();
        if !tag.is_empty() && !out.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
            out.push(tag);
        }
        if out.len() == TAGS_MAX {
            break;
        }
    }
    out
}

impl ClipEdit {
    /// The edit as it will be kept (tidied).
    pub fn tidied(&self) -> Self {
        match self {
            ClipEdit::Title(t) => ClipEdit::Title(tidy_title(t)),
            ClipEdit::Favorite(f) => ClipEdit::Favorite(*f),
            ClipEdit::Tags(t) => ClipEdit::Tags(tidy_tags(t)),
            ClipEdit::Viewed(at) => ClipEdit::Viewed(*at),
        }
    }

    /// Applies the edit to a sidecar.
    pub fn apply_to_sidecar(&self, sidecar: &mut Sidecar) {
        self.apply(&mut Keys {
            title: &mut sidecar.title,
            favorite: &mut sidecar.favorite,
            tags: &mut sidecar.tags,
            viewed: &mut sidecar.viewed_unix_ms,
        });
    }

    /// Applies the edit to an index entry.
    pub fn apply_to_entry(&self, entry: &mut Entry) {
        self.apply(&mut Keys {
            title: &mut entry.title,
            favorite: &mut entry.favorite,
            tags: &mut entry.tags,
            viewed: &mut entry.viewed_unix_ms,
        });
    }

    /// Applies the edit, tidied, to the one of a clip's keys it changes.
    fn apply(&self, keys: &mut Keys<'_>) {
        match self.tidied() {
            ClipEdit::Title(t) => *keys.title = t,
            ClipEdit::Favorite(f) => *keys.favorite = f,
            ClipEdit::Tags(t) => *keys.tags = t,
            ClipEdit::Viewed(at) => *keys.viewed = Some(at),
        }
    }
}

/// The keys of a clip the user's edits change, in a sidecar or an index entry.
struct Keys<'a> {
    title: &'a mut String,
    favorite: &'a mut bool,
    tags: &'a mut Vec<String>,
    viewed: &'a mut Option<i64>,
}

/// What the Clips tab asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// Clips or exports.
    pub kind: Kind,
    /// Starred only.
    pub favorites: bool,
    /// Words that must all appear (any case) in the title, game, a tag or the date.
    pub text: String,
    /// These alone, where some are set apart (a review).
    pub among: Option<std::collections::BTreeSet<ClipId>>,
}

impl Query {
    /// Whether `entry` answers it, its game named as the entry names it.
    pub fn matches(&self, entry: &Entry) -> bool {
        self.matches_named(entry, &entry.game)
    }

    /// Whether `entry` answers it, its game shown as `name` (a display name found
    /// for it, or the entry's own): the words may be in either.
    pub fn matches_named(&self, entry: &Entry, name: &str) -> bool {
        self.admits(entry) && Self::finds(&words(&self.text), entry, name)
    }

    /// Whether the kind and the star filter let `entry` through (the text aside).
    fn admits(&self, entry: &Entry) -> bool {
        entry.kind == self.kind
            && (!self.favorites || entry.favorite)
            && (self.among.as_ref()).is_none_or(|ids| ids.contains(&entry.id))
    }

    /// Whether every one of `words` (lowercase) is in `entry`'s title, game, shown
    /// name, start or a tag, any case. No words: yes.
    fn finds(words: &[String], entry: &Entry, name: &str) -> bool {
        if words.is_empty() {
            return true;
        }
        let mut hay = String::with_capacity(
            entry.title.len() + entry.game.len() + name.len() + entry.started_local.len() + 8,
        );
        for part in [
            entry.title.as_str(),
            entry.game.as_str(),
            name,
            entry.started_local.as_str(),
        ]
        .into_iter()
        .chain(entry.tags.iter().map(String::as_str))
        {
            hay.push_str(part);
            // A line apart, so no word is found across two of them.
            hay.push('\n');
        }
        let hay = hay.to_lowercase();
        words.iter().all(|word| hay.contains(word.as_str()))
    }
}

/// A query's words, lowercase.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

/// One section of the arranged library: a game's clips
/// under its name, or, not grouped by game, the whole grid under none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// The game's name as shown; empty for the one grid of a library not grouped
    /// by game.
    pub name: String,
    /// The game as its first clip names it (what its icon is asked for by); empty
    /// for the one grid.
    pub game: String,
    /// Its clips in order, as indexes into the entries.
    pub entries: Vec<usize>,
}

/// A section being gathered, with what its games' order reads.
struct Gathering<'a> {
    name: &'a str,
    lower: String,
    game: &'a str,
    newest: i64,
    entries: Vec<usize>,
}

/// The library as shown, one deterministic pipeline: the entries
/// answering `query` (its words found in a clip's title, game, shown name, start or
/// tags), grouped by the name `name` shows each clip's game by (when
/// `prefs.by_game`; asked per clip, as an engine's folder may hold several games),
/// the sections in `prefs.games` order and the clips in each in `prefs.clips`
/// order. Every order is total: equal values fall back to recency, then to names
/// and ids, so the same input always gives the same output.
///
/// - **Recent:** a game's recency is its newest clip's start.
/// - **A to Z, Z to A:** by shown name, any case, then as written.
/// - **Viewed:** clips never opened come after those opened, newest first.
/// - **Longest, Shortest:** clips of unknown length come last.
pub fn arrange<'a>(
    entries: &'a [Entry],
    query: &Query,
    prefs: &Library,
    name: &dyn Fn(&'a Entry) -> &'a str,
) -> Vec<Section> {
    let words = words(&query.text);
    let mut sections: Vec<Gathering<'a>> = Vec::new();
    let mut by_name: std::collections::HashMap<&'a str, usize> = std::collections::HashMap::new();
    for (i, entry) in entries.iter().enumerate() {
        if !query.admits(entry) {
            continue;
        }
        let shown = name(entry);
        if !Query::finds(&words, entry, shown) {
            continue;
        }
        let key = if prefs.by_game { shown } else { "" };
        let at = *by_name.entry(key).or_insert_with(|| {
            sections.push(Gathering {
                name: key,
                lower: key.to_lowercase(),
                game: if prefs.by_game { &entry.game } else { "" },
                newest: i64::MIN,
                entries: Vec::new(),
            });
            sections.len() - 1
        });
        let section = &mut sections[at];
        section.newest = section.newest.max(entry.started_unix_ms);
        section.entries.push(i);
    }
    for section in &mut sections {
        section
            .entries
            .sort_by(|&a, &b| clip_order(prefs.clips, &entries[a], &entries[b]));
        // The game as its first clip names it, so its icon follows the order.
        if let Some(&first) = section.entries.first()
            && prefs.by_game
        {
            section.game = &entries[first].game;
        }
    }
    sections.sort_by(|a, b| game_order(prefs.games, a, b));
    sections
        .into_iter()
        .map(|s| Section {
            name: s.name.to_owned(),
            game: s.game.to_owned(),
            entries: s.entries,
        })
        .collect()
}

/// Newest first, then by id (the index's own order, [`Index::sort`]).
fn newest(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    b.started_unix_ms
        .cmp(&a.started_unix_ms)
        .then_with(|| b.id.cmp(&a.id))
}

/// Two clips in `order`, total: ties go newest first, then by id.
fn clip_order(order: ClipOrder, a: &Entry, b: &Entry) -> std::cmp::Ordering {
    use std::cmp::{Ordering, Reverse};
    // A length of 0 is unknown: last either way.
    let unknown = |e: &Entry| e.duration_ms == 0;
    match order {
        ClipOrder::Newest => newest(a, b),
        ClipOrder::Oldest => newest(b, a),
        ClipOrder::Viewed => match (a.viewed_unix_ms, b.viewed_unix_ms) {
            (Some(x), Some(y)) => y.cmp(&x).then_with(|| newest(a, b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => newest(a, b),
        },
        ClipOrder::Longest => (unknown(a), Reverse(a.duration_ms))
            .cmp(&(unknown(b), Reverse(b.duration_ms)))
            .then_with(|| newest(a, b)),
        ClipOrder::Shortest => (unknown(a), a.duration_ms)
            .cmp(&(unknown(b), b.duration_ms))
            .then_with(|| newest(a, b)),
    }
}

/// Two sections in `order`, total (their names are unique): ties go to the game
/// with the newest clip, then by name.
fn game_order(order: GameOrder, a: &Gathering<'_>, b: &Gathering<'_>) -> std::cmp::Ordering {
    let by_name = |a: &Gathering<'_>, b: &Gathering<'_>| {
        a.lower.cmp(&b.lower).then_with(|| a.name.cmp(b.name))
    };
    let recent =
        |a: &Gathering<'_>, b: &Gathering<'_>| b.newest.cmp(&a.newest).then_with(|| by_name(a, b));
    match order {
        GameOrder::Recent => recent(a, b),
        GameOrder::AToZ => by_name(a, b),
        GameOrder::ZToA => by_name(b, a),
        GameOrder::MostClips => b
            .entries
            .len()
            .cmp(&a.entries.len())
            .then_with(|| recent(a, b)),
        GameOrder::LeastClips => a
            .entries
            .len()
            .cmp(&b.entries.len())
            .then_with(|| recent(a, b)),
    }
}

/// A fingerprint of everything [`arrange`] reads but the shown names: the entries'
/// kinds, stars, ids, games, starts, lengths and openings (and, while words are
/// asked for, their titles, local starts and tags), the query and the arrangement.
/// Equal fingerprints arrange alike (but for a hash collision, which the shown
/// names' own check and the next change both outlive), so a frame whose library
/// did not change keeps the last arrangement without arranging again. Reads each
/// byte once and allocates nothing.
pub fn fingerprint(entries: &[Entry], query: &Query, prefs: &Library) -> u64 {
    let mut h = Mix::default();
    let text = !query.text.trim().is_empty();
    h.bytes(query.text.as_bytes());
    h.word(u64::from(query.favorites) << 1 | u64::from(query.kind == Kind::Export));
    h.word(query.among.as_ref().map_or(u64::MAX, |a| a.len() as u64));
    for id in query.among.iter().flatten() {
        h.bytes(id.as_bytes());
    }
    h.word(u64::from(prefs.by_game) << 16 | (prefs.games as u64) << 8 | prefs.clips as u64);
    h.word(entries.len() as u64);
    for e in entries {
        h.word(u64::from(e.favorite) << 1 | u64::from(e.kind == Kind::Export));
        h.bytes(e.id.as_bytes());
        h.bytes(e.game.as_bytes());
        h.word(e.started_unix_ms as u64);
        h.word(e.duration_ms);
        h.word(e.viewed_unix_ms.map_or(u64::MAX, |v| v as u64));
        if text {
            h.bytes(e.title.as_bytes());
            h.bytes(e.started_local.as_bytes());
            h.word(e.tags.len() as u64);
            for tag in &e.tags {
                h.bytes(tag.as_bytes());
            }
        }
    }
    h.0
}

/// A fast word-at-a-time mix (FxHash's): no allocation, not for anything an
/// adversary chooses.
#[derive(Default)]
struct Mix(u64);

impl Mix {
    const K: u64 = 0x51_7c_c1_b7_27_22_0a_95;

    fn word(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(Self::K);
    }

    /// The bytes and their length, so `"ab", "c"` and `"a", "bc"` differ.
    fn bytes(&mut self, b: &[u8]) {
        let (words, rest) = b.as_chunks::<8>();
        for w in words {
            self.word(u64::from_le_bytes(*w));
        }
        let mut w = [0u8; 8];
        w[..rest.len()].copy_from_slice(rest);
        self.word(u64::from_le_bytes(w));
        self.word(b.len() as u64);
    }
}

/// 2026-11-01, before Glint saved its first clip: an earlier time is a wrong
/// clock's, or the file was put there by hand.
const FIRST_CLIP_MS: i64 = 1_793_491_200_000;

/// Whether a clip's time can be told: Glint's own name or sidecar dates it, no
/// earlier than Glint itself.
fn dated(entry: &Entry) -> bool {
    entry.started_unix_ms >= FIRST_CLIP_MS && !entry.started_local.is_empty()
}

/// The clips the clean-up takes at `now_unix_ms`. It only ever
/// takes clips, never exports, and never a starred clip or one whose time cannot be
/// told; nor one from the last day, or from the newest clip's, so what was just saved
/// is always there to watch; nor one opened in the last day, or the one opened last,
/// which may be open since. With `days` (0: no age limit), those started more than
/// `days` days ago. With `cap_bytes` (0: no size limit), then the oldest of the rest
/// while the clips whose time can be told, starred ones included, take more than
/// `cap_bytes`. Oldest first.
pub fn to_clean(entries: &[Entry], now_unix_ms: i64, days: u32, cap_bytes: u64) -> Vec<ClipId> {
    // One it may never take for want of a time is not counted either: videos put in
    // the folder by hand would push every clip out.
    let clips = || {
        let judged = |e: &&Entry| e.kind == Kind::Clip && dated(e);
        entries.iter().filter(judged)
    };
    let mut takeable: Vec<&Entry> = clips().filter(|e| !e.favorite).collect();
    // A clock far ahead makes today's clips look old: the newest clip does not.
    let today = clips()
        .map(|e| e.started_unix_ms)
        .max()
        .map_or(now_unix_ms, |newest| newest.min(now_unix_ms))
        .saturating_sub(DAY_MS);
    let last = entries.iter().filter_map(|e| e.viewed_unix_ms).max();
    takeable.retain(|e| {
        let opened = e.viewed_unix_ms;
        opened.is_none_or(|at| at < now_unix_ms.saturating_sub(DAY_MS) && opened != last)
    });
    takeable.sort_by_key(|e| e.started_unix_ms);
    let mut total: u64 = clips().map(|e| e.bytes).sum();
    let mut taken = Vec::new();
    for e in takeable {
        let age = now_unix_ms.saturating_sub(e.started_unix_ms);
        let too_old = days > 0 && age > i64::from(days) * DAY_MS;
        let too_big = cap_bytes > 0 && total > cap_bytes;
        if e.started_unix_ms < today && (too_old || too_big) {
            total = total.saturating_sub(e.bytes);
            taken.push(e.id.clone());
        }
    }
    taken
}

/// The files that make up the clip `id` (its video and companions) under the root,
/// as ids: the video, sidecar, raw camera, peaks, thumbnail and edit list. Some
/// may not exist.
pub fn companions(id: &str) -> [String; 6] {
    let folder = folder_of(id);
    let stem = stem_of(id);
    [
        id.to_owned(),
        join(folder, &format!("{stem}.glint.json")),
        join(folder, &format!("{stem}.webcam.mp4")),
        join(folder, &format!("{stem}.peaks")),
        join(folder, &format!("{stem}.thumb.png")),
        join(folder, &crate::edits::file_name(stem)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::{AudioTrack, Game};

    /// A clip's local time, where a test only needs it to have one.
    const LOCAL: &str = "2026-12-06T10:00:00";

    fn entry(id: &str, local: &str, unix_ms: i64) -> Entry {
        Entry {
            id: id.into(),
            kind: kind_of(id),
            game: game_from_folder(folder_of(id)),
            started_local: local.into(),
            started_unix_ms: unix_ms,
            ..Entry::default()
        }
    }

    #[test]
    fn ids_name_their_kind_folder_stem_and_companions() {
        let id = "Clips/Roblox/2026-12-06_10-00-00.mp4";
        assert_eq!(kind_of(id), Kind::Clip);
        assert_eq!(kind_of("Exports/Roblox/a.mp4"), Kind::Export);
        assert_eq!(folder_of(id), "Clips/Roblox");
        assert_eq!(stem_of(id), "2026-12-06_10-00-00");
        assert_eq!(
            companions(id)[1],
            "Clips/Roblox/2026-12-06_10-00-00.glint.json"
        );
        assert_eq!(
            companions(id)[4],
            "Clips/Roblox/2026-12-06_10-00-00.thumb.png"
        );
        assert_eq!(
            companions(id)[5],
            "Clips/Roblox/2026-12-06_10-00-00.edit.json"
        );
    }

    #[test]
    fn ids_never_leave_the_root_and_only_clip_videos_count() {
        let root = std::path::Path::new("root");
        assert_eq!(
            path_of(root, "Clips/Halo/a.mp4"),
            Some(root.join("Clips").join("Halo").join("a.mp4"))
        );
        for bad in [
            "../x.mp4",
            "Clips/../../x",
            "C:/x.mp4",
            "Clips\\x",
            "",
            "Clips//a.mp4",
        ] {
            assert_eq!(path_of(root, bad), None, "{bad}");
        }
        assert!(is_video_name("2026-12-06_10-00-00.mp4"));
        assert!(is_video_name("A.MP4"));
        assert!(!is_video_name("2026-12-06_10-00-00.webcam.mp4"));
        assert!(!is_video_name(".2026-12-06_10-00-00.mp4.123.0.tmp"));
        assert!(!is_video_name(".hidden.mp4"));
        assert!(!is_video_name("a.glint.json"));
    }

    #[test]
    fn a_sidecar_makes_an_entry_with_paths_under_the_root() {
        let sidecar = Sidecar {
            file: "2026-12-06_10-00-00.mp4".into(),
            game: Game {
                name: "Roblox".into(),
                exe: "RobloxPlayerBeta.exe".into(),
            },
            started_local: "2026-12-06T10:00:00".into(),
            duration_ms: 30_000,
            audio: vec![AudioTrack::default()],
            thumbnail: Some("2026-12-06_10-00-00.thumb.png".into()),
            favorite: true,
            tags: vec!["clutch".into()],
            ..Sidecar::default()
        };
        let e = Entry::from_sidecar(
            "Clips/Roblox/2026-12-06_10-00-00.mp4",
            &sidecar,
            Stamp::default(),
        );
        assert_eq!(e.game, "Roblox");
        assert_eq!(
            e.thumbnail.as_deref(),
            Some("Clips/Roblox/2026-12-06_10-00-00.thumb.png")
        );
        assert_eq!(e.tracks.len(), 1);
        assert!(e.favorite);
        assert_eq!(e.date(), "2026-12-06");
    }

    #[test]
    fn a_video_without_a_sidecar_still_shows_by_its_folder_and_name() {
        let e = Entry::bare("Clips/Halo/2026-12-01_09-08-07_2.mp4", 5);
        assert_eq!(e.game, "Halo");
        assert_eq!(e.started_local, "2026-12-01T09:08:07");
        assert_eq!(e.started_unix_ms, 5);
        let odd = Entry::bare("Clips/Halo/my clip.mp4", 5);
        assert_eq!(odd.started_local, "");
        assert_eq!(odd.date(), "");
    }

    /// The shown names are the entries' own.
    fn own(entry: &Entry) -> &str {
        &entry.game
    }

    /// Two games shown by one other name.
    fn named(entry: &Entry) -> &str {
        match entry.game.as_str() {
            "Roblox" | "Halo" => "Zeta Arena",
            other => other,
        }
    }

    /// The ids of each section, in order.
    fn ids(entries: &[Entry], sections: &[Section]) -> Vec<(String, Vec<String>)> {
        sections
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    s.entries.iter().map(|&i| entries[i].id.clone()).collect(),
                )
            })
            .collect()
    }

    fn library() -> Vec<Entry> {
        let mut index = Index::new("root");
        index.entries = vec![
            entry("Clips/Halo/a.mp4", "2026-12-04T10:00:00", 1),
            entry("Clips/Roblox/b.mp4", "2026-12-06T09:00:00", 4),
            entry("Clips/Roblox/c.mp4", "2026-12-05T23:59:00", 3),
            entry("Clips/Roblox/d.mp4", "2026-12-06T08:00:00", 2),
            entry("Exports/Roblox/e.mp4", "2026-12-06T12:00:00", 9),
        ];
        index.sort();
        index.entries
    }

    #[test]
    fn groups_by_game_newest_game_first_and_its_clips_newest_first() {
        let entries = library();
        let shown = arrange(&entries, &Query::default(), &Library::default(), &own);
        assert_eq!(
            ids(&entries, &shown),
            [
                (
                    "Roblox".to_owned(),
                    vec![
                        "Clips/Roblox/b.mp4".to_owned(),
                        "Clips/Roblox/c.mp4".to_owned(),
                        "Clips/Roblox/d.mp4".to_owned()
                    ]
                ),
                ("Halo".to_owned(), vec!["Clips/Halo/a.mp4".to_owned()]),
            ]
        );
        assert_eq!(shown[0].game, "Roblox");
        // Exports are their own view.
        let exports = Query {
            kind: Kind::Export,
            ..Query::default()
        };
        let shown = arrange(&entries, &exports, &Library::default(), &own);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].entries.len(), 1);
    }

    #[test]
    fn games_sort_by_recency_name_either_way_and_count_with_ties_to_recency() {
        let mut entries = library();
        entries.push(entry("Clips/apex/f.mp4", "2026-12-01T10:00:00", 0));
        entries.push(entry("Clips/apex/g.mp4", "2026-12-01T11:00:00", 0));
        let order = |games: GameOrder| {
            let prefs = Library {
                games,
                ..Library::default()
            };
            arrange(&entries, &Query::default(), &prefs, &own)
                .into_iter()
                .map(|s| s.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(GameOrder::Recent), ["Roblox", "Halo", "apex"]);
        // Any case: "apex" before "Halo".
        assert_eq!(order(GameOrder::AToZ), ["apex", "Halo", "Roblox"]);
        assert_eq!(order(GameOrder::ZToA), ["Roblox", "Halo", "apex"]);
        assert_eq!(order(GameOrder::MostClips), ["Roblox", "apex", "Halo"]);
        assert_eq!(order(GameOrder::LeastClips), ["Halo", "apex", "Roblox"]);
    }

    #[test]
    fn clips_sort_by_age_views_and_length_unknown_and_unopened_last() {
        let mut entries = library();
        let set = |entries: &mut [Entry], id: &str, ms: u64, viewed: Option<i64>| {
            let e = entries.iter_mut().find(|e| e.id == id).expect("entry");
            e.duration_ms = ms;
            e.viewed_unix_ms = viewed;
        };
        set(&mut entries, "Clips/Roblox/b.mp4", 30_000, None);
        set(&mut entries, "Clips/Roblox/c.mp4", 0, Some(5));
        set(&mut entries, "Clips/Roblox/d.mp4", 10_000, Some(9));
        let order = |clips: ClipOrder| {
            let prefs = Library {
                clips,
                ..Library::default()
            };
            let shown = arrange(&entries, &Query::default(), &prefs, &own);
            shown[0]
                .entries
                .iter()
                .map(|&i| stem_of(&entries[i].id).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(order(ClipOrder::Newest), ["b", "c", "d"]);
        assert_eq!(order(ClipOrder::Oldest), ["d", "c", "b"]);
        assert_eq!(order(ClipOrder::Viewed), ["d", "c", "b"]);
        assert_eq!(order(ClipOrder::Longest), ["b", "d", "c"]);
        assert_eq!(order(ClipOrder::Shortest), ["d", "b", "c"]);
    }

    #[test]
    fn ungrouped_is_one_grid_in_the_clips_order_and_names_are_searched() {
        let entries = library();
        let prefs = Library {
            by_game: false,
            clips: ClipOrder::Oldest,
            ..Library::default()
        };
        let shown = arrange(&entries, &Query::default(), &prefs, &own);
        assert_eq!(shown.len(), 1);
        assert_eq!((shown[0].name.as_str(), shown[0].game.as_str()), ("", ""));
        let stems: Vec<&str> = shown[0]
            .entries
            .iter()
            .map(|&i| stem_of(&entries[i].id))
            .collect();
        assert_eq!(stems, ["a", "d", "c", "b"]);
        // A game shown by another name is found, and sorted, by it; two raw names
        // shown alike are one section.
        let query = Query {
            text: "zeta".into(),
            ..Query::default()
        };
        let shown = arrange(&entries, &query, &Library::default(), &named);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].name, "Zeta Arena");
        assert_eq!(shown[0].game, "Roblox", "its first clip's game");
        assert_eq!(shown[0].entries.len(), 4);
        // Nothing found, nothing shown; nothing at all, the same.
        let none = Query {
            text: "nothing here".into(),
            ..Query::default()
        };
        assert!(arrange(&entries, &none, &Library::default(), &own).is_empty());
        assert!(arrange(&[], &Query::default(), &Library::default(), &own).is_empty());
    }

    #[test]
    fn the_fingerprint_moves_with_what_the_arrangement_reads_only() {
        let entries = library();
        let q = Query::default();
        let prefs = Library::default();
        let base = fingerprint(&entries, &q, &prefs);
        assert_eq!(base, fingerprint(&library(), &q, &prefs));
        let mut titled = entries.clone();
        titled[0].title = "Clutch".into();
        assert_eq!(base, fingerprint(&titled, &q, &prefs), "no words asked for");
        let worded = Query {
            text: "c".into(),
            ..Query::default()
        };
        assert_ne!(
            fingerprint(&entries, &worded, &prefs),
            fingerprint(&titled, &worded, &prefs)
        );
        let mut viewed = entries.clone();
        viewed[1].viewed_unix_ms = Some(1);
        assert_ne!(base, fingerprint(&viewed, &q, &prefs));
        let mut moved = entries.clone();
        moved[2].game = "Halo".into();
        assert_ne!(base, fingerprint(&moved, &q, &prefs));
        let flat = Library {
            by_game: false,
            ..Library::default()
        };
        assert_ne!(base, fingerprint(&entries, &q, &flat));
        assert_ne!(base, fingerprint(&entries[1..], &q, &prefs));
    }

    #[test]
    fn search_needs_every_word_in_title_game_tags_or_date() {
        let mut e = entry("Clips/Roblox/b.mp4", "2026-12-06T09:00:00", 4);
        e.title = "Big Win".into();
        e.tags = vec!["Clutch".into()];
        let q = |text: &str| Query {
            text: text.into(),
            ..Query::default()
        };
        assert!(q("").matches(&e));
        assert!(q("roblox clutch").matches(&e));
        assert!(q("big 2026-12").matches(&e));
        assert!(!q("roblox loss").matches(&e));
        let starred = Query {
            favorites: true,
            ..Query::default()
        };
        assert!(!starred.matches(&e));
        e.favorite = true;
        assert!(starred.matches(&e));
    }

    #[test]
    fn edits_are_tidied_and_land_in_the_sidecar_and_the_entry() {
        let mut sidecar = Sidecar::default();
        let mut e = Entry::default();
        let edits = [
            ClipEdit::Title("  the   clutch  ".into()),
            ClipEdit::Favorite(true),
            ClipEdit::Tags(vec![
                " win ".into(),
                "WIN".into(),
                String::new(),
                "ranked".into(),
            ]),
        ];
        for edit in &edits {
            edit.apply_to_sidecar(&mut sidecar);
            edit.apply_to_entry(&mut e);
        }
        assert_eq!(sidecar.title, "the clutch");
        assert!(sidecar.favorite);
        assert_eq!(sidecar.tags, ["win", "ranked"]);
        assert_eq!((e.title.as_str(), e.favorite), ("the clutch", true));
        assert_eq!(e.tags, sidecar.tags);
        let long = "x".repeat(TITLE_MAX + 50);
        assert_eq!(tidy_title(&long).chars().count(), TITLE_MAX);
    }

    #[test]
    fn the_auto_clean_takes_old_unstarred_clips_only_and_never_when_off() {
        let day = DAY_MS;
        let now = FIRST_CLIP_MS + 100 * day;
        let mut old = entry("Clips/A/old.mp4", LOCAL, now - 31 * day);
        let fresh = entry("Clips/A/fresh.mp4", LOCAL, now - 2 * day);
        let export = entry("Exports/A/old.mp4", LOCAL, now - 90 * day);
        let mut starred = entry("Clips/A/star.mp4", LOCAL, now - 90 * day);
        starred.favorite = true;
        // Times that cannot be told: none, one from before Glint (a PC whose clock
        // had stopped), and a file put there by hand under a name of its own.
        let unknown = entry("Clips/A/unknown.mp4", LOCAL, 0);
        let stopped = entry("Clips/A/stopped.mp4", LOCAL, FIRST_CLIP_MS - 400 * day);
        let by_hand = entry("Clips/A/holiday.mp4", "", now - 90 * day);
        let all = [
            old.clone(),
            fresh,
            export,
            starred,
            unknown,
            stopped,
            by_hand,
        ];
        assert_eq!(to_clean(&all, now, 30, 0), ["Clips/A/old.mp4"]);
        assert!(to_clean(&all, now, 0, 0).is_empty());
        old.favorite = true;
        assert!(to_clean(&[old], now, 30, 0).is_empty());
        // The newest clip's day stays however old the clock says it is: back after two
        // months, the last session is still there.
        let last = entry("Clips/A/last.mp4", LOCAL, now);
        let same_day = entry("Clips/A/same.mp4", LOCAL, now - day);
        let before = entry("Clips/A/before.mp4", LOCAL, now - day - 1);
        assert_eq!(
            to_clean(&[last, same_day, before], now + 60 * day, 30, 0),
            ["Clips/A/before.mp4"]
        );
    }

    #[test]
    fn the_size_limit_takes_the_oldest_clips_until_they_fit_but_never_todays() {
        let day = DAY_MS;
        let now = FIRST_CLIP_MS + 100 * day;
        let gb = 1u64 << 30;
        let clip = |id: &str, days_ago: i64, size: u64| Entry {
            bytes: size * gb,
            ..entry(id, LOCAL, now - days_ago * day)
        };
        let mut starred = clip("Clips/A/star.mp4", 40, 30);
        starred.favorite = true;
        let export = Entry {
            bytes: 500 * gb,
            ..entry("Exports/A/big.mp4", LOCAL, now - 50 * day)
        };
        let all = [
            clip("Clips/A/today.mp4", 0, 20),
            clip("Clips/A/new.mp4", 2, 10),
            clip("Clips/A/mid.mp4", 10, 10),
            clip("Clips/A/old.mp4", 30, 10),
            starred,
            export,
        ];
        // 80 GB of clips (the export not counted) over a 50 GB limit: the oldest
        // unstarred go, oldest first, until 50 GB is left.
        assert_eq!(
            to_clean(&all, now, 0, 50 * gb),
            ["Clips/A/old.mp4", "Clips/A/mid.mp4", "Clips/A/new.mp4"]
        );
        assert_eq!(to_clean(&all, now, 0, 70 * gb), ["Clips/A/old.mp4"]);
        assert!(to_clean(&all, now, 0, 80 * gb).is_empty());
        // Below what starred clips and today's take, the rest go, and those stay.
        assert_eq!(to_clean(&all, now, 0, gb).len(), 3);
        // Videos put in the folder by hand are never taken, so what they weigh pushes
        // no clip out.
        let by_hand = Entry {
            started_local: String::new(),
            ..clip("Clips/A/2025 recordings.mp4", 0, 100)
        };
        let with_it: Vec<Entry> = all.iter().cloned().chain([by_hand]).collect();
        assert!(to_clean(&with_it, now, 0, 80 * gb).is_empty());
        assert_eq!(to_clean(&with_it, now, 0, 70 * gb), ["Clips/A/old.mp4"]);
        // A clock years ahead: the newest clip's day still stays.
        assert_eq!(to_clean(&all, now + 4000 * day, 0, gb).len(), 3);
        // Both limits: the age's first, then the size's.
        assert_eq!(
            to_clean(&all, now, 20, 60 * gb),
            ["Clips/A/old.mp4", "Clips/A/mid.mp4"]
        );
    }

    /// The oldest clips are what the clean-up takes first, and what the user goes
    /// through to keep the good ones: one opened in the last day stays under either
    /// limit, and so does the one opened last, which may be open since.
    #[test]
    fn the_clean_up_leaves_what_was_just_opened() {
        const HOUR: i64 = DAY_MS / 24;
        let now = FIRST_CLIP_MS + 100 * DAY_MS;
        let clip = |id: &str, age: i64, opened: Option<i64>| Entry {
            viewed_unix_ms: opened.map(|ago| now - ago),
            bytes: 100,
            ..entry(id, LOCAL, now - age * DAY_MS)
        };
        let newest = clip("Clips/A/new.mp4", 0, None);
        let old = clip("Clips/A/old.mp4", 90, None);
        let opened = clip("Clips/A/opened.mp4", 91, Some(HOUR));
        let earlier = clip("Clips/A/earlier.mp4", 92, Some(25 * HOUR));
        let all = [newest.clone(), old, opened, earlier];
        for (days, cap) in [(30, 0), (0, 1)] {
            assert_eq!(
                to_clean(&all, now, days, cap),
                ["Clips/A/earlier.mp4", "Clips/A/old.mp4"]
            );
        }
        // Open for three days in a window left on: nothing was opened after it.
        let open = clip("Clips/A/open.mp4", 91, Some(3 * DAY_MS));
        let before = clip("Clips/A/before.mp4", 90, Some(4 * DAY_MS));
        let mut all = vec![newest, open, before];
        assert_eq!(to_clean(&all, now, 30, 1), ["Clips/A/before.mp4"]);
        // Something else was, though it be an export: it is open no more.
        all.push(clip("Exports/A/shown.mp4", 1, Some(2 * DAY_MS)));
        assert_eq!(to_clean(&all, now, 30, 1).len(), 2);
    }

    #[test]
    fn an_index_of_another_version_or_root_is_rebuilt() {
        let index = Index::new("D:/Videos/Glint");
        assert!(index.usable_for("D:/Videos/Glint"));
        assert!(!index.usable_for("E:/Clips"));
        let old = Index {
            version: INDEX_VERSION + 1,
            ..index
        };
        assert!(!old.usable_for("D:/Videos/Glint"));
    }
}
