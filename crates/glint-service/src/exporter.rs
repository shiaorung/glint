//! Runs one export on the calling thread: the clip and its companions are
//! only ever opened for reading; the export, its thumbnail, peaks and sidecar are new
//! files in `Exports`, the video written beside its name and moved into it whole.
//! A cancelled or failed export leaves nothing behind.
//!
//! What the export does is decided by [`glint_editor::plan`] and
//! [`glint_editor::output`]; this reads, writes, and runs the backend the platform
//! gives it.

use std::fs::File as FsFile;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use glint_capture::THUMBNAIL;
use glint_core::edits::EditList;
use glint_core::fsx::{NewFile, atomic_write};
use glint_core::ipc::{ExportState, Failure};
use glint_core::layout::ClipPaths;
use glint_core::library::{Entry, folder_of, path_of, stem_of};
use glint_core::peaks;
use glint_core::schema::{load, to_text};
use glint_core::share::{self, Next, Picture, Refused};
use glint_core::sidecar::{Game, Sidecar};
use glint_editor::output::{Made, output_id, share_tag, sidecar};
use glint_editor::plan::remix;
use glint_editor::{Backend, ExportError, Exported, Render, Source, export_to, plan, render};
use glint_mux::mp4::{File, index};
use glint_ui::text::{Caption, Fonts};

use crate::logic::exports::ExportOrder;
use crate::saver::png;

/// Exports one clip number cannot pass: past it something is wrong with the folder.
const MAX_NUMBER: u32 = 10_000;

/// Hears progress: a share's encode (from 1; 0 for an export) and how far it is
/// (0 to 1). Answering `false` stops the export.
pub type Progress<'a> = dyn FnMut(u32, f32) -> bool + 'a;

/// How an export or share stopped short.
#[derive(Debug)]
enum Stop {
    /// The export failed, or was stopped.
    Export(ExportError),
    /// A share's clip is longer than its preset allows.
    TooLong,
    /// A share cannot be fitted to its cap.
    WontFit,
}

impl<E: Into<ExportError>> From<E> for Stop {
    fn from(e: E) -> Self {
        Stop::Export(e.into())
    }
}

/// Runs `order` with a backend made by `make` (from the picture file's path and
/// index), and says how it ended.
pub fn run<B: Backend>(
    order: &ExportOrder,
    make: impl FnOnce(&Path, &File) -> Result<B, ExportError>,
    progress: &mut Progress<'_>,
) -> ExportState {
    match attempt(order, make, progress) {
        Ok(id) => {
            tracing::info!(export = %id, "exported");
            ExportState::Done(id)
        }
        Err(Stop::Export(ExportError::Cancelled)) => {
            tracing::info!("export cancelled");
            ExportState::Cancelled
        }
        Err(Stop::Export(ExportError::Write(ErrorKind::StorageFull, _))) => {
            tracing::warn!("export failed: the disk is full");
            ExportState::Failed(Failure::DiskFull)
        }
        Err(Stop::Export(error)) => {
            tracing::warn!(%error, "export failed");
            ExportState::Failed(Failure::Io(error.to_string()))
        }
        Err(Stop::TooLong) => {
            tracing::info!("share refused: the clip is longer than its preset allows");
            ExportState::Failed(Failure::TooLong)
        }
        Err(Stop::WontFit) => {
            tracing::info!("share refused: it does not fit its preset's cap");
            ExportState::Failed(Failure::WontFit)
        }
    }
}

fn read_index(path: &Path) -> Result<File, ExportError> {
    let mut file = FsFile::open(path).map_err(|e| ExportError::Read(e.to_string()))?;
    index(&mut file).map_err(|e| ExportError::Read(e.to_string()))
}

fn open(path: &Path) -> Result<FsFile, ExportError> {
    FsFile::open(path).map_err(|e| ExportError::Read(e.to_string()))
}

/// The clip's sidecar, or what its folder and name say when it has none.
fn source_sidecar(id: &str, paths: &ClipPaths) -> Sidecar {
    if let Some(loaded) = std::fs::read_to_string(&paths.sidecar)
        .ok()
        .and_then(|text| load::<Sidecar>(&text).ok())
    {
        return loaded.value;
    }
    let bare = Entry::bare(id, 0);
    Sidecar {
        game: Game {
            name: folder_of(id).rsplit('/').next().unwrap_or("").to_owned(),
            exe: String::new(),
        },
        started_unix_ms: bare.started_unix_ms,
        started_local: bare.started_local,
        ..Sidecar::default()
    }
}

/// The first output name of `source` tagged `tag` free under `root`, with its
/// path: free only when none of its files is there.
fn free_name(root: &Path, source: &str, tag: &str) -> Result<(String, PathBuf), ExportError> {
    for n in 1..=MAX_NUMBER {
        let id = output_id(source, tag, n);
        let path = path_of(root, &id)
            .ok_or_else(|| ExportError::Unsupported(format!("no export name for {source}")))?;
        let taken = ClipPaths::for_video(&path).all().iter().any(|p| p.exists());
        if !taken {
            return Ok((id, path));
        }
    }
    Err(ExportError::Unsupported(format!(
        "{MAX_NUMBER} exports of {source} already"
    )))
}

fn written(e: std::io::Error) -> ExportError {
    ExportError::from(e)
}

/// The clip being exported: read only. It may be deleted while the export runs, so
/// what lies beside its video is read before.
struct Opened {
    /// The clip's video.
    video: PathBuf,
    /// Its sidecar, or what its name says.
    source: Sidecar,
    /// Its waveform, if it has one that reads.
    peaks: Option<peaks::Peaks>,
    /// Its index (the sound comes from here).
    clip: File,
    /// The pictures' file: the clip, or its webcam file.
    picture_path: PathBuf,
    /// That file's index.
    picture: File,
    /// Its derived mixes, from its sidecar.
    mixes: Vec<(usize, Vec<usize>)>,
}

fn open_clip(order: &ExportOrder) -> Result<Opened, ExportError> {
    let video = path_of(&order.root, &order.id)
        .ok_or_else(|| ExportError::Read(format!("not a clip: {}", order.id)))?;
    let paths = ClipPaths::for_video(&video);
    let clip = read_index(&video)?;
    let (picture_path, picture) = if order.edits.webcam {
        if !paths.webcam.exists() {
            return Err(ExportError::Unsupported(
                "the clip has no webcam file".into(),
            ));
        }
        (paths.webcam.clone(), read_index(&paths.webcam)?)
    } else {
        (video.clone(), clip.clone())
    };
    // Indexes the file does not have (a sidecar out of step with it) mix nothing.
    let tracks = clip.audio.len();
    let source = source_sidecar(&order.id, &paths);
    let mixes = glint_core::sidecar::mixes(&source.audio)
        .into_iter()
        .filter(|(d, from)| *d < tracks && from.iter().all(|j| *j < tracks))
        .collect();
    let peaks = std::fs::read(&paths.peaks)
        .ok()
        .and_then(|bytes| peaks::decode(&bytes).ok());
    Ok(Opened {
        video,
        source,
        peaks,
        clip,
        picture_path,
        picture,
        mixes,
    })
}

/// Writes `plan` to a new file at `target`, not yet in place: the caller commits
/// it, or drops it and nothing is left.
fn write<B: Backend>(
    opened: &Opened,
    plan: &glint_editor::Plan,
    backend: &mut B,
    target: &Path,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(Exported, NewFile), ExportError> {
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder).map_err(written)?;
    }
    let begin = || {
        let source = Source {
            video: &opened.picture,
            video_data: open(&opened.picture_path)?,
            audio: &opened.clip.audio,
            audio_data: open(&opened.video)?,
        };
        Ok((source, NewFile::create(target).map_err(written)?))
    };
    export_to(plan, begin, backend, progress)
}

fn attempt<B: Backend>(
    order: &ExportOrder,
    make: impl FnOnce(&Path, &File) -> Result<B, ExportError>,
    progress: &mut Progress<'_>,
) -> Result<String, Stop> {
    let opened = open_clip(order)?;
    let Some(share) = &order.share else {
        let mut plan = plan(&opened.picture, &opened.clip.audio, &order.edits)?;
        remix(&mut plan, &opened.mixes, &order.edits);
        draw_titles(&mut plan, &mut None);
        let (id, target) = free_name(&order.root, &order.id, "edit")?;
        let mut backend = make(&opened.picture_path, &opened.picture)?;
        let (done, out) = write(&opened, &plan, &mut backend, &target, &mut |s| {
            progress(0, s)
        })?;
        out.commit().map_err(written)?;
        companions(order, &opened, &order.edits, &plan, &done, &target);
        return Ok(id);
    };
    // A share: the preset's shape, then the ladder from the first guess down until
    // a render fits the cap. Each try is written aside and kept only if it fits.
    let (preset, ladder) = (&share.preset, &share.ladder);
    let track = &opened.picture.track;
    let frame = order.edits.frame((track.width, track.height));
    let mut edits = order.edits.clone();
    edits.crop = share::crop(preset, &order.edits, frame)
        .into_iter()
        .collect();
    let base = plan(&opened.picture, &opened.clip.audio, &edits)?;
    let seconds = base.duration_us as f64 / 1e6;
    let picture = Picture {
        width: base.size.0,
        height: base.size.1,
        fps: base.settings.fps,
    };
    let mut at = share::first(preset, ladder, picture, seconds).map_err(|r| match r {
        Refused::TooLong { .. } => Stop::TooLong,
        Refused::TooSmall { .. } => Stop::WontFit,
    })?;
    let (id, target) = free_name(&order.root, &order.id, &share_tag(&preset.name))?;
    let mut backend = make(&opened.picture_path, &opened.picture)?;
    let mut fonts = None;
    loop {
        let r = Render {
            codec: preset.codec,
            bitrate: u64::from(at.video_kbps) * 1000,
            size: (at.width, at.height),
            every: at.every,
        };
        let mut plan = render(
            &opened.picture,
            &opened.clip.audio,
            &edits,
            &opened.mixes,
            &r,
        )?;
        draw_titles(&mut plan, &mut fonts);
        let number = at.number;
        let (done, out) = write(&opened, &plan, &mut backend, &target, &mut |s| {
            progress(number, s)
        })?;
        tracing::info!(
            attempt = at.number,
            width = at.width,
            height = at.height,
            fps = at.fps,
            video_kbps = at.video_kbps,
            bytes = done.bytes,
            cap = share::cap_bytes(preset),
            "share encoded"
        );
        match share::next(preset, ladder, picture, seconds, &at, done.bytes) {
            Next::Fits => {
                out.commit().map_err(written)?;
                companions(order, &opened, &edits, &plan, &done, &target);
                return Ok(id);
            }
            Next::Retry(next) => at = next,
            Next::GiveUp => return Err(Stop::WontFit),
        }
    }
}

/// Each title's words drawn at the export's size and placed. The fonts are read once, on the first title. A
/// title that draws nothing is left off.
fn draw_titles(plan: &mut glint_editor::Plan, fonts: &mut Option<Fonts>) {
    if plan.titles.is_empty() {
        return;
    }
    let fonts = fonts.get_or_insert_with(|| Fonts::with_system(glint_ui::text::FAMILY));
    let size = plan.size;
    for t in &mut plan.titles {
        let caption = Caption::title(&t.title.words);
        let Some(drawn) = fonts.caption(&caption, t.height(size.1)) else {
            continue;
        };
        let at = t.place(size, (drawn.width, drawn.height));
        let picture = glint_core::media::Bgra {
            width: drawn.width,
            height: drawn.height,
            data: std::sync::Arc::from(drawn.bgra),
        };
        t.picture = Some((picture, at));
    }
}

/// The export's thumbnail, peaks and sidecar beside it. Each is written whole or
/// not at all, and the library shows the export either way.
fn companions(
    order: &ExportOrder,
    opened: &Opened,
    edits: &EditList,
    plan: &glint_editor::Plan,
    done: &Exported,
    target: &Path,
) {
    let made_paths = ClipPaths::for_video(target);
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let thumbnail = done
        .thumbnail
        .as_ref()
        .and_then(|t| png(&t.fit(THUMBNAIL.0, THUMBNAIL.1)))
        .and_then(|bytes| match atomic_write(&made_paths.thumbnail, &bytes) {
            Ok(()) => name(&made_paths.thumbnail),
            Err(error) => {
                tracing::warn!(%error, "export thumbnail not written");
                None
            }
        });
    let peaks = opened
        .peaks
        .as_ref()
        .map(|source| glint_editor::plan::peaks(source, plan))
        .and_then(
            |p| match atomic_write(&made_paths.peaks, &peaks::encode(&p)) {
                Ok(()) => name(&made_paths.peaks),
                Err(error) => {
                    tracing::warn!(%error, "export peaks not written");
                    None
                }
            },
        );
    let made = Made {
        source_id: order.id.clone(),
        file: name(target).unwrap_or_default(),
        thumbnail,
        peaks,
        written_by: format!("glint {}", env!("CARGO_PKG_VERSION")),
    };
    let side = sidecar(&opened.source, plan, edits, done, made);
    match to_text(&side) {
        Ok(text) => {
            if let Err(error) = atomic_write(&made_paths.sidecar, text.as_bytes()) {
                tracing::warn!(%error, "export sidecar not written");
            }
        }
        Err(error) => tracing::warn!(%error, "export sidecar not made"),
    }
    tracing::info!(
        clip = stem_of(&order.id),
        mode = ?plan.mode,
        frames = done.frames,
        encoded = done.encoded,
        bytes = done.bytes,
        "export written"
    );
}
