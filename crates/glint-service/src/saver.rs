//! Writes clips on its own thread, one at a time, so capture
//! never waits on the disk. Each clip, with its audio tracks, is muxed straight into
//! a temporary file beside its final name, flushed, then given the name only if every
//! name the clip uses is free. The camera file, peaks, thumbnail and sidecar follow,
//! each written atomically; any of them failing leaves the clip standing. Nothing
//! ever overwrites an existing file.

use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_audio::Played;
use glint_capture::THUMBNAIL;
use glint_core::audio::PEAK_FRAMES;
use glint_core::audio_ring::{AudioCut, AudioRing};
use glint_core::calendar::{CivilTime, WallTime};
use glint_core::clock::{Clock, Timestamp};
use glint_core::fsx::{NewFile, atomic_write};
use glint_core::ipc::{Failure, Saved};
use glint_core::layout::{ClipPaths, clip_paths, game_folder, screenshot_folder, screenshot_path};
use glint_core::media::{AudioInfo, Bgra, RateControl};
use glint_core::peaks::{self, Peaks};
use glint_core::ring::Snapshot;
use glint_core::schema::to_text;
use glint_core::sidecar::{AudioTrack, Game, Sidecar, Video, WebcamFile};
use glint_encode::Settings;
use glint_mux::{ClipAudio, MuxError, Summary, write_aligned, write_clip};

use crate::logic::machine::{RequestId, SaveTrack};
use crate::worker::caught;

/// Saves queued beyond this are refused as busy rather than piling up.
pub const MAX_QUEUED: usize = 4;
/// Longest wait for the pipeline's thumbnail; a clip never waits on a picture.
const THUMBNAIL_WAIT: Duration = Duration::from_millis(300);
/// Longest wait for every track's newest audio to reach the clip's end. Live, a
/// source's track trailed the newest video frame by about 50 ms; a mix
/// trails by its lag, 150 ms, plus its step and the encoder's look-ahead, about
/// 190 ms. A track that stopped or went quiet only costs this wait.
const AUDIO_WAIT: Duration = Duration::from_millis(350);
/// How often the wait looks.
const AUDIO_POLL: Duration = Duration::from_millis(5);

/// An audio track's part of a clip.
pub struct TrackCut {
    /// What it is.
    pub track: SaveTrack,
    /// Cut when the save was asked for.
    pub cut: AudioCut,
    /// Its buffer, to cut again once the newest audio has arrived.
    pub ring: Arc<Mutex<AudioRing>>,
}

/// The camera's part of a clip.
pub struct WebcamCut {
    /// Camera name.
    pub device: String,
    /// Its encoder, for the sidecar.
    pub encoder: String,
    /// Its packets covering the clip.
    pub snapshot: Snapshot,
    /// The clip's first frame, on the service clock: the camera file starts here.
    pub start: Timestamp,
}

/// One clip: what one game showed of a save.
pub struct Part {
    /// The game, for the folder and the sidecar.
    pub game: Game,
    /// The packets.
    pub snapshot: Snapshot,
    /// The clip's range on the service clock: its first frame to the end of its last.
    pub span: Range<Timestamp>,
    /// Audio tracks cut to the clip, in file order.
    pub audio: Vec<TrackCut>,
    /// The camera recording, if one covers the clip.
    pub webcam: Option<WebcamCut>,
    /// Markers, ms from the clip's start.
    pub markers: Vec<u64>,
    /// The game's newest frame, coming from the pipeline or kept when it ended.
    pub thumbnail: Option<Receiver<Bgra>>,
}

/// One save: a clip per game the saved span shows, newest first.
pub struct SaveJob {
    /// The clips, newest first: the first is the one the save answers with.
    pub parts: Vec<Part>,
    /// Clips root, like `Videos\Glint`.
    pub root: PathBuf,
    /// Where a clip goes that `root` does not take, in order.
    pub spares: [PathBuf; 2],
    /// Wall time when the save was asked for.
    pub wall: WallTime,
    /// Service-clock time when the save was asked for.
    pub pressed: Timestamp,
    /// The press cue, to measure the acknowledgement.
    pub press_cue: Played,
    /// Encoder backend, for the sidecar.
    pub encoder: String,
    /// Encoder settings, for the sidecar.
    pub settings: Settings,
    /// The CLI request that asked, if one did.
    pub request: Option<RequestId>,
}

/// A finished job.
#[derive(Debug)]
pub struct SaveDone {
    /// The newest clip, or why not.
    pub result: Result<Saved, Failure>,
    /// The game the newest clip is filed under.
    pub game: Game,
    /// The CLI request that asked, if one did.
    pub request: Option<RequestId>,
}

/// The saver thread.
pub struct Saver {
    tx: Mutex<Option<Sender<SaveJob>>>,
    queued: Arc<AtomicUsize>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Saver {
    /// Starts the thread; `done` hears about every job, in order.
    pub fn start(clock: Arc<dyn Clock>, done: impl Fn(SaveDone) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<SaveJob>();
        let queued = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&queued);
        let thread = std::thread::Builder::new()
            .name("glint-saver".into())
            .spawn(move || {
                for job in rx {
                    let (game, result) = write(&job, &*clock);
                    count.fetch_sub(1, Ordering::SeqCst);
                    done(SaveDone {
                        result,
                        game,
                        request: job.request,
                    });
                }
            })
            .ok();
        Self {
            tx: Mutex::new(Some(tx)),
            queued,
            thread: Mutex::new(thread),
        }
    }

    /// Queues a job. Gives it back when too many are waiting or the saver is closed.
    pub fn submit(&self, job: SaveJob) -> Result<(), Box<SaveJob>> {
        if self.queued.load(Ordering::SeqCst) >= MAX_QUEUED {
            return Err(Box::new(job));
        }
        let Ok(guard) = self.tx.lock() else {
            return Err(Box::new(job));
        };
        let Some(tx) = guard.as_ref() else {
            return Err(Box::new(job));
        };
        self.queued.fetch_add(1, Ordering::SeqCst);
        tx.send(job).map_err(|e| {
            self.queued.fetch_sub(1, Ordering::SeqCst);
            Box::new(e.0)
        })
    }

    /// Writes everything queued, then stops. A clip asked for is never dropped on quit.
    pub fn finish(&self) {
        if let Ok(mut tx) = self.tx.lock() {
            tx.take();
        }
        let thread = self.thread.lock().ok().and_then(|mut t| t.take());
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

/// However the service ends, the clips asked for are written first.
impl Drop for Saver {
    fn drop(&mut self) {
        self.finish();
    }
}

fn failure(error: &io::Error) -> Failure {
    // ERROR_HANDLE_DISK_FULL (39) and ERROR_DISK_FULL (112) on Windows.
    if error.kind() == io::ErrorKind::StorageFull || matches!(error.raw_os_error(), Some(39 | 112))
    {
        Failure::DiskFull
    } else {
        Failure::Io(error.to_string())
    }
}

fn mux_failure(error: MuxError) -> Failure {
    match error {
        MuxError::Io(kind, message) => failure(&io::Error::new(kind, message)),
        other @ (MuxError::Empty | MuxError::NotAKeyframe | MuxError::Codec(_)) => {
            Failure::Io(other.to_string())
        }
    }
}

/// Every track cut to `span`, once its newest audio has had a moment to arrive.
///
/// At the press, a track's newest packet trails the newest video frame by its capture
/// block, the packet it is filling and the encoder's look-ahead, so a cut taken then
/// ends in filled silence. This waits up to [`AUDIO_WAIT`] for every buffer to reach
/// the clip's end, cuts again, and keeps whichever cut is better, so the result is
/// never worse than the cut taken at the press.
fn settle(audio: &[TrackCut], span: &Range<Timestamp>) -> Vec<(SaveTrack, AudioCut)> {
    let reached = |t: &TrackCut| t.ring.lock().is_ok_and(|r| r.reaches(span.end));
    let polls = AUDIO_WAIT.as_millis() / AUDIO_POLL.as_millis();
    for _ in 0..polls {
        if audio.iter().all(reached) {
            break;
        }
        std::thread::sleep(AUDIO_POLL);
    }
    audio
        .iter()
        .map(|t| {
            let later = t.ring.lock().ok().and_then(|r| r.cut(span.start, span.end));
            (t.track.clone(), t.cut.clone().or_later(later))
        })
        .collect()
}

/// Writes the clip under the first free name of its moment in `folder`.
fn write_free(
    folder: &Path,
    civil: &CivilTime,
    snapshot: &Snapshot,
    audio: &[ClipAudio<'_>],
) -> Result<(ClipPaths, Summary), Failure> {
    for attempt in 0..100 {
        let paths = clip_paths(folder, civil, attempt);
        if paths.all().iter().any(|p| p.exists()) {
            continue;
        }
        let file = NewFile::create(&paths.video).map_err(|e| failure(&e))?;
        let (summary, file) = write_clip(snapshot, audio, file).map_err(mux_failure)?;
        match file.commit() {
            Ok(()) => return Ok((paths, summary)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failure(&e)),
        }
    }
    Err(Failure::Io("no free file name".into()))
}

/// The sidecar beside the clip; a failure is logged, and the clip still stands.
fn write_sidecar(sidecar: &Sidecar, path: &Path) {
    match to_text(sidecar) {
        Ok(text) => {
            if let Err(error) = atomic_write(path, text.as_bytes()) {
                tracing::warn!(%error, path = %path.display(), "sidecar not written");
            }
        }
        Err(error) => tracing::warn!(%error, "sidecar not serialized"),
    }
}

/// Writes every clip of a save, the newest first, and answers with the newest and
/// its game. An older clip that fails is logged; the save answers for the newest,
/// the one the press was for.
pub fn write(job: &SaveJob, clock: &dyn Clock) -> (Game, Result<Saved, Failure>) {
    let mut parts = job.parts.iter();
    let Some(newest) = parts.next() else {
        return (Game::default(), Err(Failure::BufferEmpty));
    };
    let write = |part| {
        caught(|| write_part(job, part, clock)).unwrap_or_else(|said| Err(Failure::Io(said)))
    };
    let result = write(newest);
    for part in parts {
        if let Err(error) = write(part) {
            tracing::warn!(game = %part.game.name, ?error, "an older game's clip not written");
        }
    }
    (newest.game.clone(), result)
}

/// Writes `part`'s video in its game's folder under the job's root. A drive that is
/// away, full or not to be written on does not cost the clip: it goes under a spare.
fn write_video(
    job: &SaveJob,
    part: &Part,
    audio: &[ClipAudio<'_>],
) -> Result<(ClipPaths, Summary), Failure> {
    let under = |root: &Path| {
        let folder = game_folder(root, &part.game.name);
        std::fs::create_dir_all(&folder).map_err(|e| failure(&e))?;
        write_free(&folder, &job.wall.local, &part.snapshot, audio)
    };
    under(&job.root).or_else(|why| {
        tracing::warn!(root = %job.root.display(), ?why, "the clips folder did not take the clip");
        let mut spares = job.spares.iter().filter(|spare| **spare != job.root);
        spares.find_map(|spare| under(spare).ok()).ok_or(why)
    })
}

/// Writes one clip and everything beside it.
fn write_part(job: &SaveJob, part: &Part, clock: &dyn Clock) -> Result<Saved, Failure> {
    let snapshot = &part.snapshot;
    let civil = job.wall.local;
    let settling = clock.now();
    let tracks = settle(&part.audio, &part.span);
    let audio_wait = clock.now().saturating_since(settling);
    let audio: Vec<ClipAudio<'_>> = tracks
        .iter()
        .map(|(track, cut)| ClipAudio {
            cut,
            name: &track.name,
            enabled: track.default,
        })
        .collect();
    let (paths, summary) = write_video(job, part, &audio)?;
    let write_done = clock.now();

    // Everything below describes or accompanies the clip. If any of it fails, the
    // clip still stands (the library rebuilds what it can from the file).
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let webcam = part
        .webcam
        .as_ref()
        .and_then(|cut| write_webcam(cut, &paths, summary.duration_ms()));
    let peaks = write_peaks(&tracks, &paths).then(|| name(&paths.peaks));
    let thumbnail =
        write_thumbnail(part.thumbnail.as_ref(), &paths).then(|| name(&paths.thumbnail));

    let first = snapshot.packets.first().map_or(job.pressed, |p| p.time);
    let lead = job.pressed.saturating_since(first);
    let lead_ms = i64::try_from(lead.as_millis()).unwrap_or(0);
    let settings = &job.settings;
    let sidecar = Sidecar {
        file: name(&paths.video),
        game: part.game.clone(),
        started_unix_ms: job.wall.unix_ms - lead_ms,
        started_local: civil.minus_seconds(lead_ms.div_euclid(1000)).to_string(),
        duration_ms: summary.duration_ms(),
        requested_ms: u64::try_from(snapshot.requested.as_millis()).unwrap_or(u64::MAX),
        video: Video {
            codec: snapshot.info.codec,
            width: snapshot.info.width,
            height: snapshot.info.height,
            fps: snapshot.info.fps,
            rate_control: settings.rate_control,
            bitrate_kbps: if settings.rate_control == RateControl::Cqp {
                0
            } else {
                u32::try_from(settings.bitrate / 1000).unwrap_or(u32::MAX)
            },
            frames: summary.frames,
            keyframes: summary.keyframes,
            encoder: job.encoder.clone(),
        },
        audio: tracks
            .iter()
            .map(|(track, cut)| audio_entry(track, cut))
            .collect(),
        webcam,
        thumbnail,
        peaks,
        markers: part.markers.clone(),
        written_by: format!("glint {}", env!("CARGO_PKG_VERSION")),
        title: String::new(),
        favorite: false,
        tags: Vec::new(),
        viewed_unix_ms: None,
        source: None,
    };
    write_sidecar(&sidecar, &paths.sidecar);

    let ms = |d: Duration| d.as_secs_f32() * 1000.0;
    let ack_ms = job
        .press_cue
        .wait(Duration::from_millis(500))
        .map_or(-1.0, |at| ms(at.saturating_since(job.pressed)));
    let saved = Saved {
        path: paths.video.display().to_string(),
        duration_ms: summary.duration_ms(),
        requested_ms: sidecar.requested_ms,
        bytes: summary.bytes,
        frames: summary.frames,
        ack_ms,
        write_ms: ms(write_done.saturating_since(job.pressed)),
    };
    tracing::info!(
        path = %saved.path,
        game = %part.game.name,
        duration_ms = saved.duration_ms,
        bytes = saved.bytes,
        audio_tracks = sidecar.audio.len(),
        webcam = sidecar.webcam.is_some(),
        markers = sidecar.markers.len(),
        audio_wait_ms = ms(audio_wait),
        write_ms = saved.write_ms,
        ack_ms = saved.ack_ms,
        "clip saved"
    );
    Ok(saved)
}

fn audio_entry(track: &SaveTrack, cut: &AudioCut) -> AudioTrack {
    let filled = cut
        .info
        .frames(cut.fillers() as u64 * u64::from(AudioInfo::PACKET_FRAMES));
    AudioTrack {
        role: track.role,
        name: track.name.clone(),
        codec: cut.info.codec,
        rate: cut.info.rate,
        channels: cut.info.channels,
        bitrate_kbps: cut.info.bitrate / 1000,
        gain: track.gain,
        default: track.default,
        filled_ms: u64::try_from(filled.as_millis()).unwrap_or(u64::MAX),
        encoder: track.encoder.clone(),
        sources: track.sources.clone(),
    }
}

/// The camera file, lined up with the clip by its edit list.
fn write_webcam(cut: &WebcamCut, paths: &ClipPaths, duration_ms: u64) -> Option<WebcamFile> {
    let first = cut.snapshot.packets.first()?.time;
    let result = NewFile::create(&paths.webcam)
        .map_err(|e| e.to_string())
        .and_then(|file| {
            write_aligned(&cut.snapshot, cut.start, duration_ms, file).map_err(|e| e.to_string())
        })
        .and_then(|(summary, file)| file.commit().map(|()| summary).map_err(|e| e.to_string()));
    match result {
        Ok(summary) => Some(WebcamFile {
            file: paths
                .webcam
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            device: cut.device.clone(),
            codec: cut.snapshot.info.codec,
            width: cut.snapshot.info.width,
            height: cut.snapshot.info.height,
            fps: cut.snapshot.info.fps,
            frames: summary.frames,
            skip_ms: u64::try_from(cut.start.saturating_since(first).as_millis()).unwrap_or(0),
            encoder: cut.encoder.clone(),
        }),
        Err(error) => {
            tracing::warn!(%error, "camera file not written");
            None
        }
    }
}

/// Every track's peaks in one file. `false` when there is no audio or it failed.
fn write_peaks(audio: &[(SaveTrack, AudioCut)], paths: &ClipPaths) -> bool {
    let Some((_, first)) = audio.first() else {
        return false;
    };
    let file = Peaks {
        bucket_frames: PEAK_FRAMES as u16,
        rate: first.info.rate,
        tracks: audio
            .iter()
            .map(|(track, cut)| (track.role, cut.peaks.clone()))
            .collect(),
    };
    match atomic_write(&paths.peaks, &peaks::encode(&file)) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "peaks not written");
            false
        }
    }
}

/// An opaque frame as PNG bytes.
pub fn png(image: &Bgra) -> Option<Vec<u8>> {
    // Opaque pixels, so premultiplied RGBA is just reordered BGRA.
    let rgba: Vec<u8> = image
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    tiny_skia::IntSize::from_wh(image.width, image.height)
        .and_then(|size| tiny_skia::Pixmap::from_vec(rgba, size))
        .and_then(|pixmap| pixmap.encode_png().ok())
}

/// Writes `frame` as a picture of `game`, under the first of `roots` that takes it and
/// the first free name of its moment there. Where it went.
pub fn write_screenshot(
    frame: &Bgra,
    game: &str,
    roots: &[PathBuf],
    time: &CivilTime,
) -> Result<PathBuf, String> {
    let png = png(frame).ok_or("not encoded")?;
    let under = |root: &PathBuf| -> io::Result<PathBuf> {
        let folder = screenshot_folder(root, game);
        std::fs::create_dir_all(&folder)?;
        for attempt in 0..100 {
            let path = screenshot_path(&folder, time, attempt);
            if path.exists() {
                continue;
            }
            let mut file = NewFile::create(&path)?;
            file.write_all(&png)?;
            match file.commit() {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    };
    let mut why = String::from("no folder");
    for root in roots {
        match under(root) {
            Ok(path) => return Ok(path),
            Err(error) => {
                tracing::warn!(root = %root.display(), %error, "the folder did not take the picture");
                why = error.to_string();
            }
        }
    }
    Err(why)
}

/// The pipeline's newest frame, fitted to [`THUMBNAIL`], as PNG.
fn write_thumbnail(frame: Option<&Receiver<Bgra>>, paths: &ClipPaths) -> bool {
    let Some(frame) = frame.and_then(|rx| rx.recv_timeout(THUMBNAIL_WAIT).ok()) else {
        return false;
    };
    let Some(png) = png(&frame.fit(THUMBNAIL.0, THUMBNAIL.1)) else {
        tracing::warn!("thumbnail not encoded");
        return false;
    };
    match atomic_write(&paths.thumbnail, &png) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, "thumbnail not written");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AUDIO_WAIT, TrackCut, settle};
    use crate::logic::machine::{SaveTrack, TrackKey};
    use glint_core::audio_ring::AudioRing;
    use glint_core::clock::Timestamp;
    use glint_core::config::TrackRole;
    use glint_core::media::{AudioCodec, AudioInfo, Packet};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const INFO: AudioInfo = AudioInfo {
        codec: AudioCodec::Pcm,
        rate: 48_000,
        channels: 2,
        bitrate: 0,
    };

    /// Packet `k` from 100 s.
    fn push(ring: &Mutex<AudioRing>, k: u64) {
        let time = Timestamp::from_nanos(100_000_000_000 + k * 1024 * 1_000_000_000 / 48_000);
        let packet = Packet {
            time,
            keyframe: true,
            data: Arc::from(vec![1u8; 8]),
        };
        ring.lock()
            .expect("lock")
            .push(packet, Arc::from(vec![1000u16; 4]));
    }

    fn track(ring: &Arc<Mutex<AudioRing>>, span: &std::ops::Range<Timestamp>) -> TrackCut {
        TrackCut {
            track: SaveTrack {
                key: TrackKey::Game,
                role: TrackRole::Game,
                name: "Game".into(),
                gain: 1.0,
                default: true,
                encoder: "PCM".into(),
                sources: vec!["game".into()],
            },
            cut: ring
                .lock()
                .expect("lock")
                .cut(span.start, span.end)
                .expect("cut"),
            ring: Arc::clone(ring),
        }
    }

    fn ring_until(packets: u64) -> Arc<Mutex<AudioRing>> {
        let ring = Arc::new(Mutex::new(AudioRing::new(Duration::from_secs(60))));
        ring.lock()
            .expect("lock")
            .begin(INFO, Arc::from(vec![0u8; 8]));
        for k in 0..packets {
            push(&ring, k);
        }
        ring
    }

    /// A case seen live: at the press the newest audio trails the
    /// clip's end by about 60 ms, and arrives a moment later.
    #[test]
    fn a_save_waits_for_audio_still_arriving() {
        let span = Timestamp::from_nanos(101_000_000_000)..Timestamp::from_nanos(103_000_000_000);
        let ring = ring_until(138);
        let pending = track(&ring, &span);
        assert_eq!(pending.cut.fillers(), 3);
        let late = Arc::clone(&ring);
        let arriving = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            for k in 138..141 {
                push(&late, k);
            }
        });
        let started = Instant::now();
        let tracks = settle(&[pending], &span);
        arriving.join().expect("joined");
        assert_eq!(tracks[0].1.fillers(), 0);
        assert!(started.elapsed() < AUDIO_WAIT, "{:?}", started.elapsed());
    }

    /// A track that stopped never arrives: the wait ends, and the cut from the press
    /// stands.
    #[test]
    fn a_stopped_track_costs_only_the_wait() {
        let span = Timestamp::from_nanos(101_000_000_000)..Timestamp::from_nanos(103_000_000_000);
        let ring = ring_until(138);
        let pending = track(&ring, &span);
        let at_press = pending.cut.clone();
        let started = Instant::now();
        let tracks = settle(&[pending], &span);
        assert_eq!(tracks[0].1, at_press);
        assert!(started.elapsed() >= AUDIO_WAIT.mul_f32(0.9));
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
