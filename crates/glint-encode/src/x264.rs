//! x264 as the user installed it, run: `x264.exe`, or
//! `ffmpeg.exe` with its libx264, found on the PATH. Glint ships none and links
//! none; x264 runs as its own program.
//!
//! - It is fed NV12 pictures on its standard input by one thread and read for H.264
//!   on its standard output by another, split into pictures at each access unit
//!   delimiter. Pictures come out in the order they went in (no B-frames), so each
//!   takes the next time waiting.
//! - Its errors, on its standard error, are logged; the last few explain a stop.
//! - It places its own keyframes, every `gop_frames` pictures: the count Glint
//!   asks for them at.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use glint_core::clock::Timestamp;
use glint_core::config::Encode;
use glint_core::media::{Codec, Packet, StreamInfo};

use crate::mf_plan::ParamSets;
use crate::x264_plan::{self, Tool, Units};
use crate::{Depth, EncodeError, Encoder, Settings};

/// Pictures waiting for x264 at once.
const QUEUE: usize = 3;
/// How long a picture waits for room before it is dropped.
const ROOM_WAIT: Duration = Duration::from_millis(100);
/// How long a start waits to see x264 refuse its arguments.
const START_WAIT: Duration = Duration::from_millis(100);
/// How long a flush waits for x264 to finish.
const DRAIN_WAIT: Duration = Duration::from_secs(2);
/// Between looks at a busy x264.
const POLL: Duration = Duration::from_millis(1);
/// Lines of x264's errors kept to explain a stop.
const ERROR_LINES: usize = 8;
/// Bytes read from x264 at once.
const CHUNK: usize = 1 << 16;
/// The test picture's size: small, and a size every x264 takes.
const TEST_SIZE: (u32, u32) = (128, 72);
/// `CREATE_NO_WINDOW`: a console program started without a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// An x264 on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The program it comes in.
    pub tool: Tool,
    /// Where.
    pub path: PathBuf,
}

static FOUND: OnceLock<Option<Found>> = OnceLock::new();

/// The x264 this machine has: the first on the PATH (x264's own program, then
/// ffmpeg's) that encodes a test picture. Looks the first time only, running each
/// program it finds (a few tenths of a second each): call it where a wait is fine.
/// One installed later is found when Glint next starts.
pub fn found() -> Option<&'static Found> {
    FOUND.get_or_init(find).as_ref()
}

fn find() -> Option<Found> {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    x264_plan::candidates(&dirs, std::env::consts::EXE_SUFFIX, Path::is_file)
        .into_iter()
        .map(|(tool, path)| Found { tool, path })
        .find(|found| match test(found) {
            Ok(()) => {
                tracing::info!(tool = ?found.tool, path = %found.path.display(), "x264 found");
                true
            }
            Err(e) => {
                tracing::info!(path = %found.path.display(), %e, "no x264 here");
                false
            }
        })
}

/// Encodes two test pictures: the program runs, takes Glint's arguments and gives
/// back a keyframe then a picture.
pub fn test(found: &Found) -> Result<(), EncodeError> {
    let encode = Encode {
        codec: Codec::H264,
        ..Encode::default()
    };
    let (w, h) = TEST_SIZE;
    let settings = Settings::from_config(&encode, w, h, 30);
    let mut encoder = X264Encoder::new(found, settings)?;
    let picture = vec![128u8; (w * h * 3 / 2) as usize];
    for i in 0..2u64 {
        encoder.encode(&picture, Timestamp::from_nanos(i * 33_333_333), i == 0)?;
    }
    let packets = encoder.flush()?;
    match packets.as_slice() {
        [first, _] if first.keyframe => Ok(()),
        other => Err(EncodeError::Backend(format!(
            "{} pictures back from 2, the first a keyframe: {}",
            other.len(),
            other.first().is_some_and(|p| p.keyframe)
        ))),
    }
}

/// x264 running, fed NV12 pictures in system memory: `height` rows of luma then
/// `height / 2` of interleaved chroma, each `width` bytes.
pub struct X264Encoder {
    settings: Settings,
    tool: Tool,
    child: Child,
    /// To the feeding thread; `None` once flushed.
    pictures: Option<SyncSender<Vec<u8>>>,
    feeder: Option<JoinHandle<()>>,
    /// From the reading thread: each picture, Annex B.
    units: Receiver<Vec<u8>>,
    reader: Option<JoinHandle<()>>,
    /// The last lines x264 wrote on its standard error.
    errors: Arc<Mutex<VecDeque<String>>>,
    /// Each picture's time in, in order.
    times: VecDeque<Timestamp>,
    sets: ParamSets,
    pending: VecDeque<Packet>,
}

impl X264Encoder {
    /// Starts `found` for `settings`. H.264 only. It cannot read ahead at zero
    /// latency, so the settings report look-ahead off.
    pub fn new(found: &Found, settings: Settings) -> Result<Self, EncodeError> {
        if settings.codec != Codec::H264 {
            return Err(EncodeError::Unsupported("x264 makes H.264 only".into()));
        }
        let mut command = Command::new(&found.path);
        command
            .args(x264_plan::args(found.tool, &settings))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|e| EncodeError::Backend(format!("{}: {e}", found.path.display())))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(EncodeError::Backend("x264's pipes".into()));
        };
        let errors = Arc::new(Mutex::new(VecDeque::new()));
        let kept = Arc::clone(&errors);
        let named = |name: &str| std::thread::Builder::new().name(name.into());
        let spawned = |e: std::io::Error| EncodeError::Backend(format!("x264's thread: {e}"));
        // Ends when x264 closes its standard error.
        named("glint-x264-errors")
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    tracing::warn!(%line, "x264");
                    if let Ok(mut kept) = kept.lock() {
                        if kept.len() == ERROR_LINES {
                            kept.pop_front();
                        }
                        kept.push_back(line);
                    }
                }
            })
            .map_err(spawned)?;
        let (pictures, waiting) = mpsc::sync_channel::<Vec<u8>>(QUEUE);
        let feeder = named("glint-x264-in")
            .spawn(move || {
                let mut stdin = stdin;
                for picture in waiting {
                    if stdin.write_all(&picture).is_err() {
                        break;
                    }
                }
                // Dropping the pipe tells x264 the pictures have ended.
            })
            .map_err(spawned)?;
        let (sender, units) = mpsc::channel();
        let reader = named("glint-x264-out")
            .spawn(move || {
                let mut stdout = stdout;
                let mut split = Units::default();
                let mut buf = vec![0u8; CHUNK];
                while let Ok(n @ 1..) = stdout.read(&mut buf) {
                    for unit in split.push(&buf[..n]) {
                        if sender.send(unit).is_err() {
                            return;
                        }
                    }
                }
                if let Some(last) = split.finish() {
                    let _ = sender.send(last);
                }
            })
            .map_err(spawned)?;
        let settings = Settings {
            depth: settings.depth.map(|d| Depth {
                lookahead: false,
                ..d
            }),
            ..settings
        };
        let mut encoder = Self {
            settings,
            tool: found.tool,
            child,
            pictures: Some(pictures),
            feeder: Some(feeder),
            units,
            reader: Some(reader),
            errors,
            times: VecDeque::new(),
            sets: ParamSets::default(),
            pending: VecDeque::new(),
        };
        // A refused argument stops x264 at once.
        let until = Instant::now() + START_WAIT;
        while Instant::now() < until {
            encoder.running()?;
            std::thread::sleep(POLL);
        }
        Ok(encoder)
    }

    /// An error if x264 has stopped, with what it said last.
    fn running(&mut self) -> Result<(), EncodeError> {
        match self.child.try_wait() {
            Ok(None) => Ok(()),
            Ok(Some(status)) => Err(self.stopped(status)),
            Err(e) => Err(EncodeError::Backend(format!("x264: {e}"))),
        }
    }

    fn stopped(&self, status: ExitStatus) -> EncodeError {
        // Its last words may still be on their way.
        std::thread::sleep(POLL * 20);
        let said = self
            .errors
            .lock()
            .map(|e| e.iter().cloned().collect::<Vec<_>>().join(" / "))
            .unwrap_or_default();
        EncodeError::Backend(format!("x264 stopped ({status}): {said}"))
    }

    /// Takes every picture x264 has finished.
    fn collect(&mut self) {
        while let Ok(unit) = self.units.try_recv() {
            let Some(time) = self.times.pop_front() else {
                tracing::warn!("x264 gave back a picture it was not given");
                continue;
            };
            let (data, keyframe) = self.sets.mend(Codec::H264, &unit, false);
            self.pending.push_back(Packet {
                time,
                keyframe,
                data: data.into(),
            });
        }
    }

    /// Stops x264 and its threads; what it finished stays in `pending`.
    fn end(&mut self, until: Instant) {
        self.pictures = None;
        let done = |h: &Option<JoinHandle<()>>| h.as_ref().is_none_or(JoinHandle::is_finished);
        while !(done(&self.feeder) && done(&self.reader)) {
            if Instant::now() >= until {
                tracing::warn!("x264 did not finish in time: stopped");
                let _ = self.child.kill();
                break;
            }
            self.collect();
            std::thread::sleep(POLL);
        }
        // Once its output has ended x264 is ending; a kill ends the threads too.
        for handle in [self.feeder.take(), self.reader.take()]
            .into_iter()
            .flatten()
        {
            let _ = handle.join();
        }
        self.collect();
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() >= until {
                let _ = self.child.kill();
                break;
            }
            std::thread::sleep(POLL);
        }
        let _ = self.child.wait();
    }
}

impl Encoder for X264Encoder {
    type Image = Vec<u8>;

    fn stream(&self) -> StreamInfo {
        self.settings.stream()
    }

    fn backend(&self) -> String {
        match self.tool {
            Tool::X264 => "x264".into(),
            Tool::Ffmpeg => "x264 (ffmpeg)".into(),
        }
    }

    fn settings(&self) -> Settings {
        self.settings
    }

    fn encode(
        &mut self,
        image: &Vec<u8>,
        time: Timestamp,
        _keyframe: bool,
    ) -> Result<(), EncodeError> {
        let (w, h) = (self.settings.width, self.settings.height);
        let size = (w as usize) * (h as usize) * 3 / 2;
        if image.len() != size {
            return Err(EncodeError::Backend(format!(
                "an NV12 picture {w}x{h} is {size} bytes, not {}",
                image.len()
            )));
        }
        self.running()?;
        let Some(pictures) = self.pictures.clone() else {
            return Err(EncodeError::Backend("x264 has finished".into()));
        };
        let until = Instant::now() + ROOM_WAIT;
        let mut picture = image.clone();
        loop {
            match pictures.try_send(picture) {
                Ok(()) => {
                    self.times.push_back(time);
                    break;
                }
                Err(TrySendError::Full(back)) if Instant::now() < until => {
                    picture = back;
                    std::thread::sleep(POLL);
                }
                Err(TrySendError::Full(_)) => {
                    tracing::warn!("x264 is behind: a frame is dropped");
                    break;
                }
                Err(TrySendError::Disconnected(_)) => {
                    let status = self.child.wait();
                    return Err(match status {
                        Ok(status) => self.stopped(status),
                        Err(e) => EncodeError::Backend(format!("x264: {e}")),
                    });
                }
            }
        }
        self.collect();
        Ok(())
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        self.collect();
        if self.pending.is_empty() && self.pictures.is_some() {
            self.running()?;
        }
        Ok(self.pending.pop_front())
    }

    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        self.end(Instant::now() + DRAIN_WAIT);
        if !self.times.is_empty() {
            tracing::warn!(
                lost = self.times.len(),
                "x264 ended before its last pictures"
            );
            self.times.clear();
        }
        Ok(self.pending.drain(..).collect())
    }
}

impl Drop for X264Encoder {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
        }
        self.end(Instant::now());
    }
}
