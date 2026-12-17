//! The library on disk: reading clips and sidecars into an index,
//! the index cache file, sidecar edits, and the trips to the Recycle Bin. What to
//! do and when is decided in [`crate::logic::library`]; this only touches files.
//!
//! A clip's video and its companions are never opened for writing here. Only the
//! sidecar is rewritten (atomically) when the user names, stars or tags a clip.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::UNIX_EPOCH;

use glint_core::edits::{self, EditList};
use glint_core::fsx::atomic_write;
use glint_core::layout::ClipPaths;
use glint_core::library::{
    ClipEdit, ClipId, Entry, Index, Stamp, companions, folder_of, is_video_name, path_of, stem_of,
};
use glint_core::schema::{load, to_text};
use glint_core::sidecar::{Game, Sidecar};

use crate::logic::library::{Recycled, root_name};

/// The top folders a library holds.
const TOPS: [&str; 2] = ["Clips", "Exports"];

fn modified_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Reads the library under `root`. Sidecars whose size and change time match an
/// entry of `previous` are not read again.
pub fn scan(root: &Path, previous: &Index) -> Index {
    let mut index = Index::new(&root_name(root));
    index.revision = previous.revision;
    for top in TOPS {
        let Ok(games) = std::fs::read_dir(root.join(top)) else {
            continue;
        };
        for game in games.flatten() {
            if !game.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let game_name = game.file_name().to_string_lossy().into_owned();
            let Ok(files) = std::fs::read_dir(game.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if !is_video_name(&name) || !file.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                let id = format!("{top}/{game_name}/{name}");
                let video = file.path();
                let mut entry = read_entry(&id, &video, previous);
                entry.bytes = bytes_of(&video);
                index.entries.push(entry);
            }
        }
    }
    index.sort();
    index
}

/// Bytes the clip's video and its companions take; those missing take none.
fn bytes_of(video: &Path) -> u64 {
    ClipPaths::for_video(video)
        .all()
        .iter()
        .filter_map(|path| std::fs::metadata(path).ok())
        .map(|meta| meta.len())
        .sum()
}

/// One clip's entry: from its sidecar, unchanged ones from `previous`, or bare.
fn read_entry(id: &str, video: &Path, previous: &Index) -> Entry {
    let sidecar = ClipPaths::for_video(video).sidecar;
    let Ok(meta) = std::fs::metadata(&sidecar) else {
        let modified = std::fs::metadata(video).map_or(0, |m| modified_ms(&m));
        return Entry::bare(id, modified);
    };
    let stamp = Stamp {
        len: meta.len(),
        modified_ms: modified_ms(&meta),
    };
    if let Some(known) = previous.get(id).filter(|e| e.stamp == Some(stamp)) {
        return known.clone();
    }
    let loaded = std::fs::read_to_string(&sidecar)
        .ok()
        .and_then(|text| load::<Sidecar>(&text).ok());
    if let Some(loaded) = loaded {
        Entry::from_sidecar(id, &loaded.value, stamp)
    } else {
        tracing::warn!(sidecar = %sidecar.display(), "sidecar unreadable; the clip shows bare");
        let modified = std::fs::metadata(video).map_or(0, |m| modified_ms(&m));
        Entry::bare(id, modified)
    }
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
/// is back.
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
    let video_back = rest && files.first().is_some_and(|v| v.exists());
    let there: Vec<PathBuf> = files.iter().filter(|p| p.exists()).cloned().collect();
    let error = if video_back || there.is_empty() {
        None
    } else {
        recycle(&there).err()
    };
    Recycled {
        root: root.to_path_buf(),
        id: id.to_owned(),
        error,
        video_left: files.first().is_some_and(|v| v.exists()),
        companions_left: files.iter().skip(1).filter(|p| p.exists()).count(),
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
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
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
/// clip's video must be there; it is not opened.
pub fn write_edits(root: &Path, id: &str, edits: &EditList) -> Result<(), String> {
    let video = path_of(root, id).ok_or_else(|| format!("not a clip: {id}"))?;
    if !video.is_file() {
        return Err(format!("no such clip: {id}"));
    }
    let path = video.with_file_name(edits::file_name(stem_of(id)));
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
        let index = scan(root, &Index::default());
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
        let again = scan(root, &previous);
        assert_eq!(again.get(id).expect("same").title, "kept from the cache");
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
        let index = scan(root, &Index::default());
        let ids: Vec<&str> = index.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["Clips/Roblox/a.mp4"]);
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
