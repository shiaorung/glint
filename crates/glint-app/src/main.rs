//! The Glint window: Studio, Clips and System. A
//! client of the service over the pipe; closing it never stops clipping.
//!
//! This file is the imperative shell: the window, the GPU, input, the
//! line to the service, files and sound. Every decision is in `app` and `studio`,
//! and every pixel comes from `view`, all pure.
#![expect(
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    reason = "the window's shell predates the lean lints; it meets them as it is rewritten"
)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, PoisonError};
use std::time::Instant;

use glint_core::clock::{Clock, SystemClock};
use glint_core::ipc::{Request, Response};
use glint_core::tokens::{Theme, Tokens};
use glint_ui::gpu::{FrameInput, Gpu, Renderer, Viewport};
use glint_ui::scene::Picture;
use glint_ui::text::Fonts;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowId};

use glint_app::app::offer::Came;
use glint_app::app::{App, Cmd, Key, Mods, Msg, Tab, cue, letter, repeats};
use glint_app::closing::{self, Closing};
use glint_app::link::{self, Answering, Ask, News};
use glint_app::pacing::{Strips, Summary, variant};
use glint_app::present::{Beat, Next, Paced, Retries, after, on_its_way};
use glint_app::view::{self, Layout};
use glint_app::writer::{Change, Files, Told, Writer};
use glint_app::{cache, place, platform, settings, updating};

/// The app's cue player: play a cue by name, set the master volume.
struct Cues {
    play: Box<dyn Fn(&str)>,
    volume: Box<dyn Fn(f32)>,
}

/// Events from the app's own threads.
#[derive(Debug)]
enum UserEvent {
    News(News),
    Reference(String, Option<Picture>),
    Image(String, Option<Picture>),
    Thumb(String, Option<Picture>),
    Editor(Box<glint_app::editor::Loaded>),
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "the filmstrip is read on Windows")
    )]
    Film(std::path::PathBuf, u64, Picture, (f64, f64)),
    /// A moment of a clip for Clips' hover scrub.
    #[cfg_attr(not(windows), allow(dead_code, reason = "moments are read on Windows"))]
    Moment(String, u64, Picture),
    /// A message from one of the shell's threads: presets read, the webhook looked
    /// up, a copy or a send done, an update check answered.
    Share(Msg),
    /// The fonts for a family chosen, loaded.
    Fonts(String, Box<Fonts>),
    /// Windows' settings changed: what the app follows live is read again.
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "Windows' settings are heard on Windows")
    )]
    Settings,
    /// Another start of the app handed this one a place to show.
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "another start is heard on Windows")
    )]
    Show(glint_core::ipc::Show),
}

/// Shows `path` in Explorer, on a thread of its own.
#[cfg(windows)]
fn reveal(path: std::path::PathBuf) {
    let _ = std::thread::Builder::new()
        .name("glint-reveal".into())
        .spawn(move || {
            if let Err(error) = glint_share::win::reveal(&path) {
                tracing::warn!(%error, "not shown in Explorer");
            }
        });
}

#[cfg(not(windows))]
fn reveal(_path: std::path::PathBuf) {}

/// Whether a usable webhook address is stored.
#[cfg(windows)]
fn webhook_stored() -> bool {
    match glint_share::win::read_secret(glint_share::webhook::CREDENTIAL) {
        Ok(found) => found.is_some_and(|url| glint_share::webhook::discord(&url).is_some()),
        Err(error) => {
            tracing::warn!(%error, "webhook not read");
            false
        }
    }
}

/// How long nothing of a send may move before it is given up on. One that moves goes on,
/// however slow the line.
#[cfg(windows)]
const SEND_STILL: std::time::Duration = std::time::Duration::from_secs(60);

/// Posts the file at `path` to the stored webhook as one attachment.
#[cfg(windows)]
fn send_to_webhook(path: &std::path::Path) -> Result<(), String> {
    use glint_share::webhook;
    let stored = glint_share::win::read_secret(webhook::CREDENTIAL)
        .map_err(|e| e.to_string())?
        .ok_or("no webhook stored")?;
    let url = webhook::discord(&stored).ok_or("the stored webhook is not Discord's")?;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let form = usize::try_from(length)
        .map_err(|e| e.to_string())
        .and_then(|n| webhook::form(&name, &mut file, n).map_err(|e| e.to_string()))?;
    let headers = format!("Content-Type: {}\r\n", form.content_type);
    let (status, _) = glint_share::win::request("POST", &url, &headers, &form.body, SEND_STILL)
        .map_err(|e| e.to_string())?;
    tracing::info!(status, bytes = length, "sent to the webhook");
    if webhook::sent(status) {
        Ok(())
    } else {
        Err(glint_share::ShareError::Status(status).to_string())
    }
}

/// A render's trip to the webhook. How it went is told as this is dropped, so also where
/// its thread fails or never starts: a closed window's process stays until it is told.
#[cfg(windows)]
struct Upload {
    proxy: EventLoopProxy<UserEvent>,
    clip: glint_core::library::ClipId,
    path: std::path::PathBuf,
    sent: bool,
}

#[cfg(windows)]
impl Upload {
    fn run(mut self) {
        match send_to_webhook(&self.path) {
            Ok(()) => self.sent = true,
            Err(error) => tracing::warn!(%error, "not sent to the webhook"),
        }
    }
}

#[cfg(windows)]
impl Drop for Upload {
    fn drop(&mut self) {
        let _ = self.proxy.send_event(UserEvent::Share(Msg::Sent {
            clip: std::mem::take(&mut self.clip),
            path: std::mem::take(&mut self.path),
            sent: self.sent,
        }));
    }
}

/// This build's releases on GitHub, named when it is built
/// (`GLINT_RELEASES=owner/repo`). A build without one never asks.
const RELEASES: Option<&str> = option_env!("GLINT_RELEASES");

/// The wall clock, Unix seconds: the update check's once-a-day pace survives restarts.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The wall clock, ms since 1970 UTC.
fn unix_ms_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// What the last update check remembered, if it can be read.
fn read_update_state() -> Option<glint_core::update::State> {
    let bytes = std::fs::read(glint_core::paths::update_file()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Keeps what the update check remembers.
fn write_update_state(state: &glint_core::update::State) {
    let file = glint_core::paths::update_file();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_vec_pretty(state)
        && let Err(error) = glint_core::fsx::atomic_write(&file, &text)
    {
        tracing::warn!(%error, "update check not remembered");
    }
}

/// `presets.toml`, or the seed when it is missing or cannot be used.
fn read_presets(path: &std::path::Path) -> glint_core::presets::Presets {
    use glint_core::presets::Presets;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(%error, "presets.toml unreadable; the seed presets show");
            }
            return Presets::default();
        }
    };
    match glint_core::schema::load::<Presets>(&text) {
        Ok(loaded) => match loaded.value.problem() {
            None => loaded.value,
            Some(problem) => {
                tracing::warn!(%problem, "presets.toml not used; the seed presets show");
                Presets::default()
            }
        },
        Err(error) => {
            tracing::warn!(%error, "presets.toml not used; the seed presets show");
            Presets::default()
        }
    }
}

/// The edit list at `path`. A scanner or a sync tool may hold the file for a moment,
/// or its drive wake: it is read again for up to a second, so the edits are not taken
/// for unreadable.
fn read_edits(path: &std::path::Path) -> Result<Option<glint_core::edits::EditList>, String> {
    let mut tries = 10;
    loop {
        let read = std::fs::read_to_string(path);
        let held = read.as_ref().is_err_and(|e| {
            !glint_core::fsx::not_there(e) && e.kind() != std::io::ErrorKind::InvalidData
        });
        if !held || tries == 0 {
            return glint_app::editor::saved_edits(read).inspect_err(
                |error| tracing::warn!(%error, "the saved edits cannot be read; they stay as they are"),
            );
        }
        tries -= 1;
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// What is beside a clip for its editor: the edit list saved
/// last time, the waveform peaks, the webcam file's picture size, and what the clip
/// itself says where its sidecar gives no length. Each is only read; peaks or a size
/// missing or unreadable are `None`.
fn read_editor(id: String, video: &std::path::Path) -> glint_app::editor::Loaded {
    use glint_core::library::{Entry, Stamp};
    use glint_core::schema::load;
    let paths = glint_core::layout::ClipPaths::for_video(video);
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let edits = read_edits(&video.with_file_name(glint_core::edits::file_name(&stem)));
    let peaks = std::fs::read(&paths.peaks)
        .ok()
        .and_then(|bytes| glint_core::peaks::decode(&bytes).ok());
    let side = std::fs::read_to_string(&paths.sidecar)
        .ok()
        .and_then(|text| load::<glint_core::sidecar::Sidecar>(&text).ok())
        .map(|l| l.value)
        .unwrap_or_default();
    let webcam = side
        .webcam
        .as_ref()
        .map(|w| (w.width, w.height))
        .filter(|_| paths.webcam.exists());
    let measured = Some(side)
        .filter(|side| side.duration_ms == 0)
        .and_then(|side| {
            let mut clip = std::fs::File::open(video).ok()?;
            glint_editor::output::measure(&mut clip, side)
        })
        .map(|side| Entry::from_sidecar(&id, &side, Stamp::default()));
    glint_app::editor::Loaded {
        id,
        edits,
        peaks,
        webcam,
        measured,
    }
}

/// A picture key for a library thumbnail, from its path: the same path always
/// gets the same key, so the renderer uploads it once.
fn thumb_key(path: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    0x7B00_0000_0000_0000 | (hasher.finish() >> 8)
}

/// Today and yesterday as the library names days.
fn dates() -> (String, String) {
    let now = platform::local_now();
    (now.date(), now.minus_seconds(86_400).date())
}

struct Gfx {
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
}

struct Shell {
    app: App,
    tokens: Tokens,
    fonts: Fonts,
    clock: SystemClock,
    window: Option<Arc<Window>>,
    /// Where the window is, or was before it was maximized: it opens there again.
    left: Option<place::Left>,
    gfx: Option<Gfx>,
    layout: Layout,
    asks: Sender<Ask>,
    proxy: EventLoopProxy<UserEvent>,
    /// The moments still read, oldest first, each with the flag that keeps it
    /// going: those Clips no longer keeps stop.
    #[cfg(windows)]
    moments: std::collections::VecDeque<Arc<AtomicBool>>,
    /// The film read last: the next stops it.
    #[cfg(windows)]
    film: Option<Arc<AtomicBool>>,
    /// The strips of pictures begun so far, and those whose reading ended.
    strips: Arc<Strips>,
    cues: Option<Cues>,
    mods: ModifiersState,
    /// What the line asks the service for.
    wishes: glint_app::app::Wishes,
    /// Whether updates are looked for, as last set.
    update_check: bool,
    /// Frame intervals while animating, with where the slowest frame's time went.
    pacing: glint_app::pacing::Pacing,
    /// When the last frame was presented; the same, while animating; and how
    /// long its draw ran on after.
    presented: Option<Instant>,
    animated: Option<Instant>,
    tail: f64,
    /// The open clip's decoders and sound.
    #[cfg(windows)]
    player: Option<glint_player::win::Engine>,
    /// The second decoder for a dissolve's crossing piece, opened on
    /// first use, and the files and track count it opens.
    #[cfg(windows)]
    other: Option<glint_player::win::Engine>,
    #[cfg(windows)]
    playing_files: Option<(std::path::PathBuf, std::path::PathBuf, usize)>,
    /// Clips opened so far: each gets its own picture keys.
    opened: u64,
    /// When the process started, for the first frame's log.
    started: Instant,
    /// The GPU being opened meanwhile.
    early: Option<Early>,
    /// Whether the presents wait for the display.
    paced: Paced,
    /// Once the GPU went: the pace it is opened again at, and the next try.
    retries: Retries,
    reopen_tick: Option<Instant>,
    /// While connected: whether the service still answers, and the next second of it.
    answering: Answering,
    /// The window was closed: its process stays for the last edits and sends.
    closing: Closing,
    answer_tick: Option<Instant>,
    /// Whether the update being brought is still wanted.
    update_wanted: Arc<AtomicBool>,
    /// The system fonts being loaded meanwhile.
    fonts_early: Option<std::thread::JoinHandle<Fonts>>,
    /// The font chosen: loaded, or being loaded.
    font: String,
    /// The first frame's scene and layout, built while the GPU was opening.
    prebuilt: Option<(glint_ui::scene::Scene, Layout)>,
    /// The pointer's shape as last set.
    shape: glint_app::pointer::Shape,
    /// What was changed, to the one thread that writes it.
    writer: Writer,
    /// The first frame was presented.
    painted: bool,
    /// The scene last presented, while it still stands on screen: a redraw that
    /// builds the same scene presents nothing (a status that changed nothing, four
    /// times a second). `None` once the window must be painted whatever it shows:
    /// resized, rescaled, rethemed, its surface lost, new fonts, back from
    /// minimized.
    shown: Option<glint_ui::scene::Scene>,
    /// While minimized and something moves: when to run the next step (nothing is
    /// drawn then).
    hidden_tick: Option<Instant>,
    /// When a slideshow on the canvas next changes.
    slide_tick: Option<Instant>,
    /// While only the sky or Studio's meters move: when to draw their next frame, at
    /// their own rate rather than the display's, and the beat it keeps.
    quiet_tick: Option<Instant>,
    beat: Beat,
    /// Where the pointer moved since the app last heard: heard once a frame.
    moves: glint_app::pointer::Moves,
    /// When the pointer's frame is due, while one was drawn too lately to draw
    /// another yet; or the next look for the picture of a seek on its way.
    pointer_tick: Option<Instant>,
    /// When the last frame was drawn or found standing: a pointer's frame comes no
    /// sooner than `interval` after it.
    drawn: Option<Instant>,
    /// The display's frame interval, as of the last frame presented.
    interval: std::time::Duration,
}

const SECOND: std::time::Duration = std::time::Duration::from_secs(1);

/// A span in milliseconds.
fn ms(span: std::time::Duration) -> f64 {
    span.as_secs_f64() * 1000.0
}

/// A run of frames in the log, and its slowest frame's parts when that one
/// missed a refresh.
fn log_pacing(run: &Summary, refresh_hz: Option<f64>) {
    let display_ms = refresh_hz.map_or(0.0, |hz| 1000.0 / hz);
    tracing::info!(
        frames = run.frames,
        refresh_hz = refresh_hz.unwrap_or(0.0),
        display_ms,
        mean_ms = run.mean_ms,
        p50_ms = run.p50_ms,
        p99_ms = run.p99_ms,
        max_ms = run.max_ms,
        gpu_p99_ms = run.gpu_p99_ms,
        gpu_max_ms = run.gpu_max_ms,
        pointer_moves = run.moves,
        video_pictures = run.videos,
        player_commands = run.players,
        "frame pacing while animating"
    );
    if let Some((frame_ms, p)) = run.late(display_ms) {
        let named = |slot: &Option<(f64, String)>| {
            slot.as_ref()
                .map_or((0.0, String::new()), |(ms, name)| (*ms, name.clone()))
        };
        let (message_ms, slowest_message) = named(&run.message);
        let (command_ms, slowest_command) = named(&run.command);
        tracing::info!(
            frame_ms,
            between_ms = p.between,
            tail_ms = p.tail,
            messages_ms = p.messages,
            moves = p.moves,
            step_ms = p.step,
            video_ms = p.video,
            scene_ms = p.scene,
            acquire_ms = p.acquire,
            render_ms = p.render,
            present_ms = p.present,
            gpu_ms = p.gpu,
            gpu_before_ms = p.gpu_before,
            strips = p.strips,
            slowest_message,
            message_ms,
            slowest_command,
            command_ms,
            "slowest frame of the run"
        );
    }
}

/// Dark or light, as `app` is set or as Windows is: the window is never told which, as
/// winit goes on saying what it was made with.
fn theme_of(
    app: &App,
    window: &Window,
    tokens: &Tokens,
    now: glint_core::clock::Timestamp,
) -> Theme {
    // The welcome's lights are the night's, whatever the app wears.
    if app.covered(tokens, now) {
        return Theme::Dark;
    }
    app.config.look.appearance.theme(match window.theme() {
        Some(winit::window::Theme::Light) => Theme::Light,
        _ => Theme::Dark,
    })
}

fn key_of(code: KeyCode) -> Option<Key> {
    use glint_core::hotkey::Key as H;
    let letter = |c: char| Some(Key::Letter(c));
    Some(match code {
        KeyCode::Tab => Key::Tab,
        KeyCode::ArrowLeft => Key::Left,
        KeyCode::ArrowRight => Key::Right,
        KeyCode::ArrowUp => Key::Up,
        KeyCode::ArrowDown => Key::Down,
        KeyCode::Enter | KeyCode::NumpadEnter => Key::Enter,
        KeyCode::Escape => Key::Escape,
        KeyCode::Delete => Key::Delete,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Space => Key::Space,
        KeyCode::Home => Key::Other(H::Home),
        KeyCode::End => Key::Other(H::End),
        KeyCode::PageUp => Key::Other(H::PageUp),
        KeyCode::PageDown => Key::Other(H::PageDown),
        KeyCode::Insert => Key::Other(H::Insert),
        KeyCode::PrintScreen => Key::Other(H::PrintScreen),
        KeyCode::ScrollLock => Key::Other(H::ScrollLock),
        KeyCode::Pause => Key::Other(H::Pause),
        KeyCode::F1 => Key::F(1),
        KeyCode::F2 => Key::F(2),
        KeyCode::F3 => Key::F(3),
        KeyCode::F4 => Key::F(4),
        KeyCode::F5 => Key::F(5),
        KeyCode::F6 => Key::F(6),
        KeyCode::F7 => Key::F(7),
        KeyCode::F8 => Key::F(8),
        KeyCode::F9 => Key::F(9),
        KeyCode::F10 => Key::F(10),
        KeyCode::F11 => Key::F(11),
        KeyCode::F12 => Key::F(12),
        KeyCode::ContextMenu => Key::Menu,
        KeyCode::Digit0 => Key::Digit(0),
        KeyCode::Digit1 => Key::Digit(1),
        KeyCode::Digit2 => Key::Digit(2),
        KeyCode::Digit3 => Key::Digit(3),
        KeyCode::Digit4 => Key::Digit(4),
        KeyCode::Digit5 => Key::Digit(5),
        KeyCode::Digit6 => Key::Digit(6),
        KeyCode::Digit7 => Key::Digit(7),
        KeyCode::Digit8 => Key::Digit(8),
        KeyCode::Digit9 => Key::Digit(9),
        KeyCode::KeyA => return letter('A'),
        KeyCode::KeyB => return letter('B'),
        KeyCode::KeyC => return letter('C'),
        KeyCode::KeyD => return letter('D'),
        KeyCode::KeyE => return letter('E'),
        KeyCode::KeyF => return letter('F'),
        KeyCode::KeyG => return letter('G'),
        KeyCode::KeyH => return letter('H'),
        KeyCode::KeyI => return letter('I'),
        KeyCode::KeyJ => return letter('J'),
        KeyCode::KeyK => return letter('K'),
        KeyCode::KeyL => return letter('L'),
        KeyCode::KeyM => return letter('M'),
        KeyCode::KeyN => return letter('N'),
        KeyCode::KeyO => return letter('O'),
        KeyCode::KeyP => return letter('P'),
        KeyCode::KeyQ => return letter('Q'),
        KeyCode::KeyR => return letter('R'),
        KeyCode::KeyS => return letter('S'),
        KeyCode::KeyT => return letter('T'),
        KeyCode::KeyU => return letter('U'),
        KeyCode::KeyV => return letter('V'),
        KeyCode::KeyW => return letter('W'),
        KeyCode::KeyX => return letter('X'),
        KeyCode::KeyY => return letter('Y'),
        KeyCode::KeyZ => return letter('Z'),
        _ => return None,
    })
}

/// `key` (by its place), as the letter its layout prints on it.
fn labelled(event: &winit::event::KeyEvent, key: Option<Key>) -> Option<Key> {
    #[cfg(windows)]
    let printed = {
        use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
        match event.key_without_modifiers() {
            winit::keyboard::Key::Character(c) => Some(c),
            _ => None,
        }
    };
    #[cfg(not(windows))]
    let printed: Option<winit::keyboard::SmolStr> = {
        let _ = event;
        None
    };
    let printed = printed.as_deref();
    match key {
        Some(Key::Letter(c)) => letter(printed, Some(c)).map(Key::Letter),
        _ => letter(printed, None).map(Key::Letter).or(key),
    }
}

impl Shell {
    fn logical_size(&self) -> (f64, f64) {
        self.window.as_ref().map_or((1280.0, 800.0), |w| {
            let size = w.inner_size().to_logical::<f64>(w.scale_factor());
            (size.width, size.height)
        })
    }

    fn relayout(&mut self) {
        self.layout = Layout::new(&self.app, self.logical_size(), &self.tokens);
    }

    /// Hands the app `msg`, after the pointer's last move if it moved since, and
    /// asks for a frame.
    fn dispatch(&mut self, msg: Msg) {
        let msgs = self.moves.then(msg);
        self.hand(msgs);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Hands the app `msgs` in order and does what they ask.
    fn hand(&mut self, msgs: impl IntoIterator<Item = Msg>) {
        let now = self.clock.now();
        for msg in msgs {
            let cmds = self.app.update(msg, now, &self.layout, &self.tokens);
            self.relayout();
            for cmd in cmds {
                self.perform(cmd);
            }
        }
        // What the screen now shows may need reading (thumbnails in view).
        for cmd in self.app.wants(&self.layout) {
            self.perform(cmd);
        }
        self.ask();
        self.set_shape();
    }

    /// The pointer moved: a frame hands the app its last place, no sooner than the
    /// display's interval after the frame before, so a mouse reporting thousands of
    /// times a second costs a frame's work at the display's pace, not its own. Due,
    /// it is drawn here: a paint would wait until the mouse rested.
    fn pointer_frame(&mut self) {
        let since = self.drawn.map(|at| at.elapsed());
        match glint_app::pointer::frame_wait(since, self.interval) {
            Some(left) => {
                let due = Instant::now() + left;
                self.pointer_tick = Some(self.pointer_tick.map_or(due, |at| at.min(due)));
            }
            None => self.draw(),
        }
    }

    /// Sets the pointer's shape to what a press would do here, when that changed.
    fn set_shape(&mut self) {
        use glint_app::pointer::{Shape, shape};
        use winit::window::CursorIcon;
        let now = shape(&self.app, &self.layout, &self.tokens);
        if now == self.shape {
            return;
        }
        self.shape = now;
        let icon = match now {
            Shape::Arrow | Shape::Hidden => CursorIcon::Default,
            Shape::Text => CursorIcon::Text,
            Shape::Move => CursorIcon::Move,
            Shape::Grab => CursorIcon::Grab,
            Shape::Grabbing => CursorIcon::Grabbing,
            Shape::ResizeNwse => CursorIcon::NwseResize,
            Shape::ResizeNesw => CursorIcon::NeswResize,
            Shape::ResizeEw => CursorIcon::EwResize,
        };
        if let Some(window) = &self.window {
            window.set_cursor(icon);
            window.set_cursor_visible(now != Shape::Hidden);
        }
    }

    /// Asks the service for the live preview, the levels and the sources the window
    /// shows now, when that changed: after each message, and as the window is
    /// minimized or back. A closed one, whose process stays for its last edits or a
    /// send, shows nothing either.
    fn ask(&mut self) {
        let hidden = self.closing.closed()
            || self
                .window
                .as_ref()
                .is_some_and(|w| w.is_minimized() == Some(true));
        let now = self.app.wishes(&self.layout, hidden);
        let was = std::mem::replace(&mut self.wishes, now);
        let changed = [
            (now.previews != was.previews).then_some(Ask::Previews(now.previews)),
            (now.levels != was.levels).then_some(Ask::Levels(now.levels)),
            (now.sources != was.sources).then_some(Ask::Sources(now.sources)),
        ];
        for ask in changed.into_iter().flatten() {
            let _ = self.asks.send(ask);
        }
    }

    fn save_cache(&mut self) {
        let cache = cache::Cache {
            status: self.app.status.clone(),
            profiles: self.app.profiles.clone(),
            welcome: cache::Welcome::at(self.app.welcome_left()),
            tab: self.app.tab,
            left: self.left,
            reviewed_ms: self.app.reviewed_ms,
        };
        self.writer.change(Change::Cache(Box::new(cache)));
    }

    /// The window moved, or its size changed: where it is, to open there again.
    /// Filling a display or minimized, only that it does, over where it was.
    fn note_place(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        if window.is_minimized() == Some(true) || window.fullscreen().is_some() {
            return;
        }
        if let Ok(at) = window.outer_position() {
            self.left = place::Left::noted(self.left, &stands(window, at));
        }
    }

    /// The window closes and the process ends: what was asked goes to the service, and
    /// what was changed into its files, first.
    fn finish(&mut self) {
        self.save_cache();
        if self.app.connected {
            link::finish(&self.asks);
        }
        self.writer.finish();
    }

    /// The window closes: it is hidden at once. The process ends when the service has
    /// written the last edits and what is on its way to the webhook is there, or is not
    /// taken ([`Self::about_to_wait`]).
    fn close(&mut self) {
        self.dispatch(Msg::Closing);
        if let Some(window) = &self.window {
            window.set_visible(false);
        }
        self.closing.close(self.clock.now());
        // A send may take long, and the PC may be shut down meanwhile.
        self.save_cache();
        let _ = self.asks.send(Ask::Closed(true));
        // Nobody sees a preview or a meter now.
        self.ask();
    }

    /// Glint was started again while a closed window's process stays: the window is
    /// back as it was, its edits with it.
    fn open_again(&mut self) {
        if !self.closing.open() {
            return;
        }
        let _ = self.asks.send(Ask::Closed(false));
        self.ask();
        self.shown = None;
        if let Some(window) = &self.window {
            window.set_visible(true);
            window.focus_window();
            window.request_redraw();
        }
    }

    /// Does `cmd`, timed for the pacing log.
    fn perform(&mut self, cmd: Cmd) {
        let (name, player) = match &cmd {
            Cmd::Player(playing) => (format!("Player::{}", variant(playing)), true),
            other => (variant(other), false),
        };
        let started = Instant::now();
        self.carry_out(cmd);
        self.pacing.command(ms(started.elapsed()), &name, player);
    }

    fn carry_out(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Ask(request) => {
                let _ = self.asks.send(Ask::Request(request));
            }
            Cmd::Cue(name) => {
                if let Some(cues) = &self.cues {
                    (cues.play)(name);
                    self.closing.cue(self.clock.now());
                }
            }
            Cmd::Close => self.close(),
            Cmd::Minimize => {
                if let Some(w) = &self.window {
                    w.set_minimized(true);
                }
            }
            Cmd::Maximize => {
                if let Some(w) = &self.window {
                    w.set_maximized(!w.is_maximized());
                }
            }
            // Borderless on the window's own screen: no mode change.
            Cmd::FullScreen(on) => {
                if let Some(w) = &self.window {
                    platform::set_full(on);
                    w.set_fullscreen(on.then_some(winit::window::Fullscreen::Borderless(None)));
                }
            }
            Cmd::DragWindow => {
                if let Some(w) = &self.window {
                    #[cfg(windows)]
                    platform::drag_window(hwnd_of(w));
                    #[cfg(not(windows))]
                    let _ = w.drag_window();
                }
            }
            Cmd::PickFolder => self.pick(platform::pick_clips_folder, Msg::FolderPicked),
            Cmd::LoadReference(exe) => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-reference".into())
                    .spawn(move || {
                        let picture = glint_core::paths::reference_file(
                            &glint_core::paths::reference_dir(),
                            &exe,
                        )
                        .and_then(|path| read_png(&path));
                        let _ = proxy.send_event(UserEvent::Reference(exe, picture));
                    });
            }
            // Words are drawn here, with the window's fonts, and straight back: the
            // canvas never waits a frame for them.
            Cmd::Caption { key, caption, px } => {
                let picture = self
                    .fonts
                    .caption(&caption, px)
                    .map(|drawn| glint_app::app::caption_picture(&key, px, drawn));
                self.dispatch(Msg::Captioned { key, px, picture });
            }
            Cmd::PickVideo => self.pick(platform::pick_video, Msg::VideoPicked),
            Cmd::PickSlides => self.pick(platform::pick_folder, Msg::SlidesPicked),
            Cmd::ListSlides(folder) => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-slides".into())
                    .spawn(move || {
                        let files = glint_core::fsx::slides_in(&folder).unwrap_or_else(|error| {
                            tracing::warn!(%error, %folder, "slideshow folder not read");
                            Vec::new()
                        });
                        let _ = proxy.send_event(UserEvent::Share(Msg::Slides { folder, files }));
                    });
            }
            Cmd::PickImage => self.pick(platform::pick_image, Msg::ImagePicked),
            Cmd::LoadImage(path) => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-image".into())
                    .spawn(move || {
                        let picture = std::fs::read(&path)
                            .ok()
                            .and_then(|bytes| glint_compose::images::still(&bytes).ok())
                            .map(|frame| Picture {
                                key: path
                                    .bytes()
                                    .fold(0x1A6E_0000_u64, |h, b| h.rotate_left(5) ^ u64::from(b)),
                                width: frame.width,
                                height: frame.height,
                                bgra: frame.data,
                            });
                        let _ = proxy.send_event(UserEvent::Image(path, picture));
                    });
            }
            Cmd::SetSaveHotkey(combo) => self.writer.change(Change::SaveHotkey(combo)),
            Cmd::SetClipsFolder(folder) => self.writer.change(Change::ClipsFolder(folder)),
            Cmd::SetOverlay(overlay) => self.writer.change(Change::Overlay(overlay)),
            Cmd::FirstRunDone => self.save_cache(),
            Cmd::LookAtPc => self.look_at_pc(),
            Cmd::Identify(games) => {
                let proxy = self.proxy.clone();
                glint_app::identify::spawn(games, move |identity| {
                    let _ = proxy.send_event(UserEvent::Share(Msg::Identified(Box::new(identity))));
                });
            }
            Cmd::LoadThumb { key, path } => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-thumb".into())
                    .spawn(move || {
                        let picture = std::fs::read(&path)
                            .ok()
                            .and_then(|bytes| Picture::from_png(&bytes, &key))
                            .map(|mut p| {
                                p.key = thumb_key(&key);
                                p
                            });
                        let _ = proxy.send_event(UserEvent::Thumb(key, picture));
                    });
            }
            Cmd::Player(playing) => self.play(playing),
            Cmd::LoadEditor { id, video } => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-editor".into())
                    .spawn(move || {
                        let loaded = read_editor(id, &video);
                        let _ = proxy.send_event(UserEvent::Editor(Box::new(loaded)));
                    });
            }
            Cmd::LoadFilm { video } => self.load_film(video),
            Cmd::LoadMoments { id, video, fit } => self.load_moments(id, video, fit),
            Cmd::SetCap { preset, size_mb } => {
                self.writer.change(Change::Cap { preset, size_mb });
            }
            Cmd::LoadPresets => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-presets".into())
                    .spawn(move || {
                        let presets = read_presets(&glint_core::paths::presets_file());
                        let _ = proxy.send_event(UserEvent::Share(Msg::Presets(Box::new(presets))));
                    });
            }
            Cmd::LoadWebhook => self.load_webhook(),
            Cmd::CopyFiles(paths) => self.copy_files(paths),
            #[cfg(windows)]
            Cmd::DragFiles(paths) => {
                if let Some(w) = &self.window {
                    platform::drag_files(hwnd_of(w), paths);
                }
            }
            #[cfg(not(windows))]
            Cmd::DragFiles(_) => {}
            Cmd::Reveal(path) => reveal(path),
            Cmd::Send { clip, path } => self.send(clip, path),
            Cmd::SetSection(section) => {
                if let settings::Section::Sound(sound) = section.as_ref()
                    && let Some(cues) = &self.cues
                {
                    (cues.volume)(sound.master_volume.get());
                }
                // Switched on: check now, if a day has passed since the last ask.
                if let settings::Section::System(system) = section.as_ref() {
                    let was = std::mem::replace(&mut self.update_check, system.update_check);
                    self.check_for_update(system.update_check && !was);
                }
                self.writer.change(Change::Section(section));
            }
            Cmd::PickExe(pick) => self.pick(platform::pick_program, move |picked| {
                Msg::ExePicked(pick, picked)
            }),
            Cmd::SetStartup(on) => {
                if let Err(error) = platform::set_startup(on) {
                    tracing::warn!(%error, on, "start with Windows not changed");
                    self.carry_out(Cmd::Cue(cue::FAILED));
                }
                self.dispatch(Msg::Startup(platform::startup()));
            }
            Cmd::OpenRelease => {
                #[cfg(windows)]
                if let Some(repo) = RELEASES.filter(|r| glint_core::update::valid_repo(r)) {
                    glint_service::win::open::open(glint_core::update::page(repo), "");
                }
            }
            Cmd::Offered(tag) => {
                let state = read_update_state();
                write_update_state(&glint_core::update::answered(state.as_ref(), &tag));
            }
            Cmd::BringUpdate => self.bring_update(),
            Cmd::LeaveUpdate => self.update_wanted.store(false, Ordering::Relaxed),
            Cmd::RunUpdate => self.run_update(),
            Cmd::PasteText => self.paste_text(),
            Cmd::PasteWebhook => self.paste_webhook(),
            Cmd::ClearWebhook => {
                #[cfg(windows)]
                if let Err(error) =
                    glint_share::win::delete_secret(glint_share::webhook::CREDENTIAL)
                {
                    tracing::warn!(%error, "webhook not forgotten");
                }
                self.load_webhook();
            }
            Cmd::OpenLogs => {
                #[cfg(windows)]
                glint_service::win::open::open(glint_core::paths::log_dir(), "");
            }
        }
    }

    /// The update check: shows a newer release the last answer knew, and asks
    /// again on a thread of its own once a day has passed since GitHub answered. Nothing
    /// at all while it is off or the build names no releases.
    fn check_for_update(&mut self, enabled: bool) {
        use glint_core::update;
        let current = env!("CARGO_PKG_VERSION");
        let state = read_update_state();
        let plan = update::plan(RELEASES, enabled, state.as_ref(), unix_now(), current);
        if let Some(tag) = plan.known {
            let ask = update::to_offer(state.as_ref(), &tag);
            self.dispatch(Msg::Newer { tag, ask });
        }
        let Some(repo) = RELEASES.filter(|_| plan.ask) else {
            return;
        };
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("glint-update".into())
            .spawn(move || {
                let answer = updating::latest(repo);
                // As it is now: the one known may have been answered meanwhile.
                let state = read_update_state();
                let Some(next) = update::after(state.as_ref(), unix_now(), &answer) else {
                    return;
                };
                write_update_state(&next);
                tracing::info!(?answer, "update check");
                if let update::Answer::Release(tag) = answer
                    && update::newer(&tag, current)
                {
                    let ask = update::to_offer(Some(&next), &tag);
                    let _ = proxy.send_event(UserEvent::Share(Msg::Newer { tag, ask }));
                }
            });
    }

    /// Brings the newer Glint's setup on a thread of its own, until it is not wanted.
    fn bring_update(&mut self) {
        let wanted = Arc::new(AtomicBool::new(true));
        self.update_wanted = Arc::clone(&wanted);
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("glint-update".into())
            .spawn(move || {
                let told = |came| {
                    let wanted = wanted.load(Ordering::Relaxed);
                    if wanted {
                        let _ = proxy.send_event(UserEvent::Share(Msg::Update(came)));
                    }
                    wanted
                };
                let mut shown = 0;
                let brought = updating::bring(
                    RELEASES.unwrap_or_default(),
                    env!("CARGO_PKG_VERSION"),
                    &mut |got, of| {
                        // A hundredth at a time: the window draws no more than that.
                        let share = of.map_or(0, |of| got * 100 / of.max(1));
                        if std::mem::replace(&mut shown, share) == share {
                            return wanted.load(Ordering::Relaxed);
                        }
                        told(Came::Share(share as f32 / 100.0))
                    },
                );
                told(match brought {
                    Ok(()) => Came::Whole,
                    Err(error) => {
                        tracing::warn!(%error, "no update");
                        Came::Failed
                    }
                });
            });
    }

    /// Runs the setup that came. It closes this Glint, and is heard of again only if it
    /// did not get that far.
    fn run_update(&self) {
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("glint-setup".into())
            .spawn(move || {
                if let Err(error) = updating::run() {
                    tracing::warn!(%error, "not updated");
                    let _ = proxy.send_event(UserEvent::Share(Msg::Update(Came::Failed)));
                }
            });
    }

    /// Does `work` with the clipboard on a thread of its own, and hands the app what it
    /// says: a program that hung after it copied something holds whoever asks.
    #[cfg(windows)]
    fn with_clipboard(&self, work: impl FnOnce(isize) -> Option<Msg> + Send + 'static) {
        let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("glint-clipboard".into())
            .spawn(move || {
                if let Some(msg) = work(hwnd) {
                    let _ = proxy.send_event(UserEvent::Share(msg));
                }
            });
    }

    /// Puts the clipboard's text into what is being typed, as if it were typed.
    /// It is never logged: it may be anything.
    fn paste_text(&mut self) {
        #[cfg(windows)]
        {
            /// As long as the clipboard may be another program's for a moment.
            const WAIT: std::time::Duration = std::time::Duration::from_millis(250);
            let (read, text) = mpsc::channel();
            self.with_clipboard(move |hwnd| {
                let _ = read.send(glint_share::win::read_text(hwnd));
                None
            });
            // Waited for: the keys behind it may leave the field it is for.
            match text.recv_timeout(WAIT) {
                Ok(Ok(text)) => {
                    let text = glint_app::typed::pasted(&text.unwrap_or_default());
                    self.dispatch(Msg::Text(text));
                }
                Ok(Err(error)) => tracing::warn!(%error, "clipboard not read"),
                Err(_) => tracing::warn!("the clipboard did not answer"),
            }
        }
    }

    /// Takes a webhook address from the clipboard and stores it in Credential
    /// Manager, if it is a Discord webhook's. The text is never logged: it may
    /// be the secret, or anything else the user copied.
    #[cfg(windows)]
    fn paste_webhook(&mut self) {
        let proxy = self.proxy.clone();
        self.with_clipboard(move |hwnd| {
            let taken = match glint_share::win::read_text(hwnd) {
                Ok(Some(text)) => {
                    let text = text.trim();
                    glint_share::webhook::discord(text).is_some()
                        && glint_share::win::write_secret(glint_share::webhook::CREDENTIAL, text)
                            .inspect_err(|error| tracing::warn!(%error, "webhook not stored"))
                            .is_ok()
                }
                Ok(None) => false,
                Err(error) => {
                    tracing::warn!(%error, "clipboard not read");
                    false
                }
            };
            let _ = proxy.send_event(UserEvent::Share(Msg::Pasted(taken)));
            Some(Msg::Webhook(webhook_stored()))
        });
    }

    #[cfg(not(windows))]
    fn paste_webhook(&mut self) {
        self.dispatch(Msg::Pasted(false));
    }

    /// Whether a usable webhook address is stored. Its value never leaves
    /// the shell.
    #[cfg(windows)]
    fn load_webhook(&mut self) {
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("glint-webhook".into())
            .spawn(move || {
                let _ = proxy.send_event(UserEvent::Share(Msg::Webhook(webhook_stored())));
            });
    }

    #[cfg(not(windows))]
    fn load_webhook(&mut self) {}

    /// Puts `path` on the clipboard as a file, owned by the window.
    #[cfg(windows)]
    fn copy_files(&mut self, paths: Vec<std::path::PathBuf>) {
        self.with_clipboard(move |hwnd| {
            let copied = glint_share::win::copy_files(hwnd, &paths);
            if let Err(error) = &copied {
                tracing::warn!(%error, "not copied to the clipboard");
            }
            Some(Msg::Copied(paths, copied.is_ok()))
        });
    }

    #[cfg(not(windows))]
    fn copy_files(&mut self, paths: Vec<std::path::PathBuf>) {
        self.dispatch(Msg::Copied(paths, false));
    }

    /// Sends `path` to the stored webhook on a thread of its own. The
    /// address is read here and used only for this request; it is never logged.
    #[cfg(windows)]
    fn send(&mut self, clip: String, path: std::path::PathBuf) {
        let upload = Upload {
            proxy: self.proxy.clone(),
            clip,
            path,
            sent: false,
        };
        let _ = std::thread::Builder::new()
            .name("glint-send".into())
            .spawn(move || upload.run());
    }

    #[cfg(not(windows))]
    fn send(&mut self, clip: String, path: std::path::PathBuf) {
        let sent = false;
        self.dispatch(Msg::Sent { clip, path, sent });
    }

    /// Reads a small picture of each keyframe of `video` for the timeline, on a
    /// thread of its own with a device of its own; the file is only read.
    #[cfg(windows)]
    fn load_film(&mut self, video: std::path::PathBuf) {
        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
        let height = (self.tokens.layout.film * scale).round().max(1.0) as u32;
        // The height decides; the width bound only keeps a strange file small.
        let fit = (height * 4, height);
        let from = video.clone();
        let wanted = Arc::new(AtomicBool::new(true));
        if let Some(before) = self.film.replace(Arc::clone(&wanted)) {
            before.store(false, Ordering::Relaxed);
        }
        self.read_strip(
            "glint-film",
            video,
            fit,
            usize::MAX,
            0x0F11,
            wanted,
            move |at, picture, bars| UserEvent::Film(from.clone(), at, picture, bars),
        );
    }

    /// Reads a few moments of a clip, spread over it, each fitted inside its card's
    /// picture, for Clips' hover scrub; the file is only read.
    #[cfg(windows)]
    fn load_moments(&mut self, id: String, video: std::path::PathBuf, fit: (f64, f64)) {
        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
        let px = |v: f64| (v * scale).round().max(1.0) as u32;
        let most = glint_app::scrub::MOMENTS;
        let wanted = Arc::new(AtomicBool::new(true));
        self.moments.push_back(Arc::clone(&wanted));
        while self.moments.len() > glint_app::scrub::STRIPS {
            if let Some(dropped) = self.moments.pop_front() {
                dropped.store(false, Ordering::Relaxed);
            }
        }
        self.read_strip(
            "glint-moments",
            video,
            (px(fit.0), px(fit.1)),
            most,
            0x5C2B,
            wanted,
            move |at, picture, _| UserEvent::Moment(id.clone(), at, picture),
        );
    }

    /// Reads up to `most` keyframes of `video` on a thread of its own with a device
    /// of its own, each fitted inside `fit` physical px and keyed apart by `salt`,
    /// handing each to the app as `event` makes it while `wanted` holds; the file
    /// is only read.
    #[cfg(windows)]
    #[expect(clippy::too_many_arguments, reason = "one strip's inputs")]
    fn read_strip(
        &self,
        name: &str,
        video: std::path::PathBuf,
        fit: (u32, u32),
        most: usize,
        salt: u64,
        wanted: Arc<AtomicBool>,
        event: impl Fn(u64, Picture, (f64, f64)) -> UserEvent + Send + 'static,
    ) {
        let proxy = self.proxy.clone();
        let strips = Arc::clone(&self.strips);
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                // Its times, to lay beside the late frames in the log.
                let began = Instant::now();
                let (strip, _reading) = strips.begin();
                tracing::debug!(strip, "a strip of pictures begins");
                let (mut device_ms, mut pictures) = (0.0, 0);
                let base = thumb_key(&video.to_string_lossy()) ^ (salt << 48);
                let read = glint_capture::d3d::create_device()
                    .map_err(|e| e.to_string())
                    .and_then(|device| {
                        device_ms = ms(began.elapsed());
                        let each = &mut |at, bgra: glint_core::media::Bgra, bars| {
                            pictures += 1;
                            let picture = Picture {
                                key: base ^ at,
                                width: bgra.width,
                                height: bgra.height,
                                bgra: bgra.data,
                            };
                            wanted.load(Ordering::Relaxed)
                                && proxy.send_event(event(at, picture, bars)).is_ok()
                        };
                        glint_editor::win::filmstrip(device, &video, fit, most, each)
                            .map_err(|e| e.to_string())
                    });
                if let Err(error) = read {
                    tracing::warn!(%error, "strip of pictures not read");
                }
                let ms = ms(began.elapsed());
                tracing::debug!(strip, pictures, device_ms, ms, "a strip of pictures ends");
            });
    }

    /// No filmstrip off Windows.
    #[cfg(not(windows))]
    fn load_film(&mut self, video: std::path::PathBuf) {
        tracing::debug!(video = %video.display(), "no filmstrip");
    }

    /// No moments off Windows: the card keeps its thumbnail.
    #[cfg(not(windows))]
    fn load_moments(&mut self, _id: String, video: std::path::PathBuf, _fit: (f64, f64)) {
        tracing::debug!(video = %video.display(), "no moments");
    }

    /// Hands a playback order to the player.
    #[cfg(windows)]
    fn play(&mut self, playing: glint_app::app::Playing) {
        use glint_app::app::Playing;
        match playing {
            Playing::Open {
                path,
                tracks,
                pictures,
            } => {
                self.close_player();
                let Some(gfx) = self.gfx.as_ref() else {
                    return;
                };
                self.opened += 1;
                let key = 0x9100_0000_0000_0000 | (self.opened << 20);
                let pictures = pictures.as_deref().unwrap_or(&path);
                self.playing_files = Some((path.clone(), pictures.to_path_buf(), tracks));
                match glint_player::win::Engine::open_with_pictures(
                    &path,
                    pictures,
                    &gfx.gpu,
                    key,
                    vec![1.0; tracks],
                ) {
                    Ok(engine) => self.player = Some(engine),
                    Err(error) => tracing::warn!(%error, "the clip cannot play; its picture stays"),
                }
            }
            Playing::Close => {
                self.close_player();
                // Its film is not needed either: what is left of it is not read.
                if let Some(film) = self.film.take() {
                    film.store(false, Ordering::Relaxed);
                }
                self.playing_files = None;
                self.app.player_frame = None;
                self.app.other_frame = None;
            }
            Playing::Other {
                position,
                playing,
                speed,
                tape,
            } => {
                if self.other.is_none() {
                    let (Some(gfx), Some((path, pictures, tracks))) =
                        (self.gfx.as_ref(), self.playing_files.as_ref())
                    else {
                        return;
                    };
                    // Its own picture keys, beside the first decoder's.
                    let key = 0x9100_0000_0000_0000 | (self.opened << 20) | (1 << 19);
                    match glint_player::win::Engine::open_with_pictures(
                        path,
                        pictures,
                        &gfx.gpu,
                        key,
                        vec![1.0; *tracks],
                    ) {
                        Ok(mut engine) => {
                            engine.fade(0.0);
                            self.other = Some(engine);
                        }
                        Err(error) => {
                            tracing::warn!(%error, "a dissolve's second picture cannot play");
                            return;
                        }
                    }
                }
                if let Some(engine) = self.other.as_mut() {
                    engine.sync(position, playing, speed, tape);
                }
            }
            Playing::OtherOff => {
                if let Some(engine) = self.other.as_mut() {
                    engine.pause();
                }
            }
            Playing::Swap => {
                // Without a second decoder, or while it still opens (its sound may
                // play already), the first seeks as at any cut.
                match self.other.as_mut() {
                    Some(other) if !other.ready() => other.pause(),
                    Some(_) => std::mem::swap(&mut self.player, &mut self.other),
                    None => {}
                }
            }
            Playing::Fade { this, other } => {
                if let Some(engine) = self.player.as_mut() {
                    engine.fade(this);
                }
                if let Some(engine) = self.other.as_mut() {
                    engine.fade(other);
                }
            }
            Playing::Sync {
                position,
                playing,
                speed,
                tape,
            } => {
                if let Some(engine) = self.player.as_mut() {
                    engine.sync(position, playing, speed, tape);
                }
            }
            Playing::Gains(gains) => {
                if let Some(engine) = self.other.as_mut() {
                    engine.gains(gains.clone());
                }
                if let Some(engine) = self.player.as_mut() {
                    engine.gains(gains);
                }
            }
        }
    }

    /// Lets both decoders go, without waiting for them.
    #[cfg(windows)]
    fn close_player(&mut self) {
        for engine in [self.player.take(), self.other.take()]
            .into_iter()
            .flatten()
        {
            engine.close();
        }
    }

    /// No player off Windows.
    #[cfg(not(windows))]
    fn play(&mut self, playing: glint_app::app::Playing) {
        tracing::debug!(?playing, "player");
    }

    /// The open clip's frame for `now`, into the app, when the player has a new one.
    /// True when either decoder handed new pixels: they come under the picture's key
    /// as it was, so the scene alone cannot tell.
    #[cfg(windows)]
    fn player_frame(&mut self, now: glint_core::clock::Timestamp) -> bool {
        let across = self
            .app
            .other_position(now)
            .filter(|_| self.player.is_some());
        // Outside a dissolve nothing asks the second decoder for a picture, and its
        // seek to where the next one starts must still get there.
        if let (Some(other), Some(gfx), None) = (self.other.as_mut(), self.gfx.as_ref(), across) {
            other.poll(&gfx.gpu);
        }
        let (Some(engine), Some(gfx)) = (self.player.as_mut(), self.gfx.as_mut()) else {
            return false;
        };
        let handed = (
            engine.handed(),
            self.other.as_ref().and_then(|o| o.handed()),
        );
        let position = self.app.source_position(now);
        if let (Some(other), Some(at)) = (self.other.as_mut(), across)
            && let Some((key, width, height)) = other.frame(&gfx.gpu, &mut gfx.renderer, at)
        {
            let same = self
                .app
                .other_frame
                .as_ref()
                .is_some_and(|p| p.key == key && (p.width, p.height) == (width, height));
            if !same {
                self.app.other_frame = Some(Picture {
                    key,
                    width,
                    height,
                    bgra: Arc::from(Vec::new()),
                });
            }
        }
        if let Some((key, width, height)) = engine.frame(&gfx.gpu, &mut gfx.renderer, position) {
            let same = self
                .app
                .player_frame
                .as_ref()
                .is_some_and(|p| p.key == key && (p.width, p.height) == (width, height));
            if !same {
                self.app.player_frame = Some(Picture {
                    key,
                    width,
                    height,
                    bgra: Arc::from(Vec::new()),
                });
            }
        }
        let now_handed = (
            engine.handed(),
            self.other.as_ref().and_then(|o| o.handed()),
        );
        now_handed != handed && now_handed != (None, None)
    }

    #[cfg(not(windows))]
    fn player_frame(&mut self, _now: glint_core::clock::Timestamp) -> bool {
        false
    }

    /// Whether a decoder's seek is still on its way to its picture. Nothing
    /// else would ask for the picture when paused, so the window looks again each
    /// refresh until it comes; a frame with nothing new stands, so this costs no
    /// GPU work.
    #[cfg(windows)]
    fn player_settling(&self) -> bool {
        self.player.as_ref().is_some_and(|e| e.settling())
            || self.other.as_ref().is_some_and(|e| e.settling())
    }

    #[cfg(not(windows))]
    fn player_settling(&self) -> bool {
        false
    }

    /// Whether there is a GPU to draw with. One that went is let go, and opened again
    /// when that is due; the open clip then plays on.
    fn gpu_ready(&mut self) -> bool {
        if self.gfx.as_ref().is_some_and(|g| g.gpu.failed().is_some()) {
            self.let_gpu_go();
        }
        let Some(due) = self.reopen_tick else {
            return self.gfx.is_some();
        };
        let Some(window) = self.window.clone().filter(|_| Instant::now() >= due) else {
            return false;
        };
        let now = self.clock.now();
        let first = self.retries.tried(now);
        let opened = open_gfx(window, None, self.started).and_then(|gfx| {
            let taken = self.retries.takes(gfx.gpu.software(), now);
            taken.then_some(gfx).ok_or_else(|| "no GPU yet".into())
        });
        match opened {
            Ok(gfx) => {
                tracing::info!(gpu = gfx.gpu.describe(), "the GPU is open again");
                self.gfx = Some(gfx);
                self.reopen_tick = None;
                self.dispatch(Msg::GpuBack);
                true
            }
            Err(error) => {
                if first {
                    tracing::warn!(%error, "the GPU is not open yet");
                }
                self.reopen_tick = Some(Instant::now() + self.retries.wait(self.clock.now()));
                false
            }
        }
    }

    /// Lets the GPU go, and first what was made on it: Windows gives a window one
    /// swap chain at a time, and hands out a dead device while anything holds it.
    fn let_gpu_go(&mut self) {
        let why = self.gfx.as_ref().and_then(|g| g.gpu.failed());
        tracing::warn!(why, "the window's GPU went; opening it again");
        #[cfg(windows)]
        {
            self.player = None;
            self.other = None;
        }
        self.gfx = None;
        self.shown = None;
        self.animated = None;
        self.hidden_tick = None;
        self.reopen_tick = Some(Instant::now() + self.retries.wait(self.clock.now()));
        self.dispatch(Msg::GpuGone);
    }

    /// The surface gave no texture to draw into: does what `next` says, which leads
    /// to another frame.
    fn no_texture(&mut self, next: Next) {
        match next {
            Next::Configure => {
                if let Some(gfx) = self.gfx.as_ref() {
                    gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                }
                self.shown = None;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            Next::Draw | Next::Later => self.pointer_tick = Some(Instant::now() + self.interval),
            Next::Reopen => self.let_gpu_go(),
        }
    }

    /// Puts on the look's font once a thread of its own has loaded it, if it changed.
    /// The rest of the look comes with each frame.
    fn follow_font(&mut self) {
        let font = &self.app.config.look.font;
        if *font == self.font {
            return;
        }
        self.font.clone_from(font);
        let (proxy, font) = (self.proxy.clone(), self.font.clone());
        let load = move || {
            let fonts = Box::new(load_fonts(&font));
            let _ = proxy.send_event(UserEvent::Fonts(font, fonts));
        };
        let thread = std::thread::Builder::new().name("glint-fonts".into());
        if let Err(error) = thread.spawn(load) {
            tracing::warn!(%error, "the font was not loaded");
        }
    }

    /// Finds out what this PC is made of, on a thread of its own.
    fn look_at_pc(&self) {
        let proxy = self.proxy.clone();
        let look = move || {
            let _ = proxy.send_event(UserEvent::Share(Msg::Pc(platform::pc())));
        };
        let thread = std::thread::Builder::new().name("glint-pc".into());
        if let Err(error) = thread.spawn(look) {
            tracing::warn!(%error, "the PC was not looked at");
        }
    }

    /// Draws words in `fonts` from the next frame on.
    fn wear_fonts(&mut self, fonts: Fonts) {
        self.app.fonts_changed(fonts.offered());
        self.fonts = fonts;
        if let Some(gfx) = self.gfx.as_mut() {
            gfx.renderer.forget_glyphs();
        }
        self.prebuilt = None;
        self.shown = None;
    }

    fn draw(&mut self) {
        if let Some(fonts) = self.fonts_early.take().and_then(|h| h.join().ok()) {
            self.wear_fonts(fonts);
        }
        self.follow_font();
        let size = self.logical_size();
        // Closed, nothing of it shows.
        if self.window.is_none() || self.closing.closed() || !self.gpu_ready() {
            return;
        }
        let began = Instant::now();
        self.drawn = Some(began);
        self.pointer_tick = None;
        // Where the frame's time goes, for the pacing log.
        let between = self.presented.map_or(0.0, |at| ms(began - at));
        let mut parts = self.pacing.begin(between, self.tail);
        let mut lap = began;
        let mut split = move || {
            let now = Instant::now();
            let took = ms(now - lap);
            lap = now;
            took
        };
        // The pointer's last place since the frame before, heard once.
        if let Some(moved) = self.moves.take() {
            self.hand([moved]);
        }
        let now = self.clock.now();
        if let Some(colors) = self.app.colors(&self.tokens, now) {
            self.tokens.wear(&colors);
        }
        self.app.tour.size = self.layout.size;
        let mut cmds = self.app.frame(now, &self.tokens);
        cmds.extend(self.app.pan_held(now, &self.layout, &self.tokens));
        for cmd in cmds {
            self.perform(cmd);
        }
        // The pointer goes with a full-screen clip's controls, on no message.
        if self.app.bare() {
            self.set_shape();
        }
        if self.app.scrolled_under_hand(now, size, &self.tokens) {
            self.relayout();
            self.set_shape();
        }
        parts.step = split();
        let new_video = self.player_frame(now);
        if new_video && let Some(gfx) = self.gfx.as_mut() {
            gfx.renderer.repainted();
        }
        parts.video = split();
        // Minimized, nothing is drawn or presented: a hidden window's present does
        // not wait for the display, so drawing on would spin (motion pauses
        // while hidden). The step above keeps running on a timer, at the display's
        // rate, only while something moves: playback still stops at its end and
        // jumps at cuts.
        if let Some(window) = self.window.as_ref()
            && window.is_minimized() == Some(true)
        {
            let hz = window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz())
                .map_or(60.0, |mhz| f64::from(mhz) / 1000.0)
                .max(1.0);
            self.hidden_tick = self
                .app
                .animating(&self.tokens, now)
                .then(|| Instant::now() + std::time::Duration::from_secs_f64(1.0 / hz));
            self.shown = None;
            // Time hidden is no frame's interval.
            self.animated = None;
            return;
        }
        self.hidden_tick = None;
        let (Some(window), Some(gfx)) = (self.window.clone(), self.gfx.as_mut()) else {
            return;
        };
        let scale = window.scale_factor() as f32;
        let theme = theme_of(&self.app, &window, &self.tokens, now);
        // Where the sky's lights stand follows the theme.
        self.app.theme = theme;
        let scene =
            if let Some((scene, layout)) = self.prebuilt.take().filter(|(_, l)| l.size == size) {
                self.layout = layout;
                scene
            } else {
                self.layout = Layout::new(&self.app, size, &self.tokens);
                view::view(
                    &self.app,
                    &self.layout,
                    now,
                    &self.tokens,
                    theme,
                    scale,
                    &mut self.fonts,
                )
            };
        let first = !self.painted;
        let mark = |what: &str| {
            if first {
                tracing::debug!(
                    ms = self.started.elapsed().as_secs_f64() * 1000.0,
                    what,
                    "startup"
                );
            }
        };
        mark("first scene built");
        // The washes on the control under the hand, for when it leaves.
        self.app.touch.keep(
            &scene.items,
            self.layout.regions(),
            self.app.hover,
            now,
            &self.tokens,
        );
        let animating = self.app.animating(&self.tokens, now);
        // Nothing on screen changed: the frame presented last still stands, and the
        // GPU does nothing. A new video frame changed it under the same
        // picture key.
        if glint_app::present::stands(self.shown.as_ref(), &scene, animating, new_video) {
            // Nothing moves: the wait until something does is no frame's interval.
            self.animated = None;
            self.schedule(animating, false, now);
            return;
        }
        parts.scene = split();
        let texture = gfx.surface.get_current_texture();
        let next = after(&texture);
        let (wgpu::CurrentSurfaceTexture::Success(texture)
        | wgpu::CurrentSurfaceTexture::Suboptimal(texture)) = texture
        else {
            self.no_texture(next);
            return;
        };
        parts.acquire = split();
        let target = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let sky = scene.sky;
        let scenes = [(
            scene,
            Viewport {
                x: 0.0,
                y: 0.0,
                scale,
            },
        )];
        let input = FrameInput {
            scenes: &scenes,
            stand_ins: false,
            overlay: &[],
            sky,
            scale,
            now,
        };
        mark("first surface texture");
        // Only a frame of a motion is weighed for the log.
        gfx.renderer.time(animating);
        gfx.renderer.render(
            &gfx.gpu,
            &target,
            (gfx.config.width, gfx.config.height),
            &self.tokens,
            theme,
            &input,
            Some(&mut self.fonts),
        );
        mark("first render recorded");
        parts.render = split();
        window.pre_present_notify();
        gfx.gpu.queue.present(texture);
        parts.present = split();
        if let Some(timer) = gfx.renderer.timer.as_mut().filter(|_| animating) {
            parts.timed = timer.last();
            for timing in timer.take() {
                self.pacing.gpu(timing.frame, timing.ms);
            }
        }
        parts.strips = self.pacing.strips(self.strips.counted());
        let presented = Instant::now();
        let interval = self
            .animated
            .filter(|_| animating)
            .map(|at| ms(presented - at));
        self.animated = animating.then_some(presented);
        let since = self.presented.map_or(self.interval, |at| presented - at);
        let unpaced = self.paced.presented(since, self.interval);
        self.presented = Some(presented);
        let [(scene, _)] = scenes;
        self.shown = Some(scene);
        // The present itself finds a GPU that went: the next draw opens it again.
        if gfx.gpu.failed().is_some() {
            window.request_redraw();
        }
        let refresh = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map(|mhz| f64::from(mhz) / 1000.0);
        if let Some(hz) = refresh.filter(|hz| *hz >= 1.0) {
            self.interval = std::time::Duration::from_secs_f64(1.0 / hz);
        }
        if let Some(run) = self.pacing.frame(interval, parts, new_video) {
            let display_ms = refresh.map_or(0.0, |hz| 1000.0 / hz);
            if self.pacing.tells(&run, display_ms) {
                log_pacing(&run, refresh);
            }
        }
        if !self.painted {
            self.painted = true;
            tracing::info!(
                ms = self.started.elapsed().as_secs_f64() * 1000.0,
                tab = ?self.app.tab,
                clips = self.app.clips.index.entries.len(),
                "first frame"
            );
        }
        self.schedule(animating && !unpaced, !unpaced, now);
        if unpaced {
            self.pointer_tick = Some(presented + self.interval);
        }
        self.tail = ms(presented.elapsed());
    }

    /// After a frame, presented or standing: when the next is drawn. `paced`: its
    /// present waited for the display.
    fn schedule(&mut self, animating: bool, paced: bool, now: glint_core::clock::Timestamp) {
        // A slideshow changes on its own: drawn then, though nothing else moves.
        self.slide_tick = (!animating)
            .then(|| self.app.slides_due(now))
            .flatten()
            .map(|due| Instant::now() + due);
        if animating {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            self.quiet_tick = None;
        } else {
            // A frame that stands waits for no display, so looking again at once
            // for a seek's picture would keep a core busy until it came.
            if self.player_settling() {
                self.pointer_tick = Some(Instant::now() + self.interval);
            }
            let quiet = self.app.quiet_rate(now, &self.tokens);
            let at = Instant::now();
            self.quiet_tick = quiet.and_then(|fps| self.beat.next(fps, self.interval, paced, at));
            if quiet.is_some()
                && self.quiet_tick.is_none()
                && let Some(window) = &self.window
            {
                window.request_redraw();
            }
        }
    }

    /// A press near the window's edge resizes it (the window has no frame of its
    /// own). On Windows the edges are Windows' own, so a press there
    /// never reaches the window.
    #[cfg(not(windows))]
    fn edge(
        &self,
        at: winit::dpi::PhysicalPosition<f64>,
    ) -> Option<winit::window::ResizeDirection> {
        use glint_app::chrome::Edge;
        use winit::window::ResizeDirection;
        let window = self.window.as_ref()?;
        let size = window.inner_size();
        let grip = self.tokens.space.sm * window.scale_factor();
        let (w, h) = (f64::from(size.width), f64::from(size.height));
        Some(match glint_app::chrome::edge(at.x, at.y, w, h, grip)? {
            Edge::TopLeft => ResizeDirection::NorthWest,
            Edge::TopRight => ResizeDirection::NorthEast,
            Edge::BottomLeft => ResizeDirection::SouthWest,
            Edge::BottomRight => ResizeDirection::SouthEast,
            Edge::Left => ResizeDirection::West,
            Edge::Right => ResizeDirection::East,
            Edge::Top => ResizeDirection::North,
            Edge::Bottom => ResizeDirection::South,
        })
    }
}

#[cfg(windows)]
fn hwnd_of(window: &Window) -> isize {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

#[cfg(not(windows))]
fn hwnd_of(_window: &Window) -> isize {
    0
}

/// A display's work area, in the desktop's pixels; all of it where that is not
/// known.
fn work_area(monitor: &winit::monitor::MonitorHandle) -> glint_ui::scene::Rect {
    #[cfg(windows)]
    {
        use winit::platform::windows::MonitorHandleExtWindows;
        if let Some(area) = platform::work_area(monitor.hmonitor()) {
            return area;
        }
    }
    let (at, size) = (monitor.position(), monitor.size());
    glint_ui::scene::Rect::new(
        f64::from(at.x),
        f64::from(at.y),
        f64::from(size.width),
        f64::from(size.height),
    )
}

/// How the window, its top left `at`, stands. Windows is asked whether it is maximized:
/// what winit knows of that is a message behind as Windows maximizes it.
fn stands(window: &Window, at: PhysicalPosition<i32>) -> place::Stands {
    let size = window.outer_size();
    #[cfg(windows)]
    let maximized = platform::zoomed(hwnd_of(window));
    #[cfg(not(windows))]
    let maximized = window.is_maximized();
    place::Stands {
        window: glint_ui::scene::Rect::new(
            f64::from(at.x),
            f64::from(at.y),
            f64::from(size.width),
            f64::from(size.height),
        ),
        scale: window.scale_factor(),
        maximized,
    }
}

/// Brings the window back onto a display when the one it was on is gone (it was
/// minimized there, say), so it can always be taken hold of.
fn keep_in_reach(window: &Window, tokens: &Tokens) {
    let filling = window.is_maximized() || window.fullscreen().is_some();
    let Ok(at) = window.outer_position() else {
        return;
    };
    if filling || window.is_minimized() == Some(true) {
        return;
    }
    let main = window.primary_monitor();
    let displays: Vec<_> = main
        .into_iter()
        .chain(window.available_monitors())
        .map(|m| (work_area(&m), m.scale_factor()))
        .collect();
    let now = stands(window, at);
    if let Some(to) = place::back_in_reach(&now, tokens.layout.tab_bar, &displays) {
        tracing::info!(?now, ?to, "the window was on no display");
        window.set_outer_position(PhysicalPosition::new(to.at[0], to.at[1]));
        // Once it is there, and has that display's scale.
        let _ = window.request_inner_size(LogicalSize::new(to.size[0], to.size[1]));
    }
}

/// A PNG as a picture, keyed by its path and size.
fn read_png(path: &std::path::Path) -> Option<Picture> {
    let bytes = std::fs::read(path).ok()?;
    Picture::from_png(&bytes, &path.to_string_lossy())
}

/// The GPU and the renderer, made on a thread of their own from the first moment of
/// the process, while the window is still being made (they are most of the
/// time to the first frame).
type Early = std::thread::JoinHandle<Result<(Gpu, Renderer, f64), String>>;

/// The format nearly every window surface offers on Windows, so the renderer's
/// pipelines can be built before the window exists.
const LIKELY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;

/// The GPU to draw on, watched: one that goes is opened again, never the end of the
/// window.
fn new_gpu() -> Result<Gpu, String> {
    let gpu = Gpu::new(Gpu::instance(), None).map_err(|e| e.to_string())?;
    gpu.watch();
    Ok(gpu)
}

fn start_gpu(started: Instant) -> Option<Early> {
    std::thread::Builder::new()
        .name("glint-gpu".into())
        .spawn(move || {
            let gpu = new_gpu()?;
            let device_ms = started.elapsed().as_secs_f64() * 1000.0;
            let renderer = Renderer::new(&gpu, LIKELY_FORMAT);
            Ok((gpu, renderer, device_ms))
        })
        .ok()
}

/// The system fonts, loaded and used once in every weight, on a thread of their own:
/// the first use of each reads faces from disk, which held the first frame back by
/// about 60 ms, and a later one the first time its weight showed.
fn start_fonts(font: String) -> Option<std::thread::JoinHandle<Fonts>> {
    std::thread::Builder::new()
        .name("glint-fonts".into())
        .spawn(move || load_fonts(&font))
        .ok()
}

/// The fonts with words set in the family `font`, each weight used once.
fn load_fonts(font: &str) -> Fonts {
    let mut fonts = Fonts::with_system(font);
    fonts.warm();
    fonts
}

fn open_gfx(window: Arc<Window>, early: Option<Early>, started: Instant) -> Result<Gfx, String> {
    let (gpu, renderer) = match early.map(std::thread::JoinHandle::join) {
        Some(Ok(Ok((gpu, renderer, device_ms)))) => {
            tracing::debug!(
                device_ms,
                ready_ms = started.elapsed().as_secs_f64() * 1000.0,
                "startup: early GPU"
            );
            (gpu, Some(renderer))
        }
        _ => (new_gpu()?, None),
    };
    let surface = gpu
        .instance
        .create_surface(window.clone())
        .map_err(|e| e.to_string())?;
    let size = window.inner_size();
    let (width, height) = gpu.surface_size(size.into());
    let mut config = surface
        .get_default_config(&gpu.adapter, width, height)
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
    // Fifo: one frame per display refresh. One frame queued, not wgpu's
    // two: a frame costs well under a millisecond, so a second in the queue only
    // showed each input a refresh later, and held a third buffer.
    config.present_mode = wgpu::PresentMode::Fifo;
    config.desired_maximum_frame_latency = 1;
    surface.configure(&gpu.device, &config);
    let renderer = match renderer {
        Some(renderer) if renderer.format() == config.format => renderer,
        _ => Renderer::new(&gpu, config.format),
    };
    Ok(Gfx {
        gpu,
        surface,
        config,
        renderer,
    })
}

/// The window icon's sides in pixels, drawn large so Windows scales them down
/// cleanly at any display scale: the title-bar size and the taskbar size.
const ICON_SMALL: u32 = 32;
const ICON_LARGE: u32 = 64;

/// The app icon (the mark on its plate, as the installer's `glint.ico`) for the
/// window: the programs carry no icon resource, so without it Windows shows a blank.
/// It is Glint's mark, the same in every theme.
fn window_icon(size: u32) -> Option<winit::window::Icon> {
    let pixmap = glint_ui::identity::app_icon(&Tokens::builtin(), size)?;
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    winit::window::Icon::from_rgba(rgba, size, size).ok()
}

impl ApplicationHandler<UserEvent> for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let l = &self.tokens.layout;
        let [min_w, min_h] = l.window_min;
        // Where it was left; else as large as it opens, or as the display has room
        // for, in its middle.
        let displays: Vec<_> = event_loop
            .available_monitors()
            .map(|m| (work_area(&m), m.scale_factor()))
            .collect();
        let again = self
            .left
            .and_then(|left| place::again(&left, &displays, l.tab_bar, l.window_min));
        let maximized = again.is_some() && self.left.is_some_and(|left| left.maximized);
        let first = again.or_else(|| {
            event_loop.primary_monitor().map(|m| {
                place::first(
                    work_area(&m),
                    m.scale_factor(),
                    l.window_open,
                    l.window_min,
                    l.gutter,
                )
            })
        });
        let attributes = Window::default_attributes()
            .with_title(glint_ui::strings::APP_NAME)
            .with_window_icon(window_icon(ICON_SMALL))
            .with_decorations(false)
            .with_visible(false)
            .with_min_inner_size(LogicalSize::new(min_w, min_h))
            .with_inner_size(LogicalSize::new(l.window_open[0], l.window_open[1]));
        let attributes = match first {
            Some(to) => attributes
                .with_inner_size(LogicalSize::new(to.size[0], to.size[1]))
                .with_position(PhysicalPosition::new(to.at[0], to.at[1])),
            None => attributes,
        };
        // The taskbar and Alt+Tab show the large icon.
        #[cfg(windows)]
        let attributes = {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes
                .with_taskbar_icon(window_icon(ICON_LARGE))
                // The service finds the window by it, to close it when Glint quits.
                .with_class_name(glint_core::ipc::APP_WINDOW_CLASS)
                // It takes no files: a drag over it says so.
                .with_drag_and_drop(false)
        };
        let started = self.started;
        let at = move |what: &str| {
            tracing::debug!(
                ms = started.elapsed().as_secs_f64() * 1000.0,
                what,
                "startup"
            );
        };
        at("before window");
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                tracing::error!(%error, "no window");
                event_loop.exit();
                return;
            }
        };
        // Shown, but not on screen until it holds its first frame: white before it.
        #[cfg(windows)]
        platform::cloak(hwnd_of(&window), true);
        window.set_maximized(maximized);
        window.set_visible(true);
        at("window");
        // Windows sizes it from its edges, as any window.
        #[cfg(windows)]
        if !platform::sizable_edges(hwnd_of(&window), self.tokens.space.sm) {
            tracing::warn!("the window's edges cannot size it");
        }
        // Windows' animation effects are followed while the app runs.
        #[cfg(windows)]
        {
            let proxy = self.proxy.clone();
            let heard = move |heard: platform::Heard| {
                let _ = proxy.send_event(match heard {
                    platform::Heard::Settings => UserEvent::Settings,
                    platform::Heard::Show(show) => UserEvent::Show(show),
                });
            };
            if !platform::watch(hwnd_of(&window), Box::new(heard)) {
                tracing::warn!("Windows' settings and the tray cannot be heard");
            }
        }
        // While the GPU thread finishes, the first frame's scene is built here: the
        // main thread would only wait.
        if let Some(fonts) = self.fonts_early.take().and_then(|h| h.join().ok()) {
            self.wear_fonts(fonts);
        }
        self.window = Some(window.clone());
        self.relayout();
        let now = self.clock.now();
        let scene = view::view(
            &self.app,
            &self.layout,
            now,
            &self.tokens,
            theme_of(&self.app, &window, &self.tokens, now),
            window.scale_factor() as f32,
            &mut self.fonts,
        );
        self.prebuilt = Some((scene, self.layout.clone()));
        at("first scene built ahead");
        match open_gfx(window.clone(), self.early.take(), self.started) {
            Ok(gfx) => {
                at("gpu and renderer");
                self.retries = Retries::drawing_on(gfx.gpu.software());
                self.gfx = Some(gfx);
            }
            Err(error) => {
                tracing::error!(%error, "no GPU");
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
        // The first frame now, not after a trip through the event loop.
        self.draw();
        #[cfg(windows)]
        if let Some(window) = &self.window {
            platform::cloak(hwnd_of(window), false);
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        // Timed for the pacing log; a draw times its own parts.
        let name = match &event {
            WindowEvent::RedrawRequested => None,
            WindowEvent::CursorMoved { .. } => Some(std::borrow::Cow::Borrowed("CursorMoved")),
            other => Some(std::borrow::Cow::Owned(variant(other))),
        };
        let moved = matches!(event, WindowEvent::CursorMoved { .. });
        let started = Instant::now();
        self.on_window(event);
        if let Some(name) = name {
            self.pacing.message(ms(started.elapsed()), &name);
        }
        if moved {
            self.pointer_frame();
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        // Timed for the pacing log, as window messages are.
        let name = match &event {
            UserEvent::News(news) => format!("News::{}", variant(news)),
            other => variant(other),
        };
        let started = Instant::now();
        self.on_user(event);
        self.pacing.message(ms(started.elapsed()), &name);
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        // The minimized step's timer: run it (draw returns before drawing).
        if matches!(cause, StartCause::ResumeTimeReached { .. }) && self.hidden_tick.is_some() {
            self.draw();
        }
        // The GPU's next try is due: drawing starts with it, even while minimized.
        if self.reopen_tick.is_some_and(|at| Instant::now() >= at) {
            self.draw();
        }
        if self.answer_tick.is_some_and(|at| Instant::now() >= at) {
            self.answer_tick = Some(Instant::now() + SECOND);
            if self.answering.second() {
                tracing::warn!("the service does not answer");
                self.connected(false);
            }
        }
        // The sky's next frame is due, a slideshow's change, or the pointer's frame:
        // draw it like any other.
        let due = |tick: Option<Instant>| tick.is_some_and(|at| Instant::now() >= at);
        if matches!(cause, StartCause::ResumeTimeReached { .. })
            && (due(self.quiet_tick) || due(self.slide_tick) || due(self.pointer_tick))
        {
            self.quiet_tick = None;
            self.slide_tick = None;
            self.pointer_tick = None;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if event_loop.exiting() {
            return;
        }
        let waiting = closing::Waiting {
            edits: self.app.edits_waiting(),
            sends: self.app.sends_waiting(),
        };
        match self.closing.next(waiting, self.clock.now()) {
            closing::Next::Open => {}
            closing::Next::Wait(left) => {
                // Only answers, and the service's seconds, still count.
                let end = left.map(|left| Instant::now() + left);
                let next = [end, self.answer_tick].into_iter().flatten().min();
                event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
                return;
            }
            // At once: a driver that hangs as the window's GPU is let go would leave a
            // process that no window shows, and Glint could not be started again.
            closing::Next::End => {
                self.finish();
                std::process::exit(0);
            }
            // With the log written to its end.
            closing::Next::GiveUp => {
                tracing::warn!("the last edits could not be written before Glint ended");
                self.finish();
                event_loop.exit();
                return;
            }
        }
        let soonest = [
            self.quiet_tick,
            self.slide_tick,
            self.pointer_tick,
            self.reopen_tick,
            self.answer_tick,
        ]
        .into_iter()
        .flatten()
        .min();
        event_loop.set_control_flow(match self.hidden_tick.or(soonest) {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }
}

impl Shell {
    /// Opens one of Windows' pickers over the window, on a thread of its own, and hands
    /// the app what it gave, or that it failed. On the window's thread, winit asks for
    /// paint after paint until the picker closes: a whole core, and a picker that waits
    /// for the window's messages to run out never shows.
    fn pick(
        &self,
        picker: fn(isize) -> platform::Picked,
        told: impl FnOnce(Option<String>) -> Msg + Send + 'static,
    ) {
        /// One is open: a second press lands before Windows holds the window.
        static OPEN: AtomicBool = AtomicBool::new(false);
        if OPEN.swap(true, Ordering::Relaxed) {
            return;
        }
        let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
        let proxy = self.proxy.clone();
        let started = std::thread::Builder::new()
            .name("glint-picker".into())
            .spawn(move || {
                let picked = picker(hwnd);
                OPEN.store(false, Ordering::Relaxed);
                let msg = match picked {
                    Ok(picked) => told(picked),
                    Err(error) => {
                        tracing::warn!(%error, "nothing picked");
                        Msg::PickFailed
                    }
                };
                let _ = proxy.send_event(UserEvent::Share(msg));
            });
        if let Err(error) = started {
            tracing::warn!(%error, "the picker did not open");
            OPEN.store(false, Ordering::Relaxed);
        }
    }

    /// The service is there, or not, when that changed.
    fn connected(&mut self, up: bool) {
        if up != self.app.connected {
            self.answering.heard();
            self.answer_tick = up.then(|| Instant::now() + SECOND);
            self.dispatch(Msg::Connected(up));
        }
    }

    /// News from the service link and the app's own threads.
    fn on_user(&mut self, event: UserEvent) {
        if let UserEvent::News(News::Answer(_, answer, _)) = &event {
            self.answering.heard();
            // There with its first answer, not with the line to it: what it said
            // before is old until then.
            if link::from_the_service(answer) {
                self.connected(true);
            }
        }
        let msg = match event {
            UserEvent::News(News::Connected(up)) => {
                if !up {
                    self.connected(false);
                }
                return;
            }
            UserEvent::News(News::Slow) => return self.answering.slow(),
            UserEvent::News(News::Answer(request, response, _untaken)) => match (request, response)
            {
                (_, Response::Status(status)) => {
                    let today = dates();
                    if today != self.app.clips.today {
                        self.dispatch(Msg::Today(today.0, today.1));
                    }
                    Msg::Status(status)
                }
                (_, Response::Library(index)) => Msg::Library(index),
                (_, Response::Profiles(profiles)) => Msg::Profiles(profiles),
                (_, Response::Preview(preview)) => Msg::Preview(preview),
                (_, Response::Levels(levels)) => {
                    let msgs = self.moves.then(Msg::Levels(levels));
                    self.hand(msgs);
                    // The meters' next frame shows them, where one is on its way.
                    if let Some(window) = &self.window
                        && !on_its_way(self.quiet_tick, Instant::now())
                    {
                        window.request_redraw();
                    }
                    return;
                }
                // A game put on a list or taken off it has had its cue: only that it could
                // not be is news.
                (Request::SetProfile(_), answer)
                | (
                    Request::CaptureByDisplay { .. } | Request::ForgetGame(_),
                    answer @ Response::Failed(_),
                ) => Msg::Answer(answer),
                (Request::Export { id, .. } | Request::Share { id, .. }, answer) => {
                    Msg::ExportAnswer(id, answer)
                }
                (Request::SaveEdits { id, .. }, answer) => {
                    if let Response::Failed(failure) = &answer {
                        tracing::warn!(clip = %id, ?failure, "edit list not saved");
                    }
                    let saved = !matches!(answer, Response::Failed(_));
                    Msg::EditsSaved { id, saved }
                }
                _ => return,
            },
            UserEvent::Reference(exe, picture) => Msg::Reference(exe, picture),
            UserEvent::Image(path, picture) => Msg::Image(path, picture),
            UserEvent::Thumb(key, picture) => Msg::Thumb(key, picture),
            UserEvent::Editor(loaded) => Msg::EditorLoaded(loaded),
            UserEvent::Film(from, at, picture, bars) => Msg::Film(from, at, picture, bars),
            UserEvent::Moment(id, at, picture) => Msg::Moment(id, at, picture),
            UserEvent::Share(msg) => msg,
            UserEvent::Fonts(font, fonts) => {
                // One chosen after it is on its way.
                if font == self.font {
                    self.wear_fonts(*fonts);
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
                return;
            }
            UserEvent::Settings => {
                self.app.double_click = platform::double_click();
                Msg::Reduced(platform::reduced_motion())
            }
            UserEvent::Show(show) => {
                self.open_again();
                if show == glint_core::ipc::Show::AsItWas {
                    self.app.opened_to_look();
                }
                match show {
                    glint_core::ipc::Show::Clips => Msg::Show(Tab::Clips),
                    // In front, as it was.
                    glint_core::ipc::Show::AsItWas => return,
                }
            }
        };
        let unwritten = matches!(msg, Msg::Unwritten(..));
        self.dispatch(msg);
        // The cues are as loud as the settings say, those put back too.
        if unwritten && let Some(cues) = &self.cues {
            (cues.volume)(self.app.config.sound.master_volume.get());
        }
    }

    /// A window message, as winit gives it.
    fn on_window(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.close(),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = self.gfx.as_mut() {
                    (gfx.config.width, gfx.config.height) = gfx.gpu.surface_size(size.into());
                    gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                }
                self.shown = None;
                self.relayout();
                self.note_place();
                self.ask();
                // Maximized or full screen, however it came about: the app is told,
                // for the maximize glyph and so a full screen left by Windows' own
                // keys is left here too.
                if let Some(w) = &self.window {
                    let maximized = w.is_maximized();
                    let full = w.fullscreen().is_some();
                    platform::set_full(full);
                    if (maximized, full) != (self.app.maximized, self.app.full.is_some()) {
                        self.dispatch(Msg::Shape { maximized, full });
                    }
                }
                // Now, not when Windows next hands out a paint: it does only when no
                // input waits, and with an edge dragged by a fast mouse some always
                // does. The present paces the sizing.
                self.draw();
            }
            WindowEvent::Moved(_) => {
                self.app.window_moved();
                self.note_place();
            }
            WindowEvent::Focused(focused) => {
                self.dispatch(Msg::Focused(focused));
                // Gaining focus starts the sky again; losing it, the last frame stays.
                if focused && let Some(w) = &self.window {
                    keep_in_reach(w, &self.tokens);
                    w.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } | WindowEvent::ThemeChanged(_) => {
                self.shown = None;
                self.relayout();
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                let m = self.mods;
                self.dispatch(Msg::Held(Mods {
                    ctrl: m.control_key(),
                    alt: m.alt_key(),
                    shift: m.shift_key(),
                    win: m.super_key(),
                }));
            }
            // Held for the next frame: a fast mouse moves many times between two.
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                self.moves.moved(position.x / scale, position.y / scale);
                self.pacing.moved();
            }
            WindowEvent::CursorLeft { .. } => self.dispatch(Msg::PointerLeft),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    #[cfg(not(windows))]
                    {
                        if let Some(moved) = self.moves.take() {
                            self.hand([moved]);
                        }
                        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                        let (x, y) = self.app.pointer;
                        let at = winit::dpi::PhysicalPosition::new(x * scale, y * scale);
                        if let (Some(direction), Some(w)) = (self.edge(at), &self.window) {
                            let _ = w.drag_resize_window(direction);
                            return;
                        }
                    }
                    self.dispatch(Msg::Press);
                }
                ElementState::Released => self.dispatch(Msg::Release),
            },
            // A right-click's menu opens as the button comes up, as Windows' do.
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Right,
                ..
            } => self.dispatch(Msg::Context),
            WindowEvent::MouseWheel { delta, .. } => {
                let notch = self.tokens.layout.row * glint_app::app::WHEEL_ROWS;
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        (-f64::from(x) * notch, -f64::from(y) * notch)
                    }
                    MouseScrollDelta::PixelDelta(p) => {
                        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                        (-p.x / scale, -p.y / scale)
                    }
                };
                // Mostly sideways is sideways: a finger never goes quite straight.
                if dx.abs() > dy.abs() {
                    self.dispatch(Msg::Sideways(dx));
                    return;
                }
                // A wheel's notches glide; a touchpad's fine steps follow the
                // fingers.
                match delta {
                    MouseScrollDelta::LineDelta(..) => self.dispatch(Msg::Wheel(dy)),
                    MouseScrollDelta::PixelDelta(_) => self.dispatch(Msg::Scroll(dy)),
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                // A key held as the window took the focus was pressed for another: the
                // Enter that opened Glint would skip its intro.
                if event.state != ElementState::Pressed || is_synthetic {
                    return;
                }
                // Typed text, for the library's fields; never with Ctrl or Alt held.
                let m = self.mods;
                if let Some(text) = event.text.as_ref()
                    && !m.control_key()
                    && !m.alt_key()
                    && text.chars().any(|c| !c.is_control())
                {
                    self.dispatch(Msg::Text(text.to_string()));
                }
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                if let Some(key) = labelled(&event, key_of(code)) {
                    let m = self.mods;
                    let mods = Mods {
                        ctrl: m.control_key(),
                        alt: m.alt_key(),
                        shift: m.shift_key(),
                        win: m.super_key(),
                    };
                    if event.repeat && !repeats(key, mods) {
                        return;
                    }
                    self.dispatch(Msg::Key(key, mods));
                }
            }
            _ => {}
        }
    }
}

#[cfg(windows)]
fn cue_player(clock: Arc<dyn Clock>, tokens: &Tokens, volume: f32) -> Option<Cues> {
    use glint_audio::CuePlayer;
    use glint_audio::wasapi::WasapiPlayer;
    let tokens = tokens.clone();
    let player = WasapiPlayer::start(
        clock,
        volume,
        Box::new(move |rate| glint_ui::sfx::render_all(&tokens, rate)),
    );
    let player = Arc::new(player);
    let volume = Arc::clone(&player);
    Some(Cues {
        play: Box::new(move |name: &str| {
            let _ = player.play(name);
        }),
        volume: Box::new(move |v: f32| volume.set_volume(v)),
    })
}

#[cfg(not(windows))]
fn cue_player(_clock: Arc<dyn Clock>, _tokens: &Tokens, _volume: f32) -> Option<Cues> {
    None
}

fn main() {
    let started = Instant::now();
    let show = glint_core::ipc::Show::from_args(std::env::args().skip(1));
    let instance = platform::claim();
    // The GPU starts at once, beside the rest, unless this start only hands over.
    let early = instance.as_ref().and_then(|_| start_gpu(started));
    let _log = glint_core::logging::init("glint-app", &glint_core::paths::log_dir()).ok();
    let Some(_instance) = instance else {
        // That one comes forward, where this start was asked to show.
        let forward = platform::bring_forward(show);
        tracing::info!(forward, ?show, "another Glint window is open");
        return;
    };
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            tracing::error!(%error, "no event loop");
            return;
        }
    };
    // Glint reads the pointer and keys from its window alone. A mouse's raw reports,
    // thousands a second from a fast one, would each wake the window for nothing.
    event_loop.listen_device_events(winit::event_loop::DeviceEvents::Never);
    let clock = SystemClock::new();
    let config = std::fs::read_to_string(glint_core::paths::config_file())
        .ok()
        .and_then(|text| glint_core::schema::load::<glint_core::config::Config>(&text).ok())
        .map(|loaded| loaded.value)
        .unwrap_or_default();
    let tokens = Tokens::of(&config.look);
    let fonts_early = start_fonts(config.look.font.clone());
    let cached = cache::read(&cache::path());
    let configured = glint_core::paths::config_file().exists();
    let step = cache::Welcome::step(cached.as_ref().map(|c| c.welcome), configured);
    let cached = cached.unwrap_or_default();
    let mut app = App::new(cached.status, cached.profiles, step.is_some(), clock.now());
    app.first_run = step;
    app.tab = if show == glint_core::ipc::Show::Clips {
        Tab::Clips
    } else {
        cached.tab
    };
    let left = cached.left;
    app.reviewed_ms = cached.reviewed_ms;
    app.reduced = platform::reduced_motion();
    app.double_click = platform::double_click();
    // Every launch opens on the intro; it starts on the first frame drawn.
    app.begin_intro();
    app.hotkey.clone_from(&config.hotkeys.save);
    app.overlay = config.clone().sanitized().overlay;
    app.config = config.clone().sanitized();
    app.studio.config_height = app.config.encode.height;
    app.tour = glint_app::app::Tour::new(&app.config);
    app.system.startup = platform::startup();
    if !config.clips.folder.is_empty() {
        app.folder.clone_from(&config.clips.folder);
    }
    // First paint of the library from its cache; the service's answer follows.
    let cached = std::fs::read_to_string(glint_core::paths::library_file())
        .ok()
        .and_then(|text| serde_json::from_str::<glint_core::library::Index>(&text).ok())
        .filter(|index| index.version == glint_core::library::INDEX_VERSION);
    app.clips = glint_app::clips::Clips::new(cached);
    app.clips.prefs = app.config.library;
    tracing::debug!(
        ms = started.elapsed().as_secs_f64() * 1000.0,
        what = "state and library cache read",
        "startup"
    );
    app.clips.today = dates();
    // The wall clock against the app's own, so a clip's opening is stamped with
    // the time of day without the app reading a clock.
    app.wall = Some((clock.now(), unix_ms_now()));
    if show == glint_core::ipc::Show::AsItWas {
        app.opened_to_look();
    }

    let proxy = event_loop.create_proxy();
    let (asks, asked) = mpsc::channel();
    let news_proxy = proxy.clone();
    let told_proxy = proxy.clone();
    #[cfg(windows)]
    let pipe = link::NamedPipe::new();
    #[cfg(not(windows))]
    let pipe = Offline;
    let _ = std::thread::Builder::new()
        .name("glint-link".into())
        .spawn(move || {
            link::run(pipe, &asked, &|news| {
                news_proxy.send_event(UserEvent::News(news)).is_ok()
            });
        });

    let shared_clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    // To write only what changes of the settings, and leave what was edited by hand.
    let known = Arc::new(std::sync::Mutex::new(settings::Known::of(&app.config)));
    let had = Arc::clone(&known);
    let mut shell = Shell {
        app,
        cues: cue_player(shared_clock, &tokens, config.sound.master_volume.get()),
        tokens,
        // A stand-in until the warmed fonts arrive, before the first frame.
        fonts: Fonts::embedded(),
        fonts_early,
        font: config.look.font.clone(),
        prebuilt: None,
        shape: glint_app::pointer::Shape::Arrow,
        writer: Writer::new(
            move |change| change.write(&Files::of_user(), &known),
            move |told| {
                let msg = match told {
                    // The caps as the file has them now, which the app shows.
                    Told::Kept(Change::Cap { .. }) => {
                        let presets = read_presets(&glint_core::paths::presets_file());
                        Msg::Presets(Box::new(presets))
                    }
                    Told::Kept(_) => return,
                    Told::Refused(changes) => {
                        let had = had.lock().unwrap_or_else(PoisonError::into_inner);
                        Msg::Unwritten(changes, Box::new(had.config()))
                    }
                };
                let _ = told_proxy.send_event(UserEvent::Share(msg));
            },
        ),
        clock,
        window: None,
        left,
        gfx: None,
        layout: Layout::default(),
        asks,
        proxy,
        #[cfg(windows)]
        moments: std::collections::VecDeque::new(),
        #[cfg(windows)]
        film: None,
        strips: Arc::default(),
        mods: ModifiersState::empty(),
        wishes: glint_app::app::Wishes::default(),
        update_check: false,
        pacing: glint_app::pacing::Pacing::default(),
        presented: None,
        animated: None,
        tail: 0.0,
        #[cfg(windows)]
        player: None,
        #[cfg(windows)]
        other: None,
        #[cfg(windows)]
        playing_files: None,
        opened: 0,
        started,
        painted: false,
        shown: None,
        hidden_tick: None,
        slide_tick: None,
        quiet_tick: None,
        beat: Beat::default(),
        moves: glint_app::pointer::Moves::default(),
        pointer_tick: None,
        drawn: None,
        interval: std::time::Duration::from_secs(1) / 60,
        early,
        paced: Paced::default(),
        retries: Retries::default(),
        reopen_tick: None,
        answering: Answering::default(),
        closing: Closing::default(),
        answer_tick: None,
        update_wanted: Arc::default(),
    };
    updating::tidy();
    let check = shell.app.config.system.update_check;
    shell.check_for_update(check);
    shell.update_check = check;
    // Written before anything can end the app: the config the service writes meanwhile
    // would say that the welcome was finished.
    if shell.app.first_run.is_some() {
        shell.save_cache();
        shell.look_at_pc();
    }
    if let Err(error) = event_loop.run_app(&mut shell) {
        tracing::error!(%error, "event loop ended");
    }
}

/// No service off Windows.
#[cfg(not(windows))]
struct Offline;

#[cfg(not(windows))]
impl link::Pipe for Offline {
    fn connect(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    fn call(&mut self, _request: &Request) -> Result<glint_core::ipc::Response, String> {
        Err("offline".into())
    }

    fn start_service(&mut self) {}
}
