//! The library on disk: reading clips and sidecars into an index,
//! the index cache file, sidecar edits, and the trips to the Recycle Bin. What to
//! do and when is decided in [`crate::logic::library`]; this only touches files.
//!
//! A clip's video and its companions are never opened for writing here. Only the
//! sidecar is rewritten (atomically) when the user names, stars or tags a clip.

use std::collections::HashMap;
use std::fs::DirEntry;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use glint_core::edits::{self, EditList};
use glint_core::fsx::{atomic_write, not_there};
use glint_core::layout::ClipPaths;
use glint_core::library::{
    ClipEdit, ClipId, Entry, Index, Stamp, companions, folder_of, is_video_name, path_of, stem_of,
};
use glint_core::schema::{load, to_text};
use glint_core::sidecar::{Game, Sidecar};

use crate::logic::library::{Recycled, root_name};
use crate::worker::caught;

/// The top folders a library holds.
const TOPS: [&str; 2] = ["Clips", "Exports"];

fn modified_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

fn stamp_of(meta: &std::fs::Metadata) -> Stamp {
    Stamp {
        len: meta.len(),
        modified_ms: modified_ms(meta),
    }
}

/// A folder's files by name, each with its size and change time, as listing the
/// folder gives them: asking each file for its own would open every one. Whole or
/// not at all: a drive that goes away in the middle has not told the rest.
fn listed(folder: &Path) -> std::io::Result<HashMap<String, Stamp>> {
    let mut files = HashMap::new();
    for file in std::fs::read_dir(folder)? {
        let file = file?;
        if file.file_type().is_ok_and(|t| t.is_file())
            && let Ok(meta) = file.metadata()
        {
            let name = file.file_name().to_string_lossy().into_owned();
            files.insert(name, stamp_of(&meta));
        }
    }
    Ok(files)
}

/// Whether the folder holding `path` answers that it is not there. A listing's own
/// error cannot tell: it is the same for a drive that is away. A link that leads
/// nowhere is there: what Windows says of its target tells nothing sure.
fn missing(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|error| not_there(&error))
}

/// Reads the library under `root`. Sidecars whose size and change time match an
/// entry of `previous` are not read again, and a folder that does not answer, a game's
/// or one of [`TOPS`], stands as `previous` has it. An error if the library itself does
/// not answer: its drive is away, which says nothing of the clips on it.
pub fn scan(root: &Path, previous: &Index) -> std::io::Result<Index> {
    let mut index = Index::new(&root_name(root));
    index.revision = previous.revision;
    index.clock = previous.clock;
    let known: HashMap<&str, &Entry> = previous
        .entries
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let known_in = |folder: &str| {
        let within = format!("{folder}/");
        let known = previous.entries.iter();
        known.filter(move |e| e.id.starts_with(&within)).cloned()
    };
    let mut away = false;
    for top in TOPS {
        let games = std::fs::read_dir(root.join(top)).and_then(Iterator::collect);
        let games: Vec<DirEntry> = match games {
            Ok(games) => games,
            Err(_) if missing(&root.join(top)) || missing(root) => continue,
            Err(error) if away => return Err(error),
            Err(error) => {
                tracing::warn!(top, %error, "folder not listed");
                index.entries.extend(known_in(top));
                away = true;
                continue;
            }
        };
        for game in games {
            if !holds_clips(&game, root) {
                continue;
            }
            let folder = game.path();
            let game_name = game.file_name().to_string_lossy().into_owned();
            let files = match listed(&folder) {
                Ok(files) => files,
                Err(_) if missing(&folder) => continue,
                Err(error) => {
                    tracing::warn!(folder = %folder.display(), %error, "folder not listed");
                    index
                        .entries
                        .extend(known_in(&format!("{top}/{game_name}")));
                    continue;
                }
            };
            for name in files.keys().filter(|name| is_video_name(name)) {
                let id = format!("{top}/{game_name}/{name}");
                let paths = ClipPaths::for_video(&folder.join(name));
                let mut entry = read_entry(&id, &paths, &files, known.get(id.as_str()).copied());
                let sizes = paths.all().map(|path| in_listing(&files, path));
                entry.bytes = sizes.iter().flatten().map(|stamp| stamp.len).sum();
                index.entries.push(entry);
            }
        }
    }
    index.sort();
    Ok(index)
}

/// How long ago a temporary file was last written before it counts as left behind.
/// The library never shows one, so waiting costs only its space.
const SWEEP_AFTER: Duration = Duration::from_secs(24 * 3600);

/// Whether the temporary file at `path` was left behind by `now`: last written
/// [`SWEEP_AFTER`] ago, and open nowhere.
fn left_behind(path: &Path, now: SystemTime) -> bool {
    let written = std::fs::metadata(path).and_then(|m| m.modified());
    let age = written.ok().and_then(|at| now.duration_since(at).ok());
    age.is_some_and(|age| age >= SWEEP_AFTER) && !open_somewhere(path)
}

/// Whether a program, on this PC or another, has the file at `path` open. Two PCs'
/// clocks can disagree by more than a day; a file being written is open all the same.
#[cfg(windows)]
fn open_somewhere(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    // Shared with nobody, so it opens only where nobody else has it open.
    let alone = std::fs::File::options().read(true).share_mode(0).open(path);
    alone.is_err()
}

/// Elsewhere there is no such question to ask: only its age tells.
#[cfg(not(windows))]
fn open_somewhere(_path: &Path) -> bool {
    false
}

/// Removes what writes that never finished left under `root` (Glint stopped
/// mid-save: a crash, a kill, the power going): temporary files the library does
/// not show, each up to a clip's size. Another PC or account may save into the same
/// folder, so only what was [`left_behind`] by `now` goes. Returns how many went.
pub fn sweep(root: &Path, now: SystemTime) -> usize {
    let own = std::process::id();
    let mut swept = 0;
    for top in TOPS {
        let Ok(games) = std::fs::read_dir(root.join(top)) else {
            continue;
        };
        for game in games.flatten() {
            let Ok(files) = std::fs::read_dir(game.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if glint_core::fsx::left_by_another(&name, own)
                    && file.file_type().is_ok_and(|t| t.is_file())
                    && left_behind(&file.path(), now)
                    && std::fs::remove_file(file.path()).is_ok()
                {
                    swept += 1;
                }
            }
        }
    }
    swept
}

/// Whether `game`, found in the library under `root`, is a game's folder. One moved
/// to another drive with a link left in its place is, though that drive be away. A link
/// back into the library is not: its clips would show twice, and a star on one would
/// not keep the other.
fn holds_clips(game: &DirEntry, root: &Path) -> bool {
    let Ok(kind) = game.file_type() else {
        return false;
    };
    if !kind.is_symlink() {
        return kind.is_dir();
    }
    let link = game.path();
    let to = std::fs::canonicalize(&link).ok();
    let back = TOPS.iter().any(|top| {
        let top = std::fs::canonicalize(root.join(top)).ok();
        to.as_ref()
            .zip(top)
            .is_some_and(|(to, top)| to.starts_with(top))
    });
    !back && std::fs::metadata(&link).map_or(true, |to| to.is_dir())
}

/// The file at `path` as its folder's listing, `files`, has it.
fn in_listing(files: &HashMap<String, Stamp>, path: &Path) -> Option<Stamp> {
    files.get(&*path.file_name()?.to_string_lossy()).copied()
}

/// One clip's entry: from its sidecar, `known` if that is unchanged, or bare. `files`
/// is its folder's listing.
fn read_entry(
    id: &str,
    paths: &ClipPaths,
    files: &HashMap<String, Stamp>,
    known: Option<&Entry>,
) -> Entry {
    let sidecar = &paths.sidecar;
    // One not listed is asked for by itself: a listing can miss a file replaced
    // while it was made, and this one may hold a star.
    let stamp = match in_listing(files, sidecar) {
        Some(stamp) => stamp,
        None => match std::fs::metadata(sidecar) {
            Ok(meta) => stamp_of(&meta),
            Err(error) => return without_sidecar(id, &paths.video, &error),
        },
    };
    if let Some(known) = known.filter(|e| e.stamp == Some(stamp)) {
        return known.clone();
    }
    let loaded = std::fs::read_to_string(sidecar)
        .ok()
        .and_then(|text| load::<Sidecar>(&text).ok());
    if let Some(loaded) = loaded {
        Entry::from_sidecar(id, &loaded.value, stamp)
    } else {
        // Its time, and whether it is starred, are in the sidecar: unknown, so
        // the clean-up never takes it.
        tracing::warn!(sidecar = %sidecar.display(), "sidecar unreadable; the clip shows bare");
        Entry::bare(id, 0)
    }
}

/// The entry for the clip `id` when looking for its sidecar gave `error`. One that
/// is not there leaves the video's own time. One that only did not answer may hold
/// a star: the clip's time stays unknown, so the clean-up never takes it.
fn without_sidecar(id: &str, video: &Path, error: &std::io::Error) -> Entry {
    if not_there(error) {
        let modified = std::fs::metadata(video).map_or(0, |m| modified_ms(&m));
        return Entry::bare(id, modified);
    }
    tracing::warn!(clip = id, %error, "sidecar not looked up; the clip shows bare");
    Entry::bare(id, 0)
}

/// Moves files to the Recycle Bin together, never further: where the Recycle Bin
/// cannot take a file, nothing happens to it and the answer says so. The platform
/// hands one out, and it is called off the control thread.
pub type Recycler = Arc<dyn Fn(&[PathBuf]) -> Result<(), String> + Send + Sync>;

/// One trip to the Recycle Bin, as the machine asked for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecycleJob {
    /// Its number; the answer carries it.
    pub job: u64,
    /// The clip root.
    pub root: PathBuf,
    /// The clips.
    pub ids: Vec<ClipId>,
    /// Only what each clip whose video went left behind.
    pub rest: bool,
}

/// Sends clips to the Recycle Bin on a thread of its own, one job at a time and in
/// order, so the control loop never waits on the shell.
pub struct RecycleWorker {
    tx: Option<Sender<RecycleJob>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RecycleWorker {
    /// A worker moving files with `recycle`. Each job's clips, as found on disk
    /// afterwards, go to `done` with the job's number.
    pub fn start(recycle: Recycler, done: impl Fn(u64, Vec<Recycled>) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<RecycleJob>();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("glint-recycle-jobs".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let mut clips = Vec::with_capacity(job.ids.len());
                    for id in &job.ids {
                        // On quit, after the clip it is on: the rest stay in place.
                        if stopping.load(Ordering::SeqCst) {
                            return;
                        }
                        clips.push(recycle_clip(&*recycle, &job.root, id, job.rest));
                    }
                    done(job.job, clips);
                }
            });
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                tracing::error!(%error, "recycle thread not started; clips stay in place");
                None
            }
        };
        Self {
            tx: Some(tx),
            stop,
            thread,
        }
    }

    /// Queues `job`.
    pub fn send(&self, job: RecycleJob) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }

    /// Stops after the clip it is on, and waits for it. Clips not yet sent stay
    /// where they are, as a delete still in its undo time does.
    pub fn finish(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RecycleWorker {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Sends clip `id` under `root` and its companions to the Recycle Bin in one
/// operation, video first, and says what is left of it. With `rest`,
/// only what a clip whose video went left behind, and nothing at all if its video
/// is back. What does not answer is left, and nothing is moved.
fn recycle_clip(
    recycle: &(dyn Fn(&[PathBuf]) -> Result<(), String> + Send + Sync),
    root: &Path,
    id: &str,
    rest: bool,
) -> Recycled {
    let files: Vec<PathBuf> = companions(id)
        .iter()
        .filter_map(|file| path_of(root, file))
        .collect();
    let video = files.first();
    let video_back = rest && video.is_some_and(|v| v.exists());
    let there: Vec<PathBuf> = files.iter().filter(|p| p.exists()).cloned().collect();
    // Only a folder that answers says that a file is gone: not a drive that is away.
    let mut folders = video.into_iter().flat_map(|v| v.ancestors().skip(1));
    let no_folder = folders.any(|f| f.starts_with(root) && missing(f));
    let left = |file: &PathBuf| !no_folder && !missing(file);
    let error = if video_back {
        None
    } else if there.is_empty() {
        let away = files.iter().any(left);
        away.then(|| "its drive does not answer".to_owned())
    } else {
        caught(|| recycle(&there)).flatten().err()
    };
    Recycled {
        root: root.to_path_buf(),
        id: id.to_owned(),
        error,
        // The video of a rest went once: it is back only where it is seen.
        video_left: video.is_some_and(|v| if rest { v.exists() } else { left(v) }),
        companions_left: files.iter().skip(1).filter(|p| left(p)).count(),
    }
}

/// A write beside a clip, whole with its answer.
type Write = Box<dyn FnOnce() + Send>;

/// Writes what the user changes beside clips on a thread of its own, one at a time
/// and in order, so the control loop never waits on the clip drive: a disk asleep
/// takes seconds to answer, a share that went away far longer.
pub struct ClipWriter {
    tx: Option<Sender<Write>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ClipWriter {
    /// A writer with nothing to do.
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Write>();
        let thread = std::thread::Builder::new()
            .name("glint-writes".into())
            .spawn(move || rx.iter().for_each(|write| write()))
            .inspect_err(|error| tracing::error!(%error, "write thread not started"))
            .ok();
        Self {
            tx: Some(tx),
            thread,
        }
    }

    /// Queues `write`. Without its thread it runs here: late is better than lost.
    pub fn queue(&self, write: impl FnOnce() + Send + 'static) {
        let write: Write = Box::new(write);
        let left = match &self.tx {
            Some(tx) => tx.send(write).err().map(|e| e.0),
            None => Some(write),
        };
        if let Some(write) = left {
            write();
        }
    }

    /// Writes everything queued, then stops.
    pub fn finish(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ClipWriter {
    fn drop(&mut self) {
        self.finish();
    }
}

/// The index cache at `path`, if there is one that reads.
pub fn load_cache(path: &Path) -> Option<Index> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// A thread that writes the index cache, so a slow disk never holds up the control
/// thread. Writes queued meanwhile collapse into the newest.
pub struct CacheWriter {
    tx: Option<Sender<Index>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CacheWriter {
    /// A writer to `path`.
    pub fn start(path: std::path::PathBuf) -> Self {
        let (tx, rx) = mpsc::channel::<Index>();
        let thread = std::thread::Builder::new()
            .name("glint-index".into())
            .spawn(move || {
                while let Ok(mut index) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        index = newer;
                    }
                    let written = serde_json::to_vec(&index)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| atomic_write(&path, &bytes).map_err(|e| e.to_string()));
                    if let Err(error) = written {
                        tracing::warn!(%error, "library index not written; it is rebuilt next time");
                    }
                }
            })
            .ok();
        Self {
            tx: Some(tx),
            thread,
        }
    }

    /// Queues `index` to be written.
    pub fn write(&self, index: Index) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(index);
        }
    }
}

impl Drop for CacheWriter {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Applies `edit` to clip `id`'s sidecar under `root`, atomically. A clip without a
/// sidecar gets one, with what its folder and name say.
pub fn edit_sidecar(root: &Path, id: &str, edit: &ClipEdit) -> Result<(), String> {
    let video = path_of(root, id).ok_or_else(|| format!("not a clip: {id}"))?;
    let paths = ClipPaths::for_video(&video);
    let mut sidecar = match std::fs::read_to_string(&paths.sidecar) {
        Ok(text) => load::<Sidecar>(&text).map_err(|e| e.to_string())?.value,
        Err(error) if not_there(&error) => {
            let modified = std::fs::metadata(&video).map_err(|e| e.to_string())?;
            let bare = Entry::bare(id, modified_ms(&modified));
            Sidecar {
                file: video
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                game: Game {
                    name: folder_of(id).rsplit('/').next().unwrap_or("").to_owned(),
                    exe: String::new(),
                },
                started_unix_ms: bare.started_unix_ms,
                started_local: bare.started_local,
                written_by: format!("glint {}", env!("CARGO_PKG_VERSION")),
                ..Sidecar::default()
            }
        }
        Err(error) => return Err(error.to_string()),
    };
    edit.apply_to_sidecar(&mut sidecar);
    let text = to_text(&sidecar).map_err(|e| e.to_string())?;
    atomic_write(&paths.sidecar, text.as_bytes()).map_err(|e| e.to_string())?;
    tracing::info!(clip = stem_of(id), "sidecar edited");
    Ok(())
}

/// Writes `edits` as clip `id`'s edit list under `root`, atomically. The
/// clip's video must be there; it is not opened. A list that is there but cannot be
/// read (a newer Glint's, or damaged) is left as it is: it may hold edits.
pub fn write_edits(root: &Path, id: &str, edits: &EditList) -> Result<(), String> {
    let video = path_of(root, id).ok_or_else(|| format!("not a clip: {id}"))?;
    if !video.is_file() {
        return Err(format!("no such clip: {id}"));
    }
    let path = video.with_file_name(edits::file_name(stem_of(id)));
    match std::fs::read_to_string(&path) {
        Ok(text) => drop(load::<EditList>(&text).map_err(|e| e.to_string())?),
        Err(error) if not_there(&error) => {}
        Err(error) => return Err(error.to_string()),
    }
    let text = to_text(edits).map_err(|e| e.to_string())?;
    atomic_write(&path, text.as_bytes()).map_err(|e| e.to_string())?;
    tracing::info!(clip = stem_of(id), "edit list saved");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::library::Kind;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, bytes).expect("written");
    }

    fn sidecar(game: &str, local: &str) -> String {
        to_text(&Sidecar {
            game: Game {
                name: game.into(),
                exe: format!("{game}.exe"),
            },
            started_unix_ms: 1_000,
            started_local: local.into(),
            duration_ms: 30_000,
            thumbnail: Some("a.thumb.png".into()),
            ..Sidecar::default()
        })
        .expect("text")
    }

    #[test]
    fn a_scan_finds_clips_and_exports_skips_companions_and_reuses_what_did_not_change() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let clips = root.join("Clips").join("Roblox");
        write(&clips.join("a.mp4"), b"video");
        write(
            &clips.join("a.glint.json"),
            sidecar("Roblox", "2026-12-06T10:00:00").as_bytes(),
        );
        write(&clips.join("a.webcam.mp4"), b"camera");
        write(&clips.join(".b.mp4.1.0.tmp"), b"half");
        write(&clips.join("2026-12-01_09-00-00.mp4"), b"no sidecar");
        write(
            &root.join("Exports").join("Roblox").join("e.mp4"),
            b"export",
        );
        let index = scan(root, &Index::default()).expect("read");
        let ids: Vec<&str> = index.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(index.entries.len(), 3, "{ids:?}");
        let a = index.get("Clips/Roblox/a.mp4").expect("a");
        assert_eq!(a.thumbnail.as_deref(), Some("Clips/Roblox/a.thumb.png"));
        assert_eq!(a.duration_ms, 30_000);
        // Its size: the video, sidecar and camera file together.
        let sidecar_len = std::fs::metadata(clips.join("a.glint.json"))
            .expect("sidecar")
            .len();
        assert_eq!(a.bytes, 5 + sidecar_len + 6);
        let bare = index
            .get("Clips/Roblox/2026-12-01_09-00-00.mp4")
            .expect("bare");
        assert_eq!(bare.started_local, "2026-12-01T09:00:00");
        assert_eq!(
            index.get("Exports/Roblox/e.mp4").expect("e").kind,
            Kind::Export
        );
        // A second scan reuses the entry while the sidecar is the same.
        let mut previous = index.clone();
        let id = "Clips/Roblox/a.mp4";
        if let Some(e) = previous.entries.iter_mut().find(|e| e.id == id) {
            e.title = "kept from the cache".into();
        }
        let again = scan(root, &previous).expect("read");
        assert_eq!(again.get(id).expect("same").title, "kept from the cache");
    }

    /// What the folder's listing says of files written as Glint writes them is what
    /// each says itself, or every sidecar would be read again at every scan.
    #[test]
    fn a_listing_tells_a_file_s_size_and_time_as_the_file_does() {
        use std::io::Write;
        let dir = tempfile::tempdir().expect("dir");
        let (clip, sidecar) = (dir.path().join("a.mp4"), dir.path().join("a.glint.json"));
        let mut file = glint_core::fsx::NewFile::create(&clip).expect("new");
        file.write_all(&[7; 300_000]).expect("written");
        file.commit().expect("committed");
        for text in ["first", "the second, longer"] {
            atomic_write(&sidecar, text.as_bytes()).expect("written");
            let files = listed(dir.path()).expect("listed");
            assert_eq!(files.len(), 2);
            for path in [&clip, &sidecar] {
                let own = stamp_of(&std::fs::metadata(path).expect("there"));
                assert_eq!(in_listing(&files, path), Some(own), "{}", path.display());
            }
        }
    }

    /// A clip whose sidecar is there but cannot be read (a newer Glint's, or
    /// damaged) may be starred: its time is unknown, so the clean-up never takes it.
    #[test]
    fn a_clip_whose_sidecar_cannot_be_read_is_never_cleaned() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let clips = root.join("Clips").join("Roblox");
        write(&clips.join("2026-01-01_09-00-00.mp4"), b"video");
        write(
            &clips.join("2026-01-01_09-00-00.glint.json"),
            b"{\"version\": 999, \"favorite\": true}",
        );
        let now = SystemTime::now();
        let bare = clips.join("2026-01-02_09-00-00.mp4");
        write_aged(&bare, b"no sidecar", now, 2 * SWEEP_AFTER);
        write(&clips.join("2026-01-03_09-00-00.mp4"), b"the newest");
        let index = scan(root, &Index::default()).expect("read");
        let unread = index
            .get("Clips/Roblox/2026-01-01_09-00-00.mp4")
            .expect("shown");
        assert_eq!(unread.started_local, "2026-01-01T09:00:00");
        // A year on, a 30-day limit takes the clip without a sidecar, not it.
        let later = i64::MAX / 2;
        assert_eq!(
            glint_core::library::to_clean(&index.entries, later, 30, 0),
            ["Clips/Roblox/2026-01-02_09-00-00.mp4"]
        );
    }

    /// A sidecar that does not answer (a share away for a moment, a look refused)
    /// may hold a star: only one that is not there makes a clip the clean-up takes.
    #[test]
    fn a_clip_whose_sidecar_does_not_answer_is_never_cleaned() {
        use std::io::Error;
        const NO_SUCH_FILE: i32 = 2;
        const PATH_NOT_FOUND: i32 = 3;
        const ACCESS_DENIED: i32 = 5;
        const SHARE_GONE: i32 = 53;
        let dir = tempfile::tempdir().expect("dir");
        let video = dir.path().join("2026-12-02_09-00-00.mp4");
        write(&video, b"video");
        let cleaned = |code: i32| {
            let error = Error::from_raw_os_error(code);
            let entry = without_sidecar("Clips/Halo/2026-12-02_09-00-00.mp4", &video, &error);
            let newest = Entry::bare("Clips/Halo/2026-12-09_09-00-00.mp4", i64::MAX / 4);
            !glint_core::library::to_clean(&[entry, newest], i64::MAX / 2, 30, 0).is_empty()
        };
        assert!(cleaned(NO_SUCH_FILE), "it has none");
        for code in [PATH_NOT_FOUND, ACCESS_DENIED, SHARE_GONE] {
            assert!(!cleaned(code), "{}", Error::from_raw_os_error(code));
        }
    }

    /// A file `path` holding `bytes`, last written `age` before `now`.
    fn write_aged(path: &Path, bytes: &[u8], now: SystemTime, age: Duration) {
        write(path, bytes);
        std::fs::File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(now - age))
            .expect("dated");
    }

    /// An edit list that is there but cannot be read (a newer Glint's, or damaged)
    /// may hold edits: it is never written over. One that reads is replaced.
    #[test]
    fn an_edit_list_that_cannot_be_read_is_never_written_over() {
        let dir = tempfile::tempdir().expect("dir");
        let clips = dir.path().join("Clips").join("Roblox");
        let id = "Clips/Roblox/a.mp4";
        write(&clips.join("a.mp4"), b"video");
        let list = clips.join("a.edit.json");
        let edits = EditList::new(id, 1_000_000, 1);
        for there in [
            &b"{\"version\": 999, \"pieces\": []}"[..],
            b"{\"version\"",
            b"\xff",
        ] {
            write(&list, there);
            assert!(write_edits(dir.path(), id, &edits).is_err());
            assert_eq!(std::fs::read(&list).expect("kept"), there);
        }
        std::fs::remove_file(&list).expect("removed");
        write_edits(dir.path(), id, &edits).expect("a first list");
        write_edits(dir.path(), id, &edits).expect("over one that reads");
    }

    #[test]
    fn what_an_unfinished_write_left_is_swept() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let now = SystemTime::now();
        let old = SWEEP_AFTER + Duration::from_secs(60);
        let clips = root.join("Clips").join("Roblox");
        let gone = std::process::id().wrapping_add(1);
        let own = format!(".b.mp4.{}.0.tmp", std::process::id());
        write_aged(&clips.join("a.mp4"), b"video", now, old);
        let half = clips.join(format!(".b.mp4.{gone}.3.tmp"));
        write_aged(&half, b"half a clip", now, old);
        write_aged(&clips.join(&own), b"being written", now, old);
        let export = root.join("Exports").join("Roblox");
        let half_export = export.join(format!(".e.mp4.{gone}.0.tmp"));
        write_aged(&half_export, b"half an export", now, old);
        assert_eq!(sweep(root, now), 2);
        assert!(clips.join("a.mp4").exists(), "a clip stays");
        assert!(clips.join(&own).exists(), "a write under way stays");
        assert!(!half.exists());
        assert_eq!(sweep(root, now), 0);
    }

    /// Another Glint may save into the same folder (another PC on a share, another
    /// account on this one): what it is writing is never swept.
    #[test]
    fn what_another_glint_is_writing_is_not_swept() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let now = SystemTime::now();
        let clips = root.join("Clips").join("Roblox");
        let theirs = std::process::id().wrapping_add(1);
        let fresh = clips.join(format!(".a.mp4.{theirs}.1.tmp"));
        write_aged(&fresh, b"written now", now, Duration::from_secs(3600));
        let ahead = clips.join(format!(".b.mp4.{theirs}.2.tmp"));
        write(&ahead, b"dated by a clock that runs ahead");
        assert_eq!(sweep(root, now - Duration::from_secs(3 * 3600)), 0);
        assert_eq!(sweep(root, now), 0);
        assert!(fresh.exists() && ahead.exists());
    }

    /// Two clocks a day apart make a file being written now look old. It is open
    /// where it is written, and that keeps it.
    #[cfg(windows)]
    #[test]
    fn a_file_still_open_is_not_swept_however_old_it_looks() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let now = SystemTime::now();
        let theirs = std::process::id().wrapping_add(1);
        let clips = root.join("Clips").join("Roblox");
        let half = clips.join(format!(".a.mp4.{theirs}.1.tmp"));
        write_aged(&half, b"half a clip", now, 10 * SWEEP_AFTER);
        let writing = std::fs::File::options()
            .append(true)
            .open(&half)
            .expect("open");
        assert_eq!(sweep(root, now), 0);
        assert!(half.exists());
        drop(writing);
        assert_eq!(sweep(root, now), 1);
    }

    /// A Recycle Bin that panics over a clip answers that it stayed, and goes on.
    #[test]
    fn a_panic_over_one_clip_answers_and_the_next_job_runs() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().to_path_buf();
        for name in ["a.mp4", "b.mp4"] {
            write(&root.join("Clips").join("Halo").join(name), b"video");
        }
        let recycle: Recycler = Arc::new(|paths: &[PathBuf]| {
            assert!(!paths[0].ends_with("a.mp4"), "injected panic");
            std::fs::remove_file(&paths[0]).map_err(|e| e.to_string())
        });
        let (tx, rx) = mpsc::channel();
        let worker = RecycleWorker::start(recycle, move |job, clips| {
            let _ = tx.send((job, clips));
        });
        for (job, id) in [(1, "Clips/Halo/a.mp4"), (2, "Clips/Halo/b.mp4")] {
            worker.send(RecycleJob {
                job,
                root: root.clone(),
                ids: vec![id.into()],
                rest: false,
            });
        }
        let next = || rx.recv_timeout(Duration::from_secs(20)).expect("an answer");
        let (job, clips) = next();
        assert_eq!((job, clips[0].video_left), (1, true));
        assert!(clips[0].error.is_some());
        let (job, clips) = next();
        assert_eq!((job, clips[0].video_left), (2, false));
    }

    /// A clip deleted while its drive is away is still a clip: nothing of it moved, and
    /// it would be back with the drive. One whose folder was deleted meanwhile is gone.
    #[cfg(windows)]
    #[test]
    fn a_clip_whose_drive_is_away_is_not_deleted() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().join("drive").join("Glint");
        let id = "Clips/Halo/a.mp4";
        let halo = root.join("Clips").join("Halo");
        write(&halo.join("a.mp4"), b"video");
        write(&halo.join("a.peaks"), b"peaks");
        let nothing = |_: &[PathBuf]| panic!("there is nothing to move");
        let away = dir.path().join("unplugged");
        std::fs::rename(dir.path().join("drive"), &away).expect("unplugged");
        let answer = recycle_clip(&nothing, &root, id, false);
        assert!(answer.video_left && answer.error.is_some(), "{answer:?}");
        // What a recycled clip left behind waits for its drive: its video has gone.
        let rest = recycle_clip(&nothing, &root, id, true);
        assert!(!rest.video_left && rest.companions_left > 0, "{rest:?}");
        std::fs::rename(&away, dir.path().join("drive")).expect("plugged in");
        std::fs::remove_dir_all(&halo).expect("deleted");
        let answer = recycle_clip(&nothing, &root, id, false);
        assert!(!answer.video_left && answer.error.is_none(), "{answer:?}");
        assert_eq!(answer.companions_left, 0);
    }

    /// A drive that is away says nothing of its clips. A folder that is not there on
    /// one that answers holds none.
    #[cfg(windows)]
    #[test]
    fn a_library_whose_drive_is_away_is_not_an_empty_one() {
        let dir = tempfile::tempdir().expect("dir");
        // To Windows a folder inside one that is not there is as a drive that is away.
        let root = dir.path().join("drive").join("Glint");
        let clip = root.join("Clips").join("Halo").join("a.mp4");
        write(&clip, b"video");
        let known = scan(&root, &Index::default()).expect("read");
        assert_eq!(known.entries.len(), 1);
        let away = dir.path().join("unplugged");
        std::fs::rename(dir.path().join("drive"), &away).expect("unplugged");
        assert!(scan(&root, &known).is_err());
        std::fs::rename(&away, dir.path().join("drive")).expect("plugged in");
        assert_eq!(scan(&root, &known).expect("read").entries.len(), 1);
        // Deleted: the clips' folder, then the whole library.
        std::fs::remove_dir_all(root.join("Clips")).expect("deleted");
        assert!(scan(&root, &known).expect("read").entries.is_empty());
        std::fs::remove_dir_all(&root).expect("deleted");
        assert!(scan(&root, &known).expect("read").entries.is_empty());
    }

    /// files whose video is gone (deleted in Explorer, or the rest of a
    /// recycled clip) are no clip: no card, no count, no game of their own.
    #[test]
    fn files_without_their_video_are_no_clip() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let valorant = root.join("Clips").join("VALORANT");
        let stem = "2026-12-07_23-48-53";
        for ext in [
            "thumb.png",
            "peaks",
            "glint.json",
            "edit.json",
            "webcam.mp4",
        ] {
            write(&valorant.join(format!("{stem}.{ext}")), b"left");
        }
        write(&root.join("Clips").join("Roblox").join("a.mp4"), b"video");
        let index = scan(root, &Index::default()).expect("read");
        let ids: Vec<&str> = index.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["Clips/Roblox/a.mp4"]);
    }

    /// How long reading a big library takes, once whole and then with nothing changed,
    /// as after every save: `cargo test --release -- --ignored --nocapture timed`.
    #[test]
    #[ignore = "a timing, not a check: writes 40,000 small files"]
    fn a_big_library_is_read_timed() {
        const GAMES: usize = 10;
        const EACH: usize = 1_000;
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        for game in 0..GAMES {
            let folder = root.join("Clips").join(format!("Game {game}"));
            std::fs::create_dir_all(&folder).expect("dir");
            for n in 0..EACH {
                let file = |ext: &str| folder.join(format!("2026-01-01_{n:08}.{ext}"));
                let text = sidecar("Game", "2026-01-01T00:00:00");
                std::fs::write(file("mp4"), b"video").expect("written");
                std::fs::write(file("glint.json"), text).expect("written");
                std::fs::write(file("peaks"), b"peaks").expect("written");
                std::fs::write(file("thumb.png"), b"picture").expect("written");
            }
        }
        let timed = |previous: &Index| {
            let started = std::time::Instant::now();
            let index = scan(root, previous).expect("read");
            (index, started.elapsed())
        };
        let (index, whole) = timed(&Index::default());
        assert_eq!(index.entries.len(), GAMES * EACH);
        let mut again: Vec<Duration> = (0..5).map(|_| timed(&index).1).collect();
        again.sort();
        println!("{} clips: whole {whole:?}, again {again:?}", GAMES * EACH);
    }

    /// Makes `link` a link to the folder `to`: a junction, which unlike a symlink any
    /// Windows user can make.
    fn link_folder(to: &Path, link: &Path) {
        std::fs::create_dir_all(link.parent().expect("parent")).expect("dir");
        #[cfg(windows)]
        {
            let mut mklink = std::process::Command::new("cmd");
            let made = mklink
                .args(["/c", "mklink", "/J"])
                .arg(link)
                .arg(to)
                .output();
            assert!(made.expect("cmd").status.success());
        }
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(to, link).expect("linked");
    }

    /// A game's folder moved to another drive with a link left in its place is still
    /// that game's folder. A link back into the library shows no clip twice.
    #[test]
    fn a_linked_game_folder_shows_its_clips() {
        let (dir, away) = (
            tempfile::tempdir().expect("dir"),
            tempfile::tempdir().expect("dir"),
        );
        let root = dir.path();
        let clips = root.join("Clips");
        write(&away.path().join("a.mp4"), b"video");
        write(&clips.join("Halo").join("b.mp4"), b"video");
        link_folder(away.path(), &clips.join("Roblox"));
        link_folder(&clips.join("Halo"), &clips.join("Again"));
        let index = scan(root, &Index::default()).expect("read");
        let mut ids: Vec<&str> = index.entries.iter().map(|e| e.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["Clips/Halo/b.mp4", "Clips/Roblox/a.mp4"]);
    }

    /// A linked game's folder whose drive is away keeps its known clips, whichever way
    /// Windows says that the link leads nowhere. A plain folder that is gone has none.
    #[test]
    fn a_linked_game_folder_that_is_away_keeps_its_clips() {
        let (dir, drive) = (
            tempfile::tempdir().expect("dir"),
            tempfile::tempdir().expect("dir"),
        );
        let root = dir.path();
        let clips = root.join("Clips");
        let roblox = drive.path().join("plugged in").join("Roblox");
        write(&roblox.join("a.mp4"), b"video");
        write(&clips.join("Halo").join("b.mp4"), b"video");
        link_folder(&roblox, &clips.join("Roblox"));
        let known = scan(root, &Index::default()).expect("read");
        assert_eq!(known.entries.len(), 2);
        std::fs::remove_dir_all(clips.join("Halo")).expect("deleted");
        // The folder the link names alone, then the one that is in too.
        for part in [&roblox, &drive.path().join("plugged in")] {
            let away = drive.path().join("away");
            std::fs::rename(part, &away).expect("away");
            let index = scan(root, &known).expect("read");
            let ids: Vec<&str> = index.entries.iter().map(|e| e.id.as_str()).collect();
            assert_eq!(ids, ["Clips/Roblox/a.mp4"], "{}", part.display());
            std::fs::rename(&away, part).expect("back");
        }
        assert_eq!(scan(root, &known).expect("read").entries.len(), 1);
    }

    /// The exports moved to another drive with a link left in their place, and that
    /// drive away: the clips are read all the same, and the exports known stand.
    #[test]
    fn exports_that_do_not_answer_leave_the_clips_read() {
        let (dir, drive) = (
            tempfile::tempdir().expect("dir"),
            tempfile::tempdir().expect("dir"),
        );
        let root = dir.path();
        let exports = drive.path().join("plugged in").join("Exports");
        write(&exports.join("Halo").join("e.mp4"), b"export");
        link_folder(&exports, &root.join("Exports"));
        let halo = root.join("Clips").join("Halo");
        write(&halo.join("a.mp4"), b"video");
        let known = scan(root, &Index::default()).expect("read");
        assert_eq!(known.entries.len(), 2);
        write(&halo.join("b.mp4"), b"the next");
        std::fs::remove_file(halo.join("a.mp4")).expect("deleted");
        for part in [&exports, &drive.path().join("plugged in")] {
            let away = drive.path().join("away");
            std::fs::rename(part, &away).expect("away");
            let index = scan(root, &known).expect("the clips answer");
            let mut ids: Vec<&str> = index.entries.iter().map(|e| e.id.as_str()).collect();
            ids.sort_unstable();
            assert_eq!(ids, ["Clips/Halo/b.mp4", "Exports/Halo/e.mp4"]);
            std::fs::rename(&away, part).expect("back");
        }
    }

    #[test]
    fn an_edit_rewrites_only_the_sidecar_and_a_bare_clip_gets_one() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        let clips = root.join("Clips").join("Halo");
        write(&clips.join("a.mp4"), b"video bytes");
        write(
            &clips.join("a.glint.json"),
            sidecar("Halo", "2026-12-06T10:00:00").as_bytes(),
        );
        write(&clips.join("2026-12-01_09-00-00.mp4"), b"other video");
        edit_sidecar(root, "Clips/Halo/a.mp4", &ClipEdit::Favorite(true)).expect("edited");
        let text = std::fs::read_to_string(clips.join("a.glint.json")).expect("read");
        let edited = load::<Sidecar>(&text).expect("loads").value;
        assert!(edited.favorite);
        assert_eq!(edited.duration_ms, 30_000, "the rest stays");
        assert_eq!(
            std::fs::read(clips.join("a.mp4")).expect("video"),
            b"video bytes"
        );
        edit_sidecar(
            root,
            "Clips/Halo/2026-12-01_09-00-00.mp4",
            &ClipEdit::Title("first".into()),
        )
        .expect("made");
        let made =
            std::fs::read_to_string(clips.join("2026-12-01_09-00-00.glint.json")).expect("written");
        let made = load::<Sidecar>(&made).expect("loads").value;
        assert_eq!(
            (made.title.as_str(), made.game.name.as_str()),
            ("first", "Halo")
        );
        assert_eq!(made.started_local, "2026-12-01T09:00:00");
        assert!(edit_sidecar(root, "../outside.mp4", &ClipEdit::Favorite(true)).is_err());
    }

    #[test]
    fn the_cache_round_trips_and_a_bad_one_is_ignored() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("library.json");
        let mut index = Index::new("root");
        index.entries.push(Entry::bare("Clips/A/x.mp4", 3));
        {
            let writer = CacheWriter::start(path.clone());
            writer.write(index.clone());
        }
        assert_eq!(load_cache(&path), Some(index));
        std::fs::write(&path, b"{ not json").expect("written");
        assert_eq!(load_cache(&path), None);
    }
}
