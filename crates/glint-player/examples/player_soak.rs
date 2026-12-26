//! Dev tool (Windows): does all the window does with its player, over and over in a
//! pseudo-random order, and checks each picture that comes. Not shipped.
//!
//! `player_soak <seconds> <seed> <clip.mp4>...` opens clips, each somewhere in it (some
//! closed before they are open), seeks, scrubs, plays at every speed, runs into the
//! end, and plays two at once as a dissolve does, with no window and every track
//! silent. The first picture of each must be of where it was opened, not of its start.
//! It prints what went wrong, and how long each kind of call held the thread that
//! asked, which is the window's.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok());
    let (Some(seconds), Some(seed), Some(clips)) = (number(0), number(1), args.get(2..)) else {
        println!("usage: player_soak <seconds> <seed> <clip.mp4>...");
        return std::process::ExitCode::from(2);
    };
    match soak::Soak::over(clips, seed) {
        Ok(soak) => std::process::ExitCode::from(u8::from(soak.run(seconds) > 0)),
        Err(error) => {
            println!("{error}");
            std::process::ExitCode::from(1)
        }
    }
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod soak {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use glint_player::win::Engine;
    use glint_ui::gpu::{Gpu, Renderer};

    /// How long a picture may take before it counts as never coming.
    const PATIENCE: Duration = Duration::from_secs(4);
    /// Between two of the window's frames.
    const TURN: Duration = Duration::from_millis(4);
    /// Times in a file are rounded.
    const NEAR: Duration = Duration::from_millis(1);
    /// How far a clip opened playing goes on while its first picture is decoded.
    const FIRST: Duration = Duration::from_millis(500);
    const SPEEDS: [f32; 6] = [0.25, 0.5, 1.0, 1.0, 2.0, 4.0];

    struct Clip {
        path: PathBuf,
        /// When each picture shows.
        times: Vec<Duration>,
        length: Duration,
        tracks: usize,
    }

    impl Clip {
        fn read(path: &str) -> Result<Self, String> {
            let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
            let file = glint_mux::mp4::read(&data).map_err(|e| format!("{path}: {e}"))?;
            let scale = f64::from(file.track.timescale.max(1));
            let mut ticks = 0;
            let mut times = Vec::new();
            for sample in &file.samples {
                times.push(Duration::from_secs_f64(ticks as f64 / scale));
                ticks += u64::from(sample.duration);
            }
            Ok(Self {
                path: path.into(),
                times,
                length: Duration::from_secs_f64(ticks as f64 / scale),
                tracks: file.audio.len(),
            })
        }

        /// The picture that shows at `at`.
        fn covering(&self, at: Duration) -> Duration {
            let after = self.times.partition_point(|t| *t <= at);
            self.times[after.saturating_sub(1)]
        }
    }

    /// A clip open in the player.
    struct Playing {
        clip: usize,
        engine: Engine,
        /// Its pictures are open, and one was asked for.
        shown: bool,
        /// Its first picture came.
        begun: bool,
    }

    pub(crate) struct Soak {
        clips: Vec<Clip>,
        gpu: Gpu,
        renderer: Renderer,
        x: u64,
        key: u64,
        wrong: usize,
        /// How long each kind of call held the caller, and each wait for a picture, ms.
        held: BTreeMap<&'static str, Vec<f64>>,
    }

    impl Soak {
        pub(crate) fn over(clips: &[String], seed: u64) -> Result<Self, String> {
            let clips: Vec<Clip> = clips
                .iter()
                .map(|c| Clip::read(c))
                .collect::<Result<_, _>>()?;
            if clips.is_empty() {
                return Err("no clips".into());
            }
            let gpu = Gpu::new(Gpu::instance(), None).map_err(|e| format!("no GPU: {e}"))?;
            println!("{}", gpu.describe());
            let renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8UnormSrgb);
            Ok(Self {
                clips,
                gpu,
                renderer,
                x: seed ^ 0x2545_F491_4F6C_DD1D,
                key: 0,
                wrong: 0,
                held: BTreeMap::new(),
            })
        }

        /// Goes on for `seconds`; how much went wrong.
        pub(crate) fn run(mut self, seconds: u64) -> usize {
            let start = Instant::now();
            let mut rounds = 0;
            while start.elapsed().as_secs() < seconds {
                rounds += 1;
                self.round();
                if rounds % 25 == 0 {
                    println!("round {rounds}, {} s", start.elapsed().as_secs());
                }
            }
            for (what, ms) in &mut self.held {
                ms.sort_by(f64::total_cmp);
                let at = |p: f64| ms[((ms.len() - 1) as f64 * p) as usize];
                println!(
                    "{what:12} {:7} times: median {:.3} ms, 99 % {:.3} ms, most {:.3} ms",
                    ms.len(),
                    at(0.5),
                    at(0.99),
                    at(1.0)
                );
            }
            println!("{rounds} rounds, {} wrong", self.wrong);
            self.wrong
        }

        /// One clip opened, used and closed.
        fn round(&mut self) {
            let Some(mut playing) = self.open() else {
                return;
            };
            // One in six is closed before it shows anything.
            if self.pick(6) > 0 {
                let at = self.somewhere(playing.clip);
                self.settle(&mut playing, at, "open to picture");
                for _ in 0..=self.pick(6) {
                    match self.pick(6) {
                        0 | 1 => self.seek(&mut playing),
                        2 => self.scrub(&mut playing),
                        3 => self.dissolve(&mut playing),
                        4 => self.play_out(&mut playing),
                        _ => self.play(&mut playing),
                    }
                }
            }
            self.close(playing);
        }

        fn open(&mut self) -> Option<Playing> {
            let clip = self.pick(self.clips.len() as u64) as usize;
            self.key += 1_000_000;
            let from = Instant::now();
            let silent = vec![0.0; self.clips[clip].tracks];
            let opened = Engine::open(&self.clips[clip].path, &self.gpu, self.key, silent);
            self.note("open", from);
            match opened {
                Ok(engine) => Some(Playing {
                    clip,
                    engine,
                    shown: false,
                    begun: false,
                }),
                Err(error) => {
                    self.complain(clip, &format!("cannot open: {error}"));
                    None
                }
            }
        }

        fn close(&mut self, playing: Playing) {
            let from = Instant::now();
            playing.engine.close();
            self.note("close", from);
        }

        /// A frame of the window at `at`.
        fn turn(&mut self, playing: &mut Playing, at: Duration) {
            let from = Instant::now();
            let _ = playing.engine.frame(&self.gpu, &mut self.renderer, at);
            let first = playing.engine.ready() && !playing.shown;
            playing.shown |= first;
            self.note(if first { "first frame" } else { "frame" }, from);
            if !playing.begun
                && let Some(got) = playing.engine.handed()
            {
                playing.begun = true;
                let wanted = self.clips[playing.clip].covering(at);
                if got.abs_diff(wanted) > FIRST {
                    let said = format!("opened at {at:?}: {got:?} comes first, not {wanted:?}");
                    self.complain(playing.clip, &said);
                }
            }
        }

        fn sync(&mut self, playing: &mut Playing, at: Duration, speed: Option<f32>) {
            let from = Instant::now();
            playing
                .engine
                .sync(at, speed.is_some(), speed.unwrap_or(1.0), 1.0);
            self.note("sync", from);
        }

        /// Still at `at`, the picture that shows then comes, and the window may rest.
        fn settle(&mut self, playing: &mut Playing, at: Duration, what: &'static str) {
            // One a millisecond off shows already: its time is rounded.
            let clip = &self.clips[playing.clip];
            let wanted = [clip.covering(at), clip.covering(at + NEAR)];
            let from = Instant::now();
            self.sync(playing, at, None);
            loop {
                self.turn(playing, at);
                let right = playing
                    .engine
                    .handed()
                    .is_some_and(|got| wanted.iter().any(|w| got.abs_diff(*w) <= NEAR));
                if right && !playing.engine.settling() {
                    self.note(what, from);
                    return;
                }
                if from.elapsed() > PATIENCE {
                    let got = playing.engine.handed();
                    let settling = playing.engine.settling();
                    let said = format!("{what} at {at:?}: {got:?}, not {wanted:?} ({settling})");
                    self.complain(playing.clip, &said);
                    return;
                }
                std::thread::sleep(Duration::from_micros(500));
            }
        }

        /// Somewhere in the clip.
        fn somewhere(&mut self, clip: usize) -> Duration {
            let length = self.clips[clip].length;
            length.mul_f64(self.pick(100_000) as f64 / 100_000.0)
        }

        fn seek(&mut self, playing: &mut Playing) {
            let to = self.somewhere(playing.clip);
            self.settle(playing, to, "seek");
        }

        /// A drag along the ruler: many places, none waited for but the last.
        fn scrub(&mut self, playing: &mut Playing) {
            let mut at = self.somewhere(playing.clip);
            for _ in 0..5 + self.pick(60) {
                let step = Duration::from_millis(self.pick(400));
                at = if self.pick(2) == 0 {
                    at.saturating_sub(step)
                } else {
                    (at + step).min(self.clips[playing.clip].length)
                };
                self.sync(playing, at, None);
                self.turn(playing, at);
                std::thread::sleep(TURN);
            }
            self.settle(playing, at, "drag's end");
        }

        fn play(&mut self, playing: &mut Playing) {
            let at = self.somewhere(playing.clip);
            let speed = SPEEDS[self.pick(SPEEDS.len() as u64) as usize];
            let long = Duration::from_millis(200 + self.pick(1500));
            let at = self.run_on(playing, at, speed, long);
            self.settle(playing, at, "pause");
        }

        fn play_out(&mut self, playing: &mut Playing) {
            let at = self.clips[playing.clip]
                .length
                .saturating_sub(Duration::from_millis(600));
            let at = self.run_on(playing, at, 1.0, Duration::from_millis(1200));
            self.settle(playing, at, "end");
        }

        /// Plays from `at` for `long` or to the end; where that is. Its pictures only go
        /// forward, and keep up.
        fn run_on(
            &mut self,
            playing: &mut Playing,
            at: Duration,
            speed: f32,
            long: Duration,
        ) -> Duration {
            let length = self.clips[playing.clip].length;
            let from = Instant::now();
            let mut last: Option<Duration> = None;
            self.sync(playing, at, Some(speed));
            loop {
                let now = at + from.elapsed().mul_f32(speed);
                if now >= length || from.elapsed() >= long {
                    // Half a second in, it has caught up with any seek.
                    let late = last.is_none_or(|got| {
                        now.min(length).saturating_sub(got)
                            > Duration::from_millis(300).mul_f32(speed.max(1.0))
                    });
                    if late && from.elapsed() > Duration::from_millis(500) {
                        let said = format!("at {speed}x from {at:?}: {last:?} shows at {now:?}");
                        self.complain(playing.clip, &said);
                    }
                    return now.min(length);
                }
                self.turn(playing, now);
                let got = playing.engine.handed();
                if let (Some(before), Some(got)) = (last, got)
                    && got < before
                {
                    let said = format!("at {speed}x: back from {before:?} to {got:?}");
                    self.complain(playing.clip, &said);
                }
                last = got.or(last);
                std::thread::sleep(TURN);
            }
        }

        /// Another clip plays beside it for a while.
        fn dissolve(&mut self, playing: &mut Playing) {
            let Some(mut other) = self.open() else {
                return;
            };
            let (a, b) = (self.somewhere(playing.clip), self.somewhere(other.clip));
            self.sync(playing, a, Some(1.0));
            self.sync(&mut other, b, Some(1.0));
            let from = Instant::now();
            while from.elapsed() < Duration::from_millis(700) {
                let now = from.elapsed();
                for (one, at) in [(&mut *playing, a), (&mut other, b)] {
                    let end = self.clips[one.clip].length;
                    self.turn(one, (at + now).min(end));
                }
                std::thread::sleep(TURN);
            }
            playing.engine.pause();
            self.settle(&mut other, b, "second clip");
            self.settle(playing, a, "first clip");
            self.close(other);
        }

        /// A number under `n`.
        fn pick(&mut self, n: u64) -> u64 {
            self.x = self
                .x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.x >> 33) % n.max(1)
        }

        fn note(&mut self, what: &'static str, from: Instant) {
            let ms = from.elapsed().as_secs_f64() * 1000.0;
            self.held.entry(what).or_default().push(ms);
        }

        fn complain(&mut self, clip: usize, what: &str) {
            self.wrong += 1;
            println!("WRONG {}: {what}", self.clips[clip].path.display());
        }
    }
}
