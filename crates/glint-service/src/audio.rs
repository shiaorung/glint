//! Audio tracks' loops: thin shells around the pure parts.
//!
//! - A **source** track: blocks from the device go through the [`Aligner`] onto the
//!   service clock (held back by the strip's sync offset), get the strip (mono,
//!   balance, gain), are metered, kept in the source's [`Tap`] for the mixes, encoded,
//!   and land in the track's [`AudioRing`] with their waveform peaks. A source that
//!   delivers nothing (a silent process) is filled with silence half a second behind
//!   real time, so the ring stays current.
//! - A **mix** track: a clip track holding several sources. It reads its
//!   sources' taps [`MIX_LAG`] behind real time, sums them, and encodes into its own
//!   ring like any other track.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_audio::{AudioError, AudioSource, Block};
use glint_core::audio::{Aligner, CHANNELS, PEAK_FRAMES, RATE};
use glint_core::audio_ring::AudioRing;
use glint_core::clock::{Clock, Timestamp};
use glint_core::ipc::SourceLevel;
use glint_core::media::{AudioInfo, Packet};
use glint_core::mixer::{Meter, Strip, Tap, frames_in};
use glint_core::signals::Silence;
use glint_encode::audio::AudioEncoder;

use crate::logic::machine::TrackKey;
pub use crate::logic::news::AudioNews;

/// How far behind real time silence is filled for a quiet source; real devices
/// deliver well within this.
pub const IDLE_LAG: Duration = Duration::from_millis(500);
/// How far behind real time a mix is made: devices deliver within about 50 ms;
/// a source with nothing by then (a quiet app) is silence in the mix.
pub const MIX_LAG: Duration = Duration::from_millis(150);
/// How much sound a source's tap keeps for the mixes: a mix pass that runs this
/// much late (less [`MIX_LAG`]) still finds every frame it needs.
pub const TAP_KEEP: Duration = Duration::from_secs(10);
/// How far behind real time a mix waits for a source that is late but alive: its
/// sound then reaches the mix instead of silence. A quiet source is filled with
/// silence [`IDLE_LAG`] behind, so it holds a mix this far behind at most; a save
/// waits 350 ms for every ring.
pub const MIX_WAIT: Duration = Duration::from_millis(200);
/// A hole in a track longer than this is no quiet moment: the PC slept. The track ends
/// there and starts anew, and the ring's cut fills the hole. Filling it here instead
/// made hours of silence in memory at once, more than a PC has.
const HOLE: Duration = TAP_KEEP;
/// How long one read waits for the device.
const READ_WAIT: Duration = Duration::from_millis(20);
/// How often a mix looks for sound to mix.
const MIX_STEP: Duration = Duration::from_millis(10);
/// Frames a mix makes at a time (10 ms).
const MIX_BLOCK: usize = 480;

/// How much sound a cost report covers.
const COST_EVERY: Duration = Duration::from_secs(2);

/// Every source track's outlet, kept across its restarts like its ring: the mixes
/// read the taps, Studio's meters the meters.
pub type Outlets = Arc<Mutex<BTreeMap<TrackKey, Outlet>>>;

/// The outlet of `key`'s track, made the first time it is asked for.
pub fn outlet(outlets: &Outlets, key: &TrackKey) -> Outlet {
    match outlets.lock() {
        Ok(mut map) => map.entry(key.clone()).or_default().clone(),
        Err(_) => Outlet::new(),
    }
}

/// Each named source track's levels since the last ask.
pub fn levels(outlets: &Outlets, sources: &[(TrackKey, String)]) -> Vec<SourceLevel> {
    let Ok(map) = outlets.lock() else {
        return Vec::new();
    };
    sources
        .iter()
        .map(|(key, source)| SourceLevel {
            source: source.clone(),
            level: map
                .get(key)
                .and_then(|o| o.meter.lock().ok().map(|mut m| m.take()))
                .unwrap_or_default(),
        })
        .collect()
}

/// Where a source's processed sound goes besides its own ring.
#[derive(Clone)]
pub struct Outlet {
    /// Kept a moment for the mixes.
    pub tap: Arc<Mutex<Tap>>,
    /// Its levels, for Studio's meters.
    pub meter: Arc<Mutex<Meter>>,
}

impl Outlet {
    /// A fresh tap and meter.
    pub fn new() -> Self {
        Self {
            tap: Arc::new(Mutex::new(Tap::new(TAP_KEEP))),
            meter: Arc::new(Mutex::new(Meter::default())),
        }
    }
}

impl Default for Outlet {
    fn default() -> Self {
        Self::new()
    }
}

/// A running track.
pub struct AudioHandle {
    id: u64,
    stop: Arc<AtomicBool>,
    strip: Arc<Mutex<Strip>>,
    /// A mix's sources; empty for a source track.
    sources: Arc<Mutex<Vec<TrackKey>>>,
    thread: Option<JoinHandle<()>>,
}

/// What a track's thread shares with its handle.
struct Shared {
    stop: Arc<AtomicBool>,
    strip: Arc<Mutex<Strip>>,
    sources: Arc<Mutex<Vec<TrackKey>>>,
}

impl AudioHandle {
    /// Which track this is; its events carry the same id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Changes the strip from the next block on (a hot change). A new sync offset
    /// jumps: the stream is filled or trimmed to the new time.
    pub fn set_strip(&self, strip: &Strip) {
        if let Ok(mut s) = self.strip.lock() {
            *s = strip.sanitized();
        }
    }

    /// Changes the sources a mix reads, from its next block on (a hot change).
    pub fn set_sources(&self, sources: &[TrackKey]) {
        if let Ok(mut s) = self.sources.lock() {
            sources.clone_into(&mut s);
        }
    }

    /// Stops the track and waits for it.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    fn start(
        id: u64,
        strip: &Strip,
        sources: Vec<TrackKey>,
        name: String,
        body: impl FnOnce(Shared) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let strip = Arc::new(Mutex::new(strip.sanitized()));
        let sources = Arc::new(Mutex::new(sources));
        let shared = Shared {
            stop: Arc::clone(&stop),
            strip: Arc::clone(&strip),
            sources: Arc::clone(&sources),
        };
        let thread = std::thread::Builder::new()
            .name(name)
            .spawn(move || body(shared));
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                tracing::error!(%error, "audio thread did not start");
                None
            }
        };
        AudioHandle {
            id,
            stop,
            strip,
            sources,
            thread,
        }
    }
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The parts one track runs on.
pub struct Track<S: AudioSource, E: AudioEncoder> {
    /// Where the sound comes from.
    pub source: S,
    /// How it is encoded.
    pub encoder: E,
}

/// Starts a source track's thread. `build` runs on the new thread; the stream starts
/// at `start` on `clock`. Events go to `events` as `(id, event)`.
#[expect(
    clippy::too_many_arguments,
    reason = "one call per platform, each argument distinct"
)] // edge: one call per platform, each argument distinct
pub fn spawn<S, E, F>(
    id: u64,
    start: Timestamp,
    clock: Arc<dyn Clock>,
    strip: &Strip,
    ring: Arc<Mutex<AudioRing>>,
    outlet: Outlet,
    build: F,
    events: impl Fn(u64, AudioNews) + Send + 'static,
) -> AudioHandle
where
    S: AudioSource + 'static,
    E: AudioEncoder + 'static,
    F: FnOnce() -> Result<Track<S, E>, String> + Send + 'static,
{
    AudioHandle::start(
        id,
        strip,
        Vec::new(),
        format!("glint-audio-{id}"),
        move |shared| {
            let result = build().and_then(|track| {
                let mut run = Run::new(track, start, &*clock, &ring, &shared.strip, outlet);
                if let Ok(mut ring) = ring.lock() {
                    ring.begin(run.track.encoder.info(), run.track.encoder.silence());
                }
                events(
                    id,
                    AudioNews::Started {
                        backend: run.track.encoder.backend(),
                        info: run.track.encoder.info(),
                        source: run.track.source.describe(),
                    },
                );
                run.until(&shared.stop, &|e| events(id, e))
            });
            events(id, AudioNews::Stopped(result));
        },
    )
}

/// Starts a mix track's thread: the taps of the sources `keys` in `outlets`, summed,
/// from now less [`MIX_LAG`] on `clock`, encoded by what `build` makes (on the new
/// thread).
pub fn spawn_mix<E, F>(
    id: u64,
    clock: Arc<dyn Clock>,
    keys: Vec<TrackKey>,
    outlets: Outlets,
    ring: Arc<Mutex<AudioRing>>,
    build: F,
    events: impl Fn(u64, AudioNews) + Send + 'static,
) -> AudioHandle
where
    E: AudioEncoder + 'static,
    F: FnOnce() -> Result<E, String> + Send + 'static,
{
    AudioHandle::start(
        id,
        &Strip::default(),
        keys,
        format!("glint-mix-{id}"),
        move |shared| {
            let result = build().and_then(|encoder| {
                if let Ok(mut ring) = ring.lock() {
                    ring.begin(encoder.info(), encoder.silence());
                }
                // Fixed before it is told: once started, the mix covers from here.
                let origin = behind(clock.now(), MIX_LAG);
                events(
                    id,
                    AudioNews::Started {
                        backend: encoder.backend(),
                        info: encoder.info(),
                        source: String::new(),
                    },
                );
                let mut mix = Mix {
                    encoder,
                    packer: Packer::default(),
                    origin,
                    frames: 0,
                    busy: (Duration::ZERO, 0),
                };
                while !shared.stop.load(Ordering::SeqCst) {
                    std::thread::sleep(MIX_STEP); // edge: the mix's pace
                    let until = behind(clock.now(), MIX_LAG);
                    let keys = shared.sources.lock().map(|k| k.clone()).unwrap_or_default();
                    if !mix.until(until, &keys, &outlets, &ring, &*clock, &|e| events(id, e))? {
                        break;
                    }
                }
                Ok(())
            });
            events(id, AudioNews::Stopped(result));
        },
    )
}

/// `t` less `d`, held at zero.
fn behind(t: Timestamp, d: Duration) -> Timestamp {
    Timestamp::from_nanos(
        t.as_nanos()
            .saturating_sub(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)),
    )
}

/// `origin` moved by `frames` at the master rate, either way.
fn frames_from(origin: Timestamp, frames: i64) -> Timestamp {
    let ns = i128::from(frames) * 1_000_000_000 / i128::from(RATE);
    let at = i128::from(origin.as_nanos()) + ns;
    Timestamp::from_nanos(u64::try_from(at.max(0)).unwrap_or(u64::MAX))
}

/// Encodes a track's samples into its ring with their waveform peaks.
#[derive(Default)]
struct Packer {
    /// Completed peak buckets from stream bucket `first_bucket` on.
    buckets: VecDeque<u16>,
    first_bucket: i64,
    /// The bucket being filled: frames so far and its loudest sample.
    partial: (usize, f32),
}

impl Packer {
    /// Encodes `samples` (continuing the stream) into `ring`. `time_of` says when a
    /// stream frame belongs.
    fn pack<E: AudioEncoder>(
        &mut self,
        encoder: &mut E,
        samples: &[f32],
        ring: &Mutex<AudioRing>,
        time_of: impl Fn(i64) -> Timestamp,
    ) -> Result<(), String> {
        for frame in samples.chunks(CHANNELS) {
            let loudest = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            self.partial = (self.partial.0 + 1, self.partial.1.max(loudest));
            if self.partial.0 == PEAK_FRAMES {
                self.buckets
                    .push_back((self.partial.1.min(1.0) * 32767.0).round() as u16);
                self.partial = (0, 0.0);
            }
        }
        let packets = encoder.encode(samples).map_err(|e| e.to_string())?;
        let per = AudioInfo::PACKET_FRAMES as usize / PEAK_FRAMES;
        for packet in packets {
            let time = time_of(packet.frame);
            let first = packet.frame.div_euclid(PEAK_FRAMES as i64);
            let peaks: Vec<u16> = (first..first + per as i64)
                .map(|b| {
                    usize::try_from(b - self.first_bucket)
                        .ok()
                        .and_then(|i| self.buckets.get(i).copied())
                        .unwrap_or(0)
                })
                .collect();
            // Buckets before this packet are no longer needed.
            while self.first_bucket < first && self.buckets.pop_front().is_some() {
                self.first_bucket += 1;
            }
            if let Ok(mut ring) = ring.lock() {
                ring.push(
                    Packet {
                        time,
                        keyframe: true,
                        data: Arc::from(packet.data),
                    },
                    Arc::from(peaks),
                );
            }
        }
        Ok(())
    }
}

/// Reports cost every [`COST_EVERY`] of sound.
fn account(
    busy: &mut (Duration, u64),
    spent: Duration,
    frames: u64,
    rate: u32,
    events: &dyn Fn(AudioNews),
) {
    busy.0 += spent;
    busy.1 += frames;
    let sound = Duration::from_nanos(busy.1 * 1_000_000_000 / u64::from(rate.max(1)));
    if sound >= COST_EVERY {
        events(AudioNews::Cost {
            busy: busy.0,
            sound,
        });
        *busy = (Duration::ZERO, 0);
    }
}

/// One source track's loop state.
struct Run<'a, S: AudioSource, E: AudioEncoder> {
    track: Track<S, E>,
    clock: &'a dyn Clock,
    ring: &'a Mutex<AudioRing>,
    strip: &'a Mutex<Strip>,
    outlet: Outlet,
    aligner: Aligner,
    last_data: Timestamp,
    packer: Packer,
    silence: Silence,
    /// Time in [`Run::feed`] and the stereo frames it took, since the last report.
    busy: (Duration, u64),
}

impl<'a, S: AudioSource, E: AudioEncoder> Run<'a, S, E> {
    fn new(
        track: Track<S, E>,
        start: Timestamp,
        clock: &'a dyn Clock,
        ring: &'a Mutex<AudioRing>,
        strip: &'a Mutex<Strip>,
        outlet: Outlet,
    ) -> Self {
        Self {
            track,
            clock,
            ring,
            strip,
            outlet,
            aligner: Aligner::starting_at(start),
            last_data: start,
            packer: Packer::default(),
            silence: Silence::new(),
            busy: (Duration::ZERO, 0),
        }
    }

    fn strip(&self) -> Strip {
        self.strip.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn until(&mut self, stop: &AtomicBool, events: &dyn Fn(AudioNews)) -> Result<(), String> {
        while !stop.load(Ordering::SeqCst) {
            // Idle is judged from before the read: anything captured up to then
            // would have been in this read, so silence filled behind it is never
            // overwritten by audio that was merely late.
            let asked = self.clock.now();
            let blocks = match self.track.source.read(READ_WAIT) {
                Ok(blocks) => blocks,
                Err(AudioError::Closed) => return Err("the audio source closed".into()),
                Err(AudioError::Failed(e)) => return Err(e),
            };
            let idle = blocks.is_empty() && asked.saturating_since(self.last_data) > IDLE_LAG;
            if !self.take(&blocks, idle.then(|| behind(asked, IDLE_LAG)), events)? {
                return Ok(());
            }
        }
        // What the device captured before the stop still belongs in the buffer.
        if let Ok(blocks) = self.track.source.read(Duration::ZERO) {
            self.take(&blocks, None, events)?;
        }
        Ok(())
    }

    /// Places `blocks` on the stream, or silence up to `quiet_to`, and feeds them on.
    /// `false` where the stream ends: at a hole longer than [`HOLE`].
    fn take(
        &mut self,
        blocks: &[Block],
        quiet_to: Option<Timestamp>,
        events: &dyn Fn(AudioNews),
    ) -> Result<bool, String> {
        let strip = self.strip();
        // The sync offset holds the source back: its sound belongs that much later.
        let offset = strip.offset();
        let mut samples = Vec::new();
        let mut whole = true;
        if let Some(to) = quiet_to {
            whole = self.aligner.short_of(to + offset) <= HOLE;
            if whole {
                self.aligner.fill_to(to + offset, &mut samples);
            }
        }
        for block in blocks {
            whole = self.aligner.short_of(block.time + offset) <= HOLE;
            if !whole {
                break;
            }
            self.aligner
                .push(block.time + offset, &block.samples, &mut samples);
            self.last_data = self.clock.now();
        }
        if !samples.is_empty() {
            self.feed(samples, &strip, events)?;
        }
        Ok(whole)
    }

    fn feed(
        &mut self,
        mut samples: Vec<f32>,
        strip: &Strip,
        events: &dyn Fn(AudioNews),
    ) -> Result<(), String> {
        let began = self.clock.now();
        let frames = (samples.len() / CHANNELS) as u64;
        let first = self.aligner.frames().saturating_sub(frames);
        // Judged before the strip: a source muted here is not a silent one.
        let loudest = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let from = self.aligner.time_of(first);
        let silent = from.and_then(|from| self.silence.update(from, loudest));
        strip.apply(&mut samples);
        if let Ok(mut meter) = self.outlet.meter.lock() {
            meter.add(&samples);
        }
        if let (Some(origin), Ok(mut tap)) = (self.aligner.time_of(0), self.outlet.tap.lock()) {
            tap.push(origin, first, &samples);
        }
        let aligner = &self.aligner;
        self.packer
            .pack(&mut self.track.encoder, &samples, self.ring, |frame| {
                time_of(aligner, frame)
            })?;
        if let Some(silent) = silent {
            events(AudioNews::Silent(silent));
        }
        let rate = self.track.encoder.info().rate;
        let spent = self.clock.now().saturating_since(began);
        account(&mut self.busy, spent, frames, rate, events);
        Ok(())
    }
}

/// When stream frame `frame` belongs (before the stream's start for priming).
fn time_of(aligner: &Aligner, frame: i64) -> Timestamp {
    let at = |f: u64| aligner.time_of(f).unwrap_or(Timestamp::ZERO);
    if frame >= 0 {
        at(frame.unsigned_abs())
    } else {
        let origin = at(0);
        let back = at(frame.unsigned_abs()).saturating_since(origin);
        behind(origin, back)
    }
}

/// One mix track's loop state.
struct Mix<E: AudioEncoder> {
    encoder: E,
    packer: Packer,
    /// When the mix's frame 0 belongs.
    origin: Timestamp,
    /// Frames mixed so far.
    frames: u64,
    busy: (Duration, u64),
}

impl<E: AudioEncoder> Mix<E> {
    /// Mixes and encodes every whole block that belongs before `until`. `false` where
    /// the mix ends: with more due than [`HOLE`], which no tap still holds.
    fn until(
        &mut self,
        until: Timestamp,
        keys: &[TrackKey],
        outlets: &Outlets,
        ring: &Mutex<AudioRing>,
        clock: &dyn Clock,
        events: &dyn Fn(AudioNews),
    ) -> Result<bool, String> {
        let began = clock.now();
        let sources: Vec<Arc<Mutex<Tap>>> = outlets
            .lock()
            .map(|o| {
                keys.iter()
                    .filter_map(|k| o.get(k).map(|o| Arc::clone(&o.tap)))
                    .collect()
            })
            .unwrap_or_default();
        // A source behind `until` holds the mix back, down to MIX_WAIT behind now.
        let floor = behind(began, MIX_WAIT).min(until);
        let until = sources
            .iter()
            .filter_map(|tap| tap.lock().ok().and_then(|tap| tap.end()))
            .fold(until, Timestamp::min)
            .max(floor);
        let due = frames_in(until.saturating_since(self.origin)).saturating_sub(self.frames);
        if due > frames_in(HOLE) {
            return Ok(false);
        }
        let blocks = due / MIX_BLOCK as u64;
        if blocks == 0 {
            return Ok(true);
        }
        let mut mixed = vec![0.0f32; blocks as usize * MIX_BLOCK * CHANNELS];
        let from = frames_from(self.origin, i64::try_from(self.frames).unwrap_or(i64::MAX));
        for tap in &sources {
            if let Ok(tap) = tap.lock() {
                tap.add_into(from, &mut mixed);
            }
        }
        let origin = self.origin;
        self.packer.pack(&mut self.encoder, &mixed, ring, |frame| {
            frames_from(origin, frame)
        })?;
        let made = blocks * MIX_BLOCK as u64;
        self.frames += made;
        let rate = self.encoder.info().rate;
        let spent = clock.now().saturating_since(began);
        account(&mut self.busy, spent, made, rate, events);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioNews, MIX_LAG, Outlet, Outlets, Track, spawn, spawn_mix};
    use crate::logic::machine::TrackKey;
    use glint_audio::synthetic::SyntheticAudio;
    use glint_audio::{AudioError, AudioSource, Block};
    use glint_core::audio_ring::AudioRing;
    use glint_core::clock::{Clock, FakeClock, Timestamp};
    use glint_core::media::AudioInfo;
    use glint_core::mixer::Strip;
    use glint_encode::EncodeError;
    use glint_encode::audio::{AudioEncoder, AudioPacket, PcmEncoder};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn a_track_fills_its_ring_on_the_service_clock() {
        let clock = FakeClock::new();
        let start = Timestamp::from_nanos(1_000_000_000);
        clock.set(start);
        let ring = Arc::new(Mutex::new(AudioRing::new(Duration::from_secs(60))));
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let source_clock: Arc<dyn Clock> = Arc::new(clock.clone());
        let outlet = Outlet::new();
        let handle = spawn(
            1,
            start,
            Arc::new(clock.clone()),
            &Strip::default(),
            Arc::clone(&ring),
            outlet.clone(),
            move || {
                Ok(Track {
                    source: SyntheticAudio::new(
                        "test",
                        source_clock,
                        start,
                        Duration::from_secs(1),
                        0.0,
                    ),
                    encoder: PcmEncoder::new(),
                })
            },
            move |_, e| {
                let _ = tx.lock().unwrap().send(e);
            },
        );
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            AudioNews::Started { .. }
        ));
        clock.advance(Duration::from_secs(3));
        let deadline = Instant::now() + Duration::from_secs(5);
        while ring.lock().unwrap().stats().0 < Duration::from_millis(2900) {
            assert!(Instant::now() < deadline, "the ring never filled");
            std::thread::sleep(Duration::from_millis(5));
        }
        handle.stop();
        let cut = ring
            .lock()
            .unwrap()
            .cut(
                start + Duration::from_secs(1),
                start + Duration::from_secs(2),
            )
            .unwrap();
        assert_eq!(cut.fillers(), 0);
        // The click at 2 s (one second into the stream) starts the cut.
        let click = cut.peaks.iter().position(|p| *p > 10_000);
        assert_eq!(click, Some(0));
        // It was metered, and kept in its tap for the mixes.
        assert!(outlet.meter.lock().unwrap().take().peak[0] > 0.3);
        assert!(outlet.tap.lock().unwrap().end().is_some());
        // Its cost over the three seconds (nothing on the fake clock), then its end.
        let rest: Vec<AudioNews> =
            std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(5)).ok())
                .take_while(|e| !matches!(e, AudioNews::Stopped(_)))
                .collect();
        assert!(
            rest.iter()
                .any(|e| matches!(e, AudioNews::Cost { busy, sound }
                if busy.is_zero() && *sound >= super::COST_EVERY)),
            "{rest:?}"
        );
    }

    #[test]
    fn a_mix_sums_its_sources_taps_behind_real_time() {
        let clock = FakeClock::new();
        let start = Timestamp::from_nanos(10_000_000_000);
        clock.set(start);
        // Two sources' taps: 0.25 and 0.125 from 1 s before now, for 2 s.
        let outlets: Outlets = Arc::default();
        let from = Timestamp::from_nanos(start.as_nanos() - 1_000_000_000);
        for (key, value) in [(TrackKey::Game, 0.25f32), (TrackKey::Mic, 0.125)] {
            let outlet = Outlet::new();
            outlet
                .tap
                .lock()
                .unwrap()
                .push(from, 0, &vec![value; 96_000 * 2]);
            outlets.lock().unwrap().insert(key, outlet);
        }
        let ring = Arc::new(Mutex::new(AudioRing::new(Duration::from_secs(60))));
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let handle = spawn_mix(
            7,
            Arc::new(clock.clone()),
            vec![
                TrackKey::Game,
                TrackKey::Mic,
                TrackKey::App("gone.exe".into()),
            ],
            Arc::clone(&outlets),
            Arc::clone(&ring),
            || Ok(PcmEncoder::new()),
            move |_, e| {
                let _ = tx.lock().unwrap().send(e);
            },
        );
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            AudioNews::Started { .. }
        ));
        clock.advance(Duration::from_millis(500));
        let begun = Timestamp::from_nanos(start.as_nanos() - MIX_LAG.as_nanos() as u64);
        let end = begun + Duration::from_millis(300);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ring.lock().unwrap().reaches(end) {
            assert!(Instant::now() < deadline, "the mix never caught up");
            std::thread::sleep(Duration::from_millis(5));
        }
        handle.stop();
        let cut = ring.lock().unwrap().cut(begun, end).unwrap();
        // Both sources, summed: 0.375 of full scale, everywhere after the priming.
        let loud = cut.peaks.iter().skip(4).copied().collect::<Vec<_>>();
        assert!(!loud.is_empty());
        let want = (0.375f32 * 32767.0).round() as u16;
        assert!(loud.iter().all(|p| p.abs_diff(want) <= 2), "{loud:?}");
    }

    /// A 10 ms block of a source's processed sound from stream frame `first`, with a
    /// click (0.4) on the first frame of each second, as the self-test's sources make.
    fn block(first: u64) -> Vec<f32> {
        let rate = u64::from(glint_core::audio::RATE);
        (first..first + super::MIX_BLOCK as u64)
            .flat_map(|f| {
                let v = if f % rate == 0 { 0.4 } else { 0.0 };
                [v, v]
            })
            .collect()
    }

    /// A mix of the game and the mic whose frame 0 and both sources' frame 0 belong at
    /// `origin`, its ring started.
    fn two_source_mix(
        origin: Timestamp,
    ) -> (super::Mix<PcmEncoder>, Outlets, Arc<Mutex<AudioRing>>) {
        use glint_encode::audio::AudioEncoder;
        let outlets: Outlets = Arc::default();
        for key in [TrackKey::Game, TrackKey::Mic] {
            outlets.lock().unwrap().insert(key, Outlet::new());
        }
        let encoder = PcmEncoder::new();
        let ring = Arc::new(Mutex::new(AudioRing::new(Duration::from_secs(60))));
        ring.lock()
            .unwrap()
            .begin(encoder.info(), encoder.silence());
        let mix = super::Mix {
            encoder,
            packer: super::Packer::default(),
            origin,
            frames: 0,
            busy: (Duration::ZERO, 0),
        };
        (mix, outlets, ring)
    }

    /// Both sources deliver block `k` (10 ms) into their taps, as `Run::feed` does.
    fn deliver(outlets: &Outlets, origin: Timestamp, k: u64) {
        let first = k * super::MIX_BLOCK as u64;
        for key in [TrackKey::Game, TrackKey::Mic] {
            let tap = Arc::clone(&outlets.lock().unwrap()[&key].tap);
            tap.lock().unwrap().push(origin, first, &block(first));
        }
    }

    /// One pass of the mix thread at `now`.
    fn mix_pass(
        mix: &mut super::Mix<PcmEncoder>,
        outlets: &Outlets,
        ring: &Mutex<AudioRing>,
        clock: &FakeClock,
    ) {
        let keys = [TrackKey::Game, TrackKey::Mic];
        let until = super::behind(clock.now(), MIX_LAG);
        let goes_on = mix.until(until, &keys, outlets, ring, clock, &|_| {});
        assert_eq!(goes_on, Ok(true));
    }

    /// Where the mix in `ring` clicks over `seconds` from `origin`, ms from `origin`.
    fn clicks_heard(ring: &Mutex<AudioRing>, origin: Timestamp, seconds: u64) -> Vec<u64> {
        let rate = u64::from(glint_core::audio::RATE);
        let cut = ring
            .lock()
            .unwrap()
            .cut(origin, origin + Duration::from_secs(seconds))
            .unwrap();
        // The cut lasts to the end it was asked for, whatever holes it had.
        assert!(cut.frames() - u64::from(cut.skip) >= seconds * rate);
        let mut heard = Vec::new();
        let mut first = 0u64;
        for packet in &cut.packets {
            let sound: &[u8] = if packet.filler { &[] } else { &packet.data };
            for (i, f) in sound.as_chunks::<4>().0.iter().enumerate() {
                if i16::from_le_bytes([f[0], f[1]]) > 10_000
                    && let Some(at) = (first + i as u64).checked_sub(u64::from(cut.skip))
                {
                    heard.push(at * 1000 / rate);
                }
            }
            first += u64::from(packet.frames);
        }
        heard.retain(|ms| *ms < seconds * 1000);
        heard
    }

    /// The self-test's flake, made deterministic: the mix thread misses its passes
    /// for 4 s of clock time while both sources keep delivering (the fast fake clock
    /// moved by the video pipeline, a starved mix thread). Every click both sources
    /// delivered on time belongs in the mix, at its second.
    #[test]
    fn a_late_mix_pass_keeps_every_click_its_sources_delivered() {
        let origin = Timestamp::from_nanos(10_000_000_000);
        let clock = FakeClock::new();
        clock.set(origin);
        let (mut mix, outlets, ring) = two_source_mix(origin);
        for k in 0..600u64 {
            clock.set(origin + Duration::from_millis(10 * (k + 1)));
            deliver(&outlets, origin, k);
            // The mix thread gets no time from 0.5 s to 4.5 s.
            if !(50..450).contains(&k) {
                mix_pass(&mut mix, &outlets, &ring, &clock);
            }
        }
        let heard = clicks_heard(&ring, origin, 5);
        // What is heard is on its second: the mix drops sound, it never moves it.
        assert!(heard.iter().all(|ms| ms % 1000 == 0), "{heard:?}");
        assert_eq!(
            heard,
            [0, 1000, 2000, 3000, 4000],
            "clicks lost from the mix"
        );
    }

    /// Both sources deliver 190 ms late around the click at 2 s (their threads
    /// starved, the device holding the sound), while the mix runs on time. Each
    /// source's own track keeps the click; the mix must too.
    #[test]
    fn a_source_delivering_late_still_reaches_the_mix() {
        let origin = Timestamp::from_nanos(10_000_000_000);
        let clock = FakeClock::new();
        clock.set(origin);
        let (mut mix, outlets, ring) = two_source_mix(origin);
        for k in 0..500u64 {
            clock.set(origin + Duration::from_millis(10 * (k + 1)));
            // Blocks 195 to 219 (1.95 s to 2.2 s) arrive together, at 2.2 s.
            match k {
                195..=218 => {}
                219 => (195..=219).for_each(|j| deliver(&outlets, origin, j)),
                _ => deliver(&outlets, origin, k),
            }
            mix_pass(&mut mix, &outlets, &ring, &clock);
        }
        let heard = clicks_heard(&ring, origin, 4);
        assert!(heard.iter().all(|ms| ms % 1000 == 0), "{heard:?}");
        assert_eq!(heard, [0, 1000, 2000, 3000], "clicks lost from the mix");
    }

    /// The PC sleeps this long in the tests below.
    const SLEEP: Duration = Duration::from_secs(8 * 3600);

    /// A source with nothing to say, as a quiet process is.
    struct Quiet;

    impl AudioSource for Quiet {
        fn describe(&self) -> String {
            "quiet".into()
        }

        fn read(&mut self, _: Duration) -> Result<Vec<Block>, AudioError> {
            std::thread::sleep(Duration::from_millis(1));
            Ok(Vec::new())
        }
    }

    /// A PCM encoder that adds up the frames it is given.
    struct Counting(PcmEncoder, Arc<AtomicU64>);

    impl AudioEncoder for Counting {
        fn info(&self) -> AudioInfo {
            self.0.info()
        }

        fn backend(&self) -> String {
            self.0.backend()
        }

        fn silence(&self) -> Arc<[u8]> {
            self.0.silence()
        }

        fn encode(&mut self, samples: &[f32]) -> Result<Vec<AudioPacket>, EncodeError> {
            let frames = (samples.len() / glint_core::audio::CHANNELS) as u64;
            self.1.fetch_add(frames, Ordering::SeqCst);
            self.0.encode(samples)
        }
    }

    /// A track's news, and where to send it from its thread.
    fn news() -> (
        impl Fn(u64, AudioNews) + Send + 'static,
        mpsc::Receiver<AudioNews>,
    ) {
        let (tx, rx) = mpsc::channel();
        (
            move |_, e| {
                let _ = tx.send(e);
            },
            rx,
        )
    }

    /// How the track ended, `None` if it goes on.
    fn ended(rx: &mpsc::Receiver<AudioNews>) -> Option<Result<(), String>> {
        std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(5)).ok()).find_map(|e| match e {
            AudioNews::Stopped(result) => Some(result),
            AudioNews::Started { .. } | AudioNews::Silent(_) | AudioNews::Cost { .. } => None,
        })
    }

    /// Hours asleep are not hours of silence to make: the track ends well, to be
    /// started anew at once, having made a moment of sound at most.
    #[test]
    fn a_sleep_ends_a_track_instead_of_filling_it_with_silence() {
        let clock = FakeClock::new();
        let start = Timestamp::from_nanos(10_000_000_000);
        clock.set(start);
        let ring = Arc::new(Mutex::new(AudioRing::new(Duration::from_secs(60))));
        let made = Arc::new(AtomicU64::new(0));
        let (tell, rx) = news();
        let encoder = Counting(PcmEncoder::new(), Arc::clone(&made));
        let handle = spawn(
            1,
            start,
            Arc::new(clock.clone()),
            &Strip::default(),
            Arc::clone(&ring),
            Outlet::new(),
            move || {
                Ok(Track {
                    source: Quiet,
                    encoder,
                })
            },
            tell,
        );
        clock.advance(Duration::from_secs(1));
        // Silence is filled half a second behind: the second is under way.
        let deadline = Instant::now() + Duration::from_secs(20);
        while made.load(Ordering::SeqCst) < 23_000 {
            assert!(Instant::now() < deadline, "silence never came");
            std::thread::sleep(Duration::from_millis(1));
        }
        clock.advance(SLEEP);
        let ended = ended(&rx);
        let frames = made.load(Ordering::SeqCst);
        assert!(frames <= 48_000, "{frames} frames for a second awake");
        assert_eq!(ended, Some(Ok(())));
        handle.stop();
    }

    #[test]
    fn a_sleep_ends_a_mix_instead_of_filling_it_with_silence() {
        let clock = FakeClock::new();
        clock.set(Timestamp::from_nanos(10_000_000_000));
        let ring = Arc::new(Mutex::new(AudioRing::new(Duration::from_secs(60))));
        let made = Arc::new(AtomicU64::new(0));
        let (tell, rx) = news();
        let encoder = Counting(PcmEncoder::new(), Arc::clone(&made));
        let handle = spawn_mix(
            1,
            Arc::new(clock.clone()),
            vec![TrackKey::Game, TrackKey::Mic],
            Outlets::default(),
            ring,
            move || Ok(encoder),
            tell,
        );
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(20)).expect("starts"),
            AudioNews::Started { .. }
        ));
        clock.advance(SLEEP);
        let ended = ended(&rx);
        let frames = made.load(Ordering::SeqCst);
        assert!(frames <= 48_000, "{frames} frames for no time awake");
        assert_eq!(ended, Some(Ok(())));
        handle.stop();
    }

    /// A device that delivers 10 ms blocks, a click on each whole second from `origin`,
    /// and nothing while the PC is asleep.
    struct Napping {
        clock: FakeClock,
        origin: Timestamp,
        next: Duration,
        asleep: std::ops::Range<Duration>,
    }

    impl AudioSource for Napping {
        fn describe(&self) -> String {
            "napping".into()
        }

        fn read(&mut self, _: Duration) -> Result<Vec<Block>, AudioError> {
            let step = Duration::from_millis(10);
            let mut out = Vec::new();
            loop {
                if self.asleep.contains(&self.next) {
                    self.next = self.asleep.end;
                }
                let time = self.origin + self.next;
                if time + step > self.clock.now() {
                    break;
                }
                out.push(Block {
                    time,
                    samples: block(glint_core::mixer::frames_in(self.next)),
                });
                self.next += step;
            }
            if out.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(out)
        }
    }

    /// A track over three seconds awake, `asleep`, and three more awake: started anew
    /// when it ends, as the service does. Its ring.
    fn track_across(asleep: Duration, origin: Timestamp) -> Arc<Mutex<AudioRing>> {
        let clock = FakeClock::new();
        clock.set(origin);
        let ring = Arc::new(Mutex::new(AudioRing::new(Duration::from_secs(60))));
        let awake = Duration::from_secs(3);
        let track = |start: Duration| {
            let (tell, rx) = news();
            let source = Napping {
                clock: clock.clone(),
                origin,
                next: start,
                asleep: awake..awake + asleep,
            };
            let handle = spawn(
                1,
                origin + start,
                Arc::new(clock.clone()),
                &Strip::default(),
                Arc::clone(&ring),
                Outlet::new(),
                move || {
                    Ok(Track {
                        source,
                        encoder: PcmEncoder::new(),
                    })
                },
                tell,
            );
            (handle, rx)
        };
        let filled = |to: Duration| {
            let deadline = Instant::now() + Duration::from_secs(20);
            // Whole packets: the last one is not full yet.
            let to = origin + to.saturating_sub(Duration::from_millis(22));
            while !ring.lock().unwrap().reaches(to) {
                assert!(Instant::now() < deadline, "the ring never filled");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let (first, rx) = track(Duration::ZERO);
        clock.advance(awake);
        filled(awake);
        clock.advance(asleep);
        // Awake again: the device's next block says when it is.
        clock.advance(Duration::from_millis(10));
        assert_eq!(ended(&rx), Some(Ok(())));
        first.stop();
        let (second, _rx) = track(awake + asleep);
        clock.advance(awake);
        filled(awake + asleep + awake);
        second.stop();
        ring
    }

    /// A save over a nap holds the sound before it, silence for as long as it lasted,
    /// and the sound after it where the picture has it.
    #[test]
    fn a_save_across_a_nap_is_silent_for_its_length_and_on_time_after() {
        let origin = Timestamp::from_nanos(10_000_000_000);
        let ring = track_across(Duration::from_secs(30), origin);
        let heard = clicks_heard(&ring, origin, 35);
        assert_eq!(heard, [0, 1000, 2000, 33_000, 34_000]);
    }

    /// The same over a night. What came before it has aged out of the buffer, as the
    /// picture's has.
    #[test]
    fn a_save_across_a_night_is_silent_until_the_sound_after_it() {
        let origin = Timestamp::from_nanos(10_000_000_000);
        let ring = track_across(SLEEP, origin);
        let night = SLEEP.as_secs();
        let heard = clicks_heard(&ring, origin, 3 + night + 2);
        assert_eq!(heard, [(3 + night) * 1000, (4 + night) * 1000]);
        // A save after waking is the sound since.
        let woke = origin + Duration::from_secs(3 + night);
        assert_eq!(clicks_heard(&ring, woke, 2), [0, 1000]);
        let bytes = ring.lock().unwrap().stats().1;
        assert!(bytes < 60 * 48_000 * 4, "{bytes} bytes held");
    }

    /// Whether a source of `level` through `strip` is told silent within 11 s.
    fn told_silent(level: f32, strip: &Strip) -> bool {
        struct Steady(FakeClock, Timestamp, f32);
        impl AudioSource for Steady {
            fn describe(&self) -> String {
                "steady".into()
            }

            fn read(&mut self, _: Duration) -> Result<Vec<Block>, AudioError> {
                let mut out = Vec::new();
                while self.1 + Duration::from_millis(10) <= self.0.now() {
                    out.push(Block {
                        time: self.1,
                        samples: vec![self.2; super::MIX_BLOCK * 2],
                    });
                    self.1 = self.1 + Duration::from_millis(10);
                }
                Ok(out)
            }
        }
        let clock = FakeClock::new();
        let start = Timestamp::from_nanos(10_000_000_000);
        clock.set(start);
        let ring = Mutex::new(AudioRing::new(Duration::from_secs(60)));
        let strip = Mutex::new(strip.clone());
        let track = Track {
            source: Steady(clock.clone(), start, level),
            encoder: PcmEncoder::new(),
        };
        let mut run = super::Run::new(track, start, &clock, &ring, &strip, Outlet::new());
        let silent = std::cell::Cell::new(false);
        for _ in 0..11 {
            clock.advance(Duration::from_secs(1));
            let blocks = run.track.source.read(Duration::ZERO).unwrap();
            run.take(&blocks, None, &|news| {
                if let AudioNews::Silent(now) = news {
                    silent.set(now);
                }
            })
            .unwrap();
        }
        silent.get()
    }

    /// A game muted in Studio, or its fader pulled down, is not a silent game: what
    /// the game makes is judged, not what is left of it.
    #[test]
    fn only_the_source_s_own_silence_is_told() {
        let heard = Strip::default();
        let muted = Strip {
            muted: true,
            ..Strip::default()
        };
        let down = Strip {
            gain: 0.0,
            ..Strip::default()
        };
        assert!(told_silent(0.0, &heard));
        assert!(!told_silent(0.5, &heard));
        assert!(!told_silent(0.5, &muted));
        assert!(!told_silent(0.5, &down));
    }
}
