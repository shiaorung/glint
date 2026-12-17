//! The motion lab and the glass demo, in one
//! debug window. Text lives only in the title bar: this is a developer tool.
//!
//! Keys:
//! - Left / Right: previous / next motion (the first entry is the glass demo).
//! - Space: replay. L: loop. S: speed 1, 0.5, 0.25, 0.1. P: pause.
//! - , and . while paused: step one 60 Hz frame back / forward.
//! - R: reduced-motion variant. A: A/B split (B = `design/tokens.b.toml`).
//! - Tab / Shift+Tab: pick a token; + / -: change it (written back to tokens.toml).
//! - E: export the current motion's filmstrip to `out/lab/`.
//! - Demo: click moves the panel (interrupt it mid-flight), hold to press, G glints.
//! - Esc: quit.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glint_core::clock::{Clock, SystemClock, Timestamp};
use glint_core::fsx::atomic_write;
use glint_core::tokens::{SpringName, Theme, TokenWatcher, Tokens};
use glint_ui::gpu::{FrameInput, Gpu, Renderer, Solid, Viewport};
use glint_ui::motion::{Glint, GlintKind, Rest, Scheduler, Spring};
use glint_ui::motions::{self, NamedMotion};
use glint_ui::scene::{Item, Rect, Scene, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

use crate::bench::{Bench, BenchReport};
use crate::params::{PARAMS, write_param};

const SPEEDS: [f64; 4] = [1.0, 0.5, 0.25, 0.1];
const GRAPH_FRAMES: usize = 240;

/// How the lab was started.
#[derive(Clone, Copy)]
pub(crate) enum Start {
    /// Interactive.
    Lab,
    /// Replays the demo and each signature motion once in a window, then exits,
    /// reporting frame pacing per motion.
    Autoplay,
    /// Measure the demo for this long at the display's refresh rate, then exit.
    Bench(Duration),
}

pub(crate) fn run(
    tokens: Tokens,
    start: Start,
) -> Result<(Option<BenchReport>, Vec<String>), String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut lab = Lab::new(tokens, start);
    event_loop.run_app(&mut lab).map_err(|e| e.to_string())?;
    if let Some(error) = lab.error.take() {
        return Err(error);
    }
    let autoplay = lab.autoplay.take().map(|a| a.report).unwrap_or_default();
    Ok((lab.bench.and_then(|b| b.report), autoplay))
}

struct Gfx {
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
}

/// The glass demo: a glass panel on springs, interruptible by the pointer.
struct Demo {
    x: Spring,
    y: Spring,
    press: Spring,
    glint: Glint,
    next_auto: Timestamp,
    auto_flip: bool,
}

struct Lab {
    tokens: Tokens,
    tokens_b: Option<Tokens>,
    watcher: TokenWatcher,
    clock: SystemClock,
    scheduler: Scheduler,
    motions: Vec<Box<dyn NamedMotion>>,
    /// 0 is the demo; `n` is `motions[n - 1]`.
    mode: usize,
    looping: bool,
    speed: usize,
    split: bool,
    param: usize,
    status: String,
    demo: Demo,
    cursor: (f64, f64),
    /// The pointer as a light on the demo's glass.
    hand: glint_ui::hand::Hand,
    intervals: VecDeque<f64>,
    last_frame: Option<Timestamp>,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    bench: Option<Bench>,
    autoplay: Option<Autoplay>,
    shift: bool,
    error: Option<String>,
}

/// Plays a list of modes in order, each for its own length.
struct Autoplay {
    order: Vec<usize>,
    index: usize,
    started: Option<Timestamp>,
    intervals: Vec<f64>,
    report: Vec<String>,
}

impl Lab {
    fn new(tokens: Tokens, start: Start) -> Self {
        let watcher = TokenWatcher::new(Tokens::source_path(), Duration::from_millis(250));
        let demo = Demo::new(&tokens);
        let bench = match start {
            Start::Lab | Start::Autoplay => None,
            Start::Bench(duration) => Some(Bench::new(duration)),
        };
        let motions = motions::all();
        let autoplay = matches!(start, Start::Autoplay).then(|| {
            let signature = [
                "catch-the-moment",
                "catch-the-moment-failed",
                "catch-the-moment-short",
                "catch-the-moment-reduced",
                "card-to-player",
                "card-to-player-keyboard",
                "glint-pass",
            ];
            let mut order = vec![0];
            for name in signature {
                if let Some(i) = motions.iter().position(|m| m.name() == name) {
                    order.push(i + 1);
                }
            }
            Autoplay {
                order,
                index: 0,
                started: None,
                intervals: Vec::new(),
                report: Vec::new(),
            }
        });
        Self {
            tokens_b: load_b(),
            tokens,
            watcher,
            clock: SystemClock::new(),
            scheduler: Scheduler::new(),
            motions,
            mode: 0,
            looping: true,
            speed: 0,
            split: false,
            param: 0,
            status: String::new(),
            demo,
            cursor: (0.0, 0.0),
            hand: glint_ui::hand::Hand::default(),
            intervals: VecDeque::with_capacity(GRAPH_FRAMES),
            last_frame: None,
            window: None,
            gfx: None,
            bench,
            autoplay,
            shift: false,
            error: None,
        }
    }

    /// Advances autoplay; returns false when every entry has played.
    fn autoplay_step(&mut self, now: Timestamp) -> bool {
        let Some(mut auto) = self.autoplay.take() else {
            return true;
        };
        let Some(&mode) = auto.order.get(auto.index) else {
            self.autoplay = Some(auto);
            return false;
        };
        if auto.started.is_none() {
            auto.started = Some(now);
            self.select(mode);
        }
        let length = match self.motion() {
            Some(m) => m.length(&self.tokens) + self.tokens.beats(0.5),
            None => Duration::from_secs(3),
        };
        let elapsed = auto
            .started
            .map_or(Duration::ZERO, |s| now.saturating_since(s));
        if elapsed >= length {
            let mut v = std::mem::take(&mut auto.intervals);
            v.sort_by(f64::total_cmp);
            let p = |q: f64| {
                v.get(((q / 100.0) * (v.len().max(1) - 1) as f64).round() as usize)
                    .copied()
                    .unwrap_or(f64::NAN)
            };
            auto.report.push(format!(
                "{:<26} {:>5} frames in {:>6.0} ms  interval p50 {:.3} ms p99 {:.3} ms",
                self.name(),
                v.len(),
                elapsed.as_secs_f64() * 1000.0,
                p(50.0),
                p(99.0)
            ));
            auto.index += 1;
            auto.started = None;
        }
        self.autoplay = Some(auto);
        true
    }

    fn motion(&self) -> Option<&dyn NamedMotion> {
        self.mode
            .checked_sub(1)
            .and_then(|i| self.motions.get(i))
            .map(|m| m.as_ref())
    }

    fn name(&self) -> &'static str {
        self.motion().map_or("glass-demo", |m| m.name())
    }

    fn replay(&mut self) {
        self.scheduler.rewind();
        self.demo = Demo::new(&self.tokens);
    }

    fn select(&mut self, mode: usize) {
        self.mode = mode % (self.motions.len() + 1);
        self.replay();
    }

    /// Swaps between a motion and its `-reduced` counterpart.
    fn toggle_reduced(&mut self) {
        let name = self.name();
        let other = name
            .strip_suffix("-reduced")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{name}-reduced"));
        if let Some(i) = self.motions.iter().position(|m| m.name() == other) {
            self.select(i + 1);
        } else {
            self.status = format!("{name} has no reduced variant here");
        }
    }

    fn title(&self) -> String {
        let speed = SPEEDS[self.speed];
        let (path, _) = PARAMS[self.param];
        let value = crate::params::read(&self.tokens, path).map_or("?".into(), |v| format!("{v}"));
        format!(
            "glint-lab · {} · {}x{}{} · t={:.0} ms · {} = {} {}",
            self.name(),
            speed,
            if self.scheduler.is_paused() {
                " paused"
            } else {
                ""
            },
            if self.looping { " loop" } else { "" },
            self.scheduler.now().as_secs_f64() * 1000.0,
            path,
            value,
            if self.status.is_empty() {
                String::new()
            } else {
                format!("· {}", self.status)
            },
        )
    }

    fn key(&mut self, event_loop: &ActiveEventLoop, key: &Key) {
        match key {
            Key::Named(NamedKey::Escape) => event_loop.exit(),
            Key::Named(NamedKey::ArrowRight) => self.select(self.mode + 1),
            Key::Named(NamedKey::ArrowLeft) => self.select(self.mode + self.motions.len()),
            Key::Named(NamedKey::Space) => self.replay(),
            Key::Named(NamedKey::Tab) => {
                self.param = if self.shift {
                    (self.param + PARAMS.len() - 1) % PARAMS.len()
                } else {
                    (self.param + 1) % PARAMS.len()
                };
            }
            Key::Character(c) => match c.as_str() {
                "l" => self.looping = !self.looping,
                "s" => {
                    self.speed = (self.speed + 1) % SPEEDS.len();
                    self.scheduler.set_speed(SPEEDS[self.speed]);
                }
                "p" => self.scheduler.set_paused(!self.scheduler.is_paused()),
                "." if self.scheduler.is_paused() => {
                    self.scheduler.step(Duration::from_nanos(16_666_667), true);
                }
                "," if self.scheduler.is_paused() => {
                    self.scheduler.step(Duration::from_nanos(16_666_667), false);
                }
                "r" => self.toggle_reduced(),
                "a" => {
                    self.split = !self.split;
                    self.tokens_b = load_b();
                }
                "e" => self.export(),
                "g" => {
                    let now = self.scheduler.now();
                    self.demo.glint.trigger(now, GlintKind::Full, false);
                }
                "=" | "+" => self.adjust(1.0),
                "-" | "_" => self.adjust(-1.0),
                _ => {}
            },
            Key::Named(_) | Key::Unidentified(_) | Key::Dead(_) => {}
        }
    }

    /// Changes the selected token and writes it back to `design/tokens.toml`.
    fn adjust(&mut self, direction: f64) {
        let (path, step) = PARAMS[self.param];
        self.status = match write_param(&Tokens::source_path(), path, step * direction) {
            Ok(tokens) => {
                self.tokens = tokens;
                "saved".into()
            }
            Err(error) => error,
        };
    }

    fn export(&mut self) {
        let Some(motion) = self.motion() else {
            self.status = "the demo has no filmstrip".into();
            return;
        };
        let name = motion.name();
        let dir = PathBuf::from("out/lab");
        self.status = match glint_ui::sheet::render(motion, &self.tokens) {
            Ok(sheet) => {
                let _ = std::fs::create_dir_all(&dir);
                let png = atomic_write(&dir.join(format!("{name}.png")), &sheet.png);
                let json = atomic_write(&dir.join(format!("{name}.json")), sheet.json.as_bytes());
                match (png, json) {
                    (Ok(()), Ok(())) => format!("exported out/lab/{name}.png"),
                    _ => "export failed".into(),
                }
            }
            Err(error) => error.to_string(),
        };
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one frame of the lab: its timing, scene, overlays and present"
    )]
    fn frame(&mut self) {
        if self.autoplay.is_some() && !self.autoplay_step(self.clock.now()) {
            return;
        }
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let texture = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => return,
        };
        let started = self.clock.now();
        if let Some(last) = self.last_frame {
            let interval = started.saturating_since(last).as_secs_f64() * 1000.0;
            if self.intervals.len() == GRAPH_FRAMES {
                self.intervals.pop_front();
            }
            self.intervals.push_back(interval);
            if let Some(bench) = self.bench.as_mut() {
                bench.interval(started, interval);
            }
            // Same point as the bench: from one acquired frame to the next.
            if let Some(auto) = self.autoplay.as_mut() {
                auto.intervals.push(interval);
            }
        }
        self.last_frame = Some(started);

        // Hot reload: the watcher only reads the disk once per 250 ms.
        if let Some(result) = self.watcher.poll(started) {
            match result {
                Ok(tokens) => {
                    self.tokens = tokens;
                    self.status = "tokens reloaded".into();
                }
                Err(error) => self.status = format!("rejected: {error}"),
            }
        }

        let tick = self.scheduler.frame(&self.clock);
        let now = tick.now;
        let (w, h) = (gfx.config.width as f32, gfx.config.height as f32);
        let scale = window.scale_factor() as f32;
        let mut scenes = Vec::new();
        match self.mode.checked_sub(1).and_then(|i| self.motions.get(i)) {
            None => {
                let auto = self.bench.is_some();
                let mut scene = self
                    .demo
                    .scene(&self.tokens, now, (w / scale, h / scale), auto);
                scene.pointer = self.hand.light(self.cursor, now, &self.tokens);
                scenes.push((
                    scene,
                    Viewport {
                        x: 0.0,
                        y: 0.0,
                        scale,
                    },
                ));
            }
            Some(motion) => {
                let length = motion.length(&self.tokens);
                let t = Duration::from_nanos(now.as_nanos());
                if self.looping && t > length + self.tokens.beats(1.0) {
                    self.scheduler.rewind();
                }
                let t = Duration::from_nanos(self.scheduler.now().as_nanos()).min(length);
                let margin = 24.0 * scale;
                if self.split {
                    let half = (w - margin * 3.0) / 2.0;
                    let b = self.tokens_b.as_ref().unwrap_or(&self.tokens);
                    scenes.push((
                        motion.scene(&self.tokens, t),
                        Viewport::fit(motion.stage(), margin, margin, half, h - margin * 2.0),
                    ));
                    scenes.push((
                        motion.scene(b, t),
                        Viewport::fit(
                            motion.stage(),
                            margin * 2.0 + half,
                            margin,
                            half,
                            h - margin * 2.0,
                        ),
                    ));
                } else {
                    scenes.push((
                        motion.scene(&self.tokens, t),
                        Viewport::fit(
                            motion.stage(),
                            margin,
                            margin,
                            w - margin * 2.0,
                            h - margin * 2.0,
                        ),
                    ));
                }
            }
        }

        let overlay = graph(&self.intervals, &self.tokens, scale, h, refresh_ms(window));
        let input = FrameInput {
            scenes: &scenes,
            stand_ins: true,
            overlay: &overlay,
            sky: glint_ui::sky::Sky {
                time: now.as_secs_f64(),
                ..glint_ui::sky::Sky::default()
            },
            scale,
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        gfx.renderer.render(
            &gfx.gpu,
            &view,
            (gfx.config.width, gfx.config.height),
            &self.tokens,
            Theme::Dark,
            &input,
            None,
        );
        window.pre_present_notify();
        gfx.gpu.queue.present(texture);
        let cpu = self.clock.now().saturating_since(started).as_secs_f64() * 1000.0;
        if let Some(bench) = self.bench.as_mut() {
            bench.cpu(cpu);
            if let Some(timer) = gfx.renderer.timer.as_mut() {
                for sample in timer.samples.drain(..) {
                    bench.gpu(sample);
                }
            }
        } else if let Some(timer) = gfx.renderer.timer.as_mut() {
            timer.samples.clear();
        }
        if self.bench.is_none() {
            window.set_title(&self.title());
        }
    }
}

impl ApplicationHandler for Lab {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attributes = Window::default_attributes()
            .with_title("glint-lab")
            .with_inner_size(LogicalSize::new(1280.0, 800.0));
        if self.bench.is_some() {
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                self.error = Some(error.to_string());
                event_loop.exit();
                return;
            }
        };
        match open_gfx(&window) {
            Ok(gfx) => {
                if let Some(bench) = self.bench.as_mut() {
                    let blur =
                        self.tokens.glass.surface.card.blur as f32 * window.scale_factor() as f32;
                    bench.describe(
                        gfx.gpu.describe(),
                        (gfx.config.width, gfx.config.height),
                        format!("{:?} {:?}", gfx.config.format, gfx.config.present_mode),
                        Renderer::levels_for(blur),
                        &window,
                    );
                }
                self.gfx = Some(gfx);
            }
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
    }

    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "the lab answers a handful of the window's many events"
    )]
    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = self.gfx.as_mut()
                    && size.width > 0
                    && size.height > 0
                {
                    gfx.config.width = size.width;
                    gfx.config.height = size.height;
                    gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.shift = m.state().shift_key(),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => self.key(event_loop, &logical_key),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                let PhysicalPosition { x, y } = position;
                self.cursor = (x / scale, y / scale);
                self.hand.enter(self.scheduler.now(), &self.tokens);
            }
            WindowEvent::CursorLeft { .. } => {
                self.hand.leave(self.scheduler.now(), &self.tokens);
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if self.mode == 0 => {
                let now = self.scheduler.now();
                self.demo.pointer(
                    &self.tokens,
                    now,
                    self.cursor,
                    state == ElementState::Pressed,
                );
            }
            WindowEvent::RedrawRequested => {
                self.frame();
                if let Some(auto) = &self.autoplay
                    && auto.index >= auto.order.len()
                {
                    event_loop.exit();
                }
                if self.bench.as_ref().is_some_and(Bench::done) {
                    if let Some(bench) = self.bench.as_mut() {
                        bench.finish();
                    }
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // A debug tool draws continuously while time moves; paused, it waits.
        if self.scheduler.is_paused() {
            event_loop.set_control_flow(ControlFlow::Wait);
        } else {
            event_loop.set_control_flow(ControlFlow::Poll);
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

fn open_gfx(window: &Arc<Window>) -> Result<Gfx, String> {
    let instance = Gpu::instance();
    let surface = instance
        .create_surface(window.clone())
        .map_err(|e| e.to_string())?;
    let gpu = Gpu::new(instance, Some(&surface)).map_err(|e| e.to_string())?;
    let size = window.inner_size();
    let mut config = surface
        .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
        .ok_or("the window surface is not supported by this GPU")?;
    let caps = surface.get_capabilities(&gpu.adapter);
    if let Some(format) = caps
        .formats
        .iter()
        .copied()
        .find(wgpu::TextureFormat::is_srgb)
    {
        config.format = format;
    }
    // Fifo: one frame per display refresh.
    config.present_mode = wgpu::PresentMode::Fifo;
    config.desired_maximum_frame_latency = 2;
    surface.configure(&gpu.device, &config);
    let renderer = Renderer::new(&gpu, config.format);
    Ok(Gfx {
        gpu,
        surface,
        config,
        renderer,
    })
}

fn load_b() -> Option<Tokens> {
    let path = Tokens::source_path().with_file_name("tokens.b.toml");
    path.exists().then(|| Tokens::load(&path).ok()).flatten()
}

pub(crate) fn refresh_ms(window: &Window) -> f64 {
    window
        .current_monitor()
        .and_then(|m| m.refresh_rate_millihertz())
        .map_or(1000.0 / 60.0, |mhz| 1_000_000.0 / f64::from(mhz))
}

/// Frame-time graph: one bar per frame, the refresh budget as a line. Bars over
/// 1.5x the budget (a missed refresh) take the accent color.
fn graph(
    intervals: &VecDeque<f64>,
    tokens: &Tokens,
    scale: f32,
    height: f32,
    budget: f64,
) -> Vec<Solid> {
    let [gr, gg, gb] = tokens.palette(Theme::Dark).glow.to_linear();
    let [ar, ag, ab] = tokens.accent(Theme::Dark).to_linear();
    let (x0, h) = (16.0 * scale, 48.0 * scale);
    let y0 = height - 16.0 * scale;
    let bar = 2.0 * scale;
    let mut out = vec![Solid {
        rect: [x0, y0 - h / 2.0, GRAPH_FRAMES as f32 * bar, scale],
        color: [1.0, 1.0, 1.0, 0.35],
    }];
    for (i, ms) in intervals.iter().enumerate() {
        let t = (ms / (budget * 2.0)).min(1.0) as f32;
        let missed = *ms > budget * 1.5;
        let color = if missed {
            [ar as f32, ag as f32, ab as f32, 0.9]
        } else {
            [gr as f32, gg as f32, gb as f32, 0.7]
        };
        out.push(Solid {
            rect: [x0 + i as f32 * bar, y0 - h * t, bar * 0.6, h * t],
            color,
        });
    }
    out
}

impl Demo {
    fn new(tokens: &Tokens) -> Self {
        let move_spring = tokens.spring(tokens.motion.panel.spring);
        Self {
            x: Spring::new(move_spring, Rest::PIXELS, 420.0),
            y: Spring::new(move_spring, Rest::PIXELS, 300.0),
            press: Spring::new(tokens.spring(SpringName::Snappy), Rest::UNIT, 1.0),
            glint: Glint::default(),
            next_auto: Timestamp::ZERO,
            auto_flip: false,
        }
    }

    /// Pointer input retargets the springs: the panel never jumps, and a click
    /// mid-flight bends the path instead of restarting it.
    fn pointer(&mut self, tokens: &Tokens, now: Timestamp, at: (f64, f64), down: bool) {
        if down {
            self.x.retarget(now, at.0);
            self.y.retarget(now, at.1);
            self.press.retarget(now, tokens.motion.panel.press_scale);
        } else {
            self.press.retarget(now, 1.0);
            self.glint.trigger(now, GlintKind::Selection, false);
        }
    }

    fn scene(&mut self, tokens: &Tokens, now: Timestamp, size: (f32, f32), auto: bool) -> Scene {
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        if auto && now >= self.next_auto {
            // Bench drive: retarget every 3/4 beat between two spots, glint each move.
            self.auto_flip = !self.auto_flip;
            let target = if self.auto_flip {
                (w * 0.68, h * 0.58)
            } else {
                (w * 0.32, h * 0.42)
            };
            self.x.retarget(now, target.0);
            self.y.retarget(now, target.1);
            self.glint.trigger(now, GlintKind::Full, false);
            self.next_auto = now + tokens.beats(0.75);
        }
        let panel = Rect::centered(
            self.x.value(now),
            self.y.value(now),
            w * 0.34,
            w * 0.34 * 9.0 / 16.0,
        );
        Scene {
            pointer: None,
            backdrop: Vec::new(),
            fades: Vec::new(),
            sky: glint_ui::sky::Sky::default(),
            width: w,
            height: h,
            items: vec![
                Item::Glass {
                    id: "chrome",
                    rect: Rect::new(24.0, 24.0, w - 48.0, 56.0),
                    radius: tokens.shape.radius_sm,
                    surface: Surface::Chrome,
                    opacity: 1.0,
                    scale: 1.0,
                    brightness: 1.0,
                    glint: None,
                },
                Item::Glass {
                    id: "panel",
                    rect: panel,
                    radius: tokens.shape.radius_lens,
                    surface: Surface::Card,
                    opacity: 1.0,
                    scale: self.press.value(now),
                    brightness: 1.0,
                    glint: self.glint.sample(tokens, now),
                },
            ],
        }
    }
}
