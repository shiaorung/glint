//! The audio mixer. Pure: what each source's strip does to its
//! sound, which of the clip's six tracks each source is in, and the levels shown.
//!
//! - A [`Strip`] is one source's settings: gain, mute, mono, balance, a sync offset
//!   and the tracks it is routed to.
//! - The shared mixer is `config.toml`'s `[audio]`. A game's profile keeps its own
//!   strip for any source it unlinks ([`Own`]); the rest follow the shared mixer.
//!   [`strips`] gives the mixer in effect.
//! - [`outputs`] turns the strips into the clip's tracks, in number order: track 1 by
//!   default holds every source mixed, so a clip sounds whole in any player, and each
//!   source also has a track of its own after it, for editing.
//! - [`Tap`] keeps a source's processed sound for a moment so the service can mix
//!   the tracks that hold more than one source, on the service clock.

use std::collections::VecDeque;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::audio::{CHANNELS, RATE};
use crate::clock::Timestamp;
use crate::config::{Config, TrackRole};
use crate::profiles::Profile;

/// How many tracks a clip can hold (OBS's count).
pub const TRACKS: u8 = 6;
/// The longest sync offset, ms: a source can be held back this far behind the rest.
pub const OFFSET_MAX_MS: u32 = 1000;
/// The highest gain, linear (+12 dB).
pub const GAIN_MAX: f32 = 4.0;

/// Which source a strip mixes.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    /// The captured game's sound.
    Game,
    /// The microphone.
    Mic,
    /// An app, by executable name, lowercase.
    App(String),
}

impl Source {
    /// Its name in files: `game`, `mic`, or the app's executable, lowercase.
    pub fn id(&self) -> String {
        match self {
            Source::Game => "game".into(),
            Source::Mic => "mic".into(),
            Source::App(exe) => exe.clone(),
        }
    }

    /// The source named `id` in a file.
    pub fn parse(id: &str) -> Source {
        let id = id.trim().to_ascii_lowercase();
        match id.as_str() {
            "game" => Source::Game,
            "mic" => Source::Mic,
            _ => Source::App(id),
        }
    }

    /// What it records.
    pub fn role(&self) -> TrackRole {
        match self {
            Source::Game => TrackRole::Game,
            Source::Mic => TrackRole::Mic,
            Source::App(_) => TrackRole::App,
        }
    }
}

/// One source's settings in the mixer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Strip {
    /// Linear gain, 0 to [`GAIN_MAX`].
    pub gain: f32,
    /// Recorded silent; its tracks stay in the clip.
    pub muted: bool,
    /// Both channels carry their average.
    pub mono: bool,
    /// -1 (left only) to 1 (right only); 0 leaves both sides whole.
    pub balance: f32,
    /// Held back this long behind the other sources, ms, 0 to [`OFFSET_MAX_MS`].
    pub offset_ms: u32,
    /// The clip's tracks it is in, 1 to [`TRACKS`], ascending.
    pub tracks: Vec<u8>,
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            gain: 1.0,
            muted: false,
            mono: false,
            balance: 0.0,
            offset_ms: 0,
            tracks: vec![1],
        }
    }
}

impl Strip {
    /// Its gain and balance, where not finite, as a new strip's: no file holds
    /// such a number and loads again.
    pub(crate) fn make_finite(&mut self) {
        let d = Strip::default();
        let all = (f32::MIN, f32::MAX);
        self.gain = crate::config::finite_in(self.gain, all, d.gain);
        self.balance = crate::config::finite_in(self.balance, all, d.balance);
    }

    /// This strip with every value in range: tracks sorted, each once, 1 to 6.
    pub fn sanitized(&self) -> Strip {
        let finite = |v: f32, d: f32| if v.is_finite() { v } else { d };
        let mut tracks: Vec<u8> = self
            .tracks
            .iter()
            .copied()
            .filter(|t| (1..=TRACKS).contains(t))
            .collect();
        tracks.sort_unstable();
        tracks.dedup();
        Strip {
            gain: finite(self.gain, 1.0).clamp(0.0, GAIN_MAX),
            muted: self.muted,
            mono: self.mono,
            balance: finite(self.balance, 0.0).clamp(-1.0, 1.0),
            offset_ms: self.offset_ms.min(OFFSET_MAX_MS),
            tracks,
        }
    }

    /// The gain applied: 0 when muted.
    pub fn level(&self) -> f32 {
        if self.muted { 0.0 } else { self.gain }
    }

    /// Each side's share after the balance: the side it leans to stays whole, the
    /// other falls in a straight line to nothing.
    pub fn sides(&self) -> (f32, f32) {
        let b = self.balance.clamp(-1.0, 1.0);
        ((1.0 - b).min(1.0), (1.0 + b).min(1.0))
    }

    /// The sync offset.
    pub fn offset(&self) -> Duration {
        Duration::from_millis(u64::from(self.offset_ms.min(OFFSET_MAX_MS)))
    }

    /// Whether it is in track `track`.
    pub fn routes(&self, track: u8) -> bool {
        self.tracks.contains(&track)
    }

    /// Puts it in track `track`, or takes it out.
    pub fn toggle(&mut self, track: u8) {
        if !(1..=TRACKS).contains(&track) {
            return;
        }
        if let Some(i) = self.tracks.iter().position(|t| *t == track) {
            self.tracks.remove(i);
        } else {
            self.tracks.push(track);
            self.tracks.sort_unstable();
        }
    }

    /// Applies the strip to interleaved stereo samples: mono, then balance, then
    /// gain (nothing when muted).
    pub fn apply(&self, samples: &mut [f32]) {
        let level = self.level();
        let (left, right) = self.sides();
        for frame in samples.as_chunks_mut::<CHANNELS>().0 {
            let (mut l, mut r) = (frame[0], frame[1]);
            if self.mono {
                let m = 0.5 * (l + r);
                (l, r) = (m, m);
            }
            frame[0] = l * left * level;
            frame[1] = r * right * level;
        }
    }
}

/// A source a game's profile mixes its own way, not the shared mixer's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
    /// The source, by [`Source::id`].
    pub source: String,
    /// Its strip in this game.
    pub strip: Strip,
}

/// The shared strip of each source the config records, in clip order: the game,
/// the mic, then each listed app.
pub fn shared(config: &Config) -> Vec<(Source, Strip)> {
    let a = &config.audio;
    let mut out = Vec::new();
    if a.game.enabled {
        out.push((Source::Game, a.game.strip()));
    }
    if a.mic.enabled {
        out.push((Source::Mic, a.mic.strip()));
    }
    for app in &a.apps {
        let exe = app.exe.trim().to_ascii_lowercase();
        if !exe.is_empty() {
            out.push((Source::App(exe), app.strip()));
        }
    }
    out
}

/// The mixer in effect while `profile`'s game is captured: each recorded source with
/// the game's own strip when it keeps one, else the shared one.
pub fn strips(config: &Config, profile: &Profile) -> Vec<(Source, Strip)> {
    shared(config)
        .into_iter()
        .map(|(source, strip)| {
            let own = own(profile, &source).cloned();
            (source, own.unwrap_or(strip).sanitized())
        })
        .collect()
}

/// The mixer while the game's place holds everything the PC plays: an app's sound
/// is in that already, so the app leaves each track they would share, where it
/// would be heard twice, and keeps the rest.
pub fn with_everything(mut strips: Vec<(Source, Strip)>) -> Vec<(Source, Strip)> {
    let everything = strips
        .iter()
        .find(|(source, _)| *source == Source::Game)
        .map(|(_, strip)| strip.tracks.clone())
        .unwrap_or_default();
    for (source, strip) in &mut strips {
        if matches!(source, Source::App(_)) {
            strip.tracks.retain(|t| !everything.contains(t));
        }
    }
    strips
}

/// The game's own strip for `source`, if it keeps one.
pub fn own<'a>(profile: &'a Profile, source: &Source) -> Option<&'a Strip> {
    profile
        .mixer
        .iter()
        .find(|o| Source::parse(&o.source) == *source)
        .map(|o| &o.strip)
}

/// One of the clip's tracks: its number and the sources mixed in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// 1 to [`TRACKS`].
    pub number: u8,
    /// The sources in it, in clip order.
    pub sources: Vec<Source>,
}

impl Output {
    /// Whether it mixes more than one source.
    pub fn mixed(&self) -> bool {
        self.sources.len() > 1
    }
}

/// The clip's tracks for `strips`, in number order; a track no source is routed to
/// is left out. A muted source still counts: it is recorded silent.
pub fn outputs(strips: &[(Source, Strip)]) -> Vec<Output> {
    (1..=TRACKS)
        .filter_map(|number| {
            let sources: Vec<Source> = strips
                .iter()
                .filter(|(_, s)| s.routes(number))
                .map(|(source, _)| source.clone())
                .collect();
            (!sources.is_empty()).then_some(Output { number, sources })
        })
        .collect()
}

/// The tracks a clip cut now holds: each output with only its sources
/// that were recorded, in number order. An output left with no source is dropped,
/// and so is one with the same sources as an earlier track: the same sound twice.
pub fn clip_tracks(outputs: &[Output], recorded: &[Source]) -> Vec<Output> {
    let mut out: Vec<Output> = Vec::new();
    for output in outputs {
        let sources: Vec<Source> = output
            .sources
            .iter()
            .filter(|s| recorded.contains(s))
            .cloned()
            .collect();
        if !sources.is_empty() && !out.iter().any(|kept| kept.sources == sources) {
            out.push(Output {
                number: output.number,
                sources,
            });
        }
    }
    out
}

/// The track a newly listed app gets to itself beside track 1: the lowest from 2 no
/// source is routed to, if any is left.
pub fn free_track(config: &Config) -> Option<u8> {
    let taken = shared(config);
    (2..=TRACKS).find(|n| !taken.iter().any(|(_, s)| s.routes(*n)))
}

/// Levels measured since the last look: each side's loudest sample and its RMS,
/// linear (1 is full scale).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Level {
    /// Loudest sample, left and right.
    pub peak: [f32; 2],
    /// Root mean square, left and right.
    pub rms: [f32; 2],
}

/// Adds up a source's levels between looks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Meter {
    peak: [f32; 2],
    squares: [f64; 2],
    frames: u64,
}

impl Meter {
    /// Takes in interleaved stereo samples.
    pub fn add(&mut self, samples: &[f32]) {
        for frame in samples.as_chunks::<CHANNELS>().0 {
            for (side, v) in frame.iter().copied().enumerate() {
                self.peak[side] = self.peak[side].max(v.abs());
                self.squares[side] += f64::from(v) * f64::from(v);
            }
            self.frames += 1;
        }
    }

    /// The levels since the last look, and starts again.
    pub fn take(&mut self) -> Level {
        let n = self.frames.max(1) as f64;
        let level = Level {
            peak: self.peak,
            rms: self.squares.map(|s| (s / n).sqrt() as f32),
        };
        *self = Meter::default();
        level
    }
}

/// Decibels of a linear level (full scale is 0 dB); silence is `-inf`.
pub fn db(linear: f32) -> f32 {
    if linear <= 0.0 {
        f32::NEG_INFINITY
    } else {
        20.0 * linear.log10()
    }
}

/// The linear level of `db` decibels.
pub fn linear(db: f32) -> f32 {
    if db == f32::NEG_INFINITY {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

/// A source's processed sound kept for a moment, on the service clock, so the
/// service can mix it into the tracks it shares with other sources.
#[derive(Clone, Debug)]
pub struct Tap {
    /// When stream frame 0 belongs.
    origin: Option<Timestamp>,
    /// The stream frame of the first sample held.
    first: u64,
    samples: VecDeque<f32>,
    /// Most frames held.
    keep: usize,
}

impl Tap {
    /// A tap that keeps the last `keep` of sound.
    pub fn new(keep: Duration) -> Self {
        Self {
            origin: None,
            first: 0,
            samples: VecDeque::new(),
            keep: frames_in(keep) as usize,
        }
    }

    /// Takes samples that continue the stream at stream frame `frame`, whose frame 0
    /// belongs at `origin`. A new origin, or a jump, starts the tap over.
    pub fn push(&mut self, origin: Timestamp, frame: u64, samples: &[f32]) {
        let end = self.first + (self.samples.len() / CHANNELS) as u64;
        if self.origin != Some(origin) || frame != end {
            self.origin = Some(origin);
            self.first = frame;
            self.samples.clear();
        }
        self.samples.extend(samples.iter().copied());
        let over = (self.samples.len() / CHANNELS).saturating_sub(self.keep);
        self.samples.drain(..over * CHANNELS);
        self.first += over as u64;
    }

    /// Adds the frames that belong from `from` on into `out`, interleaved; where the
    /// tap holds nothing (not yet, or no longer), it adds nothing: silence.
    pub fn add_into(&self, from: Timestamp, out: &mut [f32]) {
        let Some(origin) = self.origin else {
            return;
        };
        let wanted = (out.len() / CHANNELS) as i64;
        let start = signed_frames(origin, from);
        let held = (self.samples.len() / CHANNELS) as i64;
        let first = self.first as i64;
        for i in 0..wanted {
            let k = start + i - first;
            if (0..held).contains(&k) {
                let at = k as usize * CHANNELS;
                for c in 0..CHANNELS {
                    out[i as usize * CHANNELS + c] += self.samples[at + c];
                }
            }
        }
    }

    /// When the newest frame held ends, if it holds anything.
    pub fn end(&self) -> Option<Timestamp> {
        let origin = self.origin?;
        let end = self.first + (self.samples.len() / CHANNELS) as u64;
        let nanos = u128::from(end) * 1_000_000_000 / u128::from(RATE);
        Some(origin + Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX)))
    }
}

/// Frames in `d` at the master rate.
pub fn frames_in(d: Duration) -> u64 {
    u64::try_from(d.as_nanos() * u128::from(RATE) / 1_000_000_000).unwrap_or(u64::MAX)
}

/// Frames from `origin` to `t`, negative before it, rounded to the nearest.
fn signed_frames(origin: Timestamp, t: Timestamp) -> i64 {
    let ns = i128::from(t.as_nanos()) - i128::from(origin.as_nanos());
    let rate = i128::from(RATE);
    let frames = (ns * rate + ns.signum() * 500_000_000) / 1_000_000_000;
    i64::try_from(frames).unwrap_or(if ns < 0 { i64::MIN } else { i64::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppTrack;

    fn stereo(frames: &[(f32, f32)]) -> Vec<f32> {
        frames.iter().flat_map(|(l, r)| [*l, *r]).collect()
    }

    /// Nearly five days into one unbroken track the arithmetic outgrows 64 bits.
    #[test]
    fn a_tap_knows_its_end_after_a_week() {
        let mut tap = Tap::new(Duration::from_secs(1));
        let origin = Timestamp::from_nanos(5_000_000_000);
        let week = 7 * 24 * 3600;
        tap.push(origin, week * u64::from(RATE), &stereo(&[(0.5, 0.5); 48]));
        let end = origin + Duration::from_secs(week) + Duration::from_millis(1);
        assert_eq!(tap.end(), Some(end));
    }

    #[test]
    fn a_clip_holds_each_recorded_mix_once() {
        let out = |number: u8, sources: &[Source]| Output {
            number,
            sources: sources.to_vec(),
        };
        let discord = Source::App("discord.exe".into());
        let outputs = [
            out(1, &[Source::Game, Source::Mic, discord.clone()]),
            out(2, &[Source::Game]),
            out(3, &[Source::Mic]),
            out(4, std::slice::from_ref(&discord)),
        ];
        // Discord never ran: track 1 mixes the other two, track 4 is left out.
        let clip = clip_tracks(&outputs, &[Source::Game, Source::Mic]);
        let numbers: Vec<u8> = clip.iter().map(|o| o.number).collect();
        assert_eq!(numbers, [1, 2, 3]);
        assert_eq!(clip[0].sources, [Source::Game, Source::Mic]);
        // Only the game: track 1 is the game alone, and track 2 the same again.
        let clip = clip_tracks(&outputs, &[Source::Game]);
        assert_eq!(clip, [out(1, &[Source::Game])]);
    }

    #[test]
    fn a_strip_makes_mono_then_balances_then_gains() {
        let mut samples = stereo(&[(1.0, 0.0), (0.5, 0.5)]);
        let strip = Strip {
            gain: 2.0,
            mono: true,
            balance: 0.5,
            ..Strip::default()
        };
        strip.apply(&mut samples);
        // Mono: 0.5 each side; balance 0.5 leaves the right whole and halves the left.
        assert_eq!(samples, stereo(&[(0.5, 1.0), (0.5, 1.0)]));
        let mut samples = stereo(&[(0.3, -0.3)]);
        Strip {
            muted: true,
            ..Strip::default()
        }
        .apply(&mut samples);
        assert_eq!(samples, stereo(&[(0.0, 0.0)]));
        // Centered, both sides are whole; fully left, the right is gone.
        assert_eq!(Strip::default().sides(), (1.0, 1.0));
        let left = Strip {
            balance: -1.0,
            ..Strip::default()
        };
        assert_eq!(left.sides(), (1.0, 0.0));
    }

    #[test]
    fn sanitizing_keeps_every_value_in_range() {
        let s = Strip {
            gain: 9.0,
            balance: -3.0,
            offset_ms: 5000,
            tracks: vec![7, 3, 0, 3, 1],
            ..Strip::default()
        }
        .sanitized();
        assert_eq!(s.gain, GAIN_MAX);
        assert_eq!(s.balance, -1.0);
        assert_eq!(s.offset_ms, OFFSET_MAX_MS);
        assert_eq!(s.tracks, [1, 3]);
        let nan = Strip {
            gain: f32::NAN,
            ..Strip::default()
        }
        .sanitized();
        assert_eq!(nan.gain, 1.0);
        let mut t = Strip::default();
        t.toggle(4);
        t.toggle(2);
        assert_eq!(t.tracks, [1, 2, 4]);
        t.toggle(1);
        t.toggle(9);
        assert_eq!(t.tracks, [2, 4]);
    }

    #[test]
    fn by_default_track_one_mixes_everything_and_each_source_has_its_own() {
        let mut config = Config::default();
        config.audio.apps.push(AppTrack {
            exe: "Discord.exe".into(),
            ..AppTrack::default()
        });
        config.audio.apps[0].tracks = vec![1, free_track(&config).unwrap()];
        let outs = outputs(&shared(&config));
        let game = Source::Game;
        let discord = Source::App("discord.exe".into());
        assert_eq!(
            outs,
            [
                Output {
                    number: 1,
                    sources: vec![game.clone(), Source::Mic, discord.clone()],
                },
                Output {
                    number: 2,
                    sources: vec![game],
                },
                Output {
                    number: 3,
                    sources: vec![Source::Mic],
                },
                Output {
                    number: 4,
                    sources: vec![discord],
                },
            ]
        );
        assert!(outs[0].mixed() && !outs[1].mixed());
        // A source turned off is in no track.
        config.audio.mic.enabled = false;
        assert!(
            outputs(&shared(&config))
                .iter()
                .all(|o| !o.sources.contains(&Source::Mic))
        );
    }

    #[test]
    fn a_game_keeps_its_own_strip_for_what_it_unlinks_and_follows_the_rest() {
        let config = Config::default();
        let mut profile = Profile::default();
        profile.mixer.push(Own {
            source: "MIC".into(),
            strip: Strip {
                gain: 2.0,
                tracks: vec![1],
                ..Strip::default()
            },
        });
        let now = strips(&config, &profile);
        assert_eq!(now[0], (Source::Game, config.audio.game.strip()));
        assert_eq!(now[1].0, Source::Mic);
        assert_eq!(now[1].1.gain, 2.0);
        assert_eq!(now[1].1.tracks, [1]);
    }

    #[test]
    fn a_meter_reports_peak_and_rms_per_side_then_starts_again() {
        let mut m = Meter::default();
        m.add(&stereo(&[(0.5, -1.0), (-0.5, 0.0)]));
        let level = m.take();
        assert_eq!(level.peak, [0.5, 1.0]);
        assert!((level.rms[0] - 0.5).abs() < 1e-6);
        assert!((level.rms[1] - (0.5f32).sqrt()).abs() < 1e-6);
        assert_eq!(m.take(), Level::default());
        assert!((db(1.0)).abs() < 1e-6);
        assert!((db(0.5) + 6.0206).abs() < 1e-3);
        assert_eq!(db(0.0), f32::NEG_INFINITY);
        assert!((linear(db(0.25)) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn a_tap_gives_the_sound_that_belongs_at_a_time_and_silence_around_it() {
        let origin = Timestamp::from_nanos(1_000_000_000);
        let mut tap = Tap::new(Duration::from_millis(10));
        // 480 frames (10 ms) of 0.25, from stream frame 0.
        tap.push(origin, 0, &vec![0.25; 480 * CHANNELS]);
        let mut out = vec![0.0; 4 * CHANNELS];
        // 2 frames before the origin, then 2 inside.
        let from = Timestamp::from_nanos(origin.as_nanos() - 2 * 1_000_000_000 / 48_000);
        tap.add_into(from, &mut out);
        assert_eq!(out, [0.0, 0.0, 0.0, 0.0, 0.25, 0.25, 0.25, 0.25]);
        // It keeps only its last 10 ms: 240 more frames push out the first 240.
        tap.push(origin, 480, &vec![0.5; 240 * CHANNELS]);
        let mut early = vec![0.0; CHANNELS];
        tap.add_into(origin, &mut early);
        assert_eq!(early, [0.0, 0.0]);
        let end = tap.end().unwrap();
        assert_eq!(end.as_nanos(), origin.as_nanos() + 15_000_000);
        // A jump in the stream starts it over.
        tap.push(origin, 10_000, &[0.1, 0.1]);
        assert_eq!(tap.first, 10_000);
    }
}
