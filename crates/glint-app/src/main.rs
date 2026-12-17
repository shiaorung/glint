//! The Glint window: Studio, Clips and System. A
//! client of the service over the pipe; closing it never stops clipping.
//!
//! This file is the imperative shell: the window, the GPU, input, the
//! line to the service, files and sound. Every decision is in `app` and `studio`,
//! and every pixel comes from `view`, all pure.
#![expect(
    clippy::cognitive_complexity,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    reason = "the window's shell predates the lean lints; it meets them as it is rewritten"
)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::Instant;

use glint_core::clock::{Clock, SystemClock};
use glint_core::ipc::{Request, Response};
use glint_core::tokens::{Theme, Tokens};
use glint_ui::gpu::{FrameInput, Gpu, Renderer, Viewport};
use glint_ui::scene::Picture;
use glint_ui::text::{Fonts, Weight};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowId};

use glint_app::app::{App, Cmd, Key, Mods, Msg, Tab};
use glint_app::link::{self, Ask, News};
use glint_app::view::{self, Layout};
use glint_app::{cache, platform, settings};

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
    Film(std::path::PathBuf, u64, Picture),
    /// A moment of a clip for Clips' hover scrub.
    #[cfg_attr(not(windows), allow(dead_code, reason = "moments are read on Windows"))]
    Moment(String, u64, Picture),
    /// A message from one of the shell's threads: presets read, the webhook looked
    /// up, a copy or a send done, an update check answered.
    Share(Msg),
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

/// The pictures a slideshow's folder holds, by name, as paths. A folder
/// that cannot be read holds none, and is logged.
fn list_slides(folder: &str) -> Vec<String> {
    let names = match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect(),
        Err(error) => {
            tracing::warn!(%error, %folder, "slideshow folder not read");
            Vec::new()
        }
    };
    glint_core::scene::slides_of(names)
        .into_iter()
        .map(|name| {
            std::path::Path::new(folder)
                .join(name)
                .to_string_lossy()
                .into_owned()
        })
        .collect()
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

/// Posts the file at `path` to the stored webhook as one attachment.
#[cfg(windows)]
fn send_to_webhook(path: &std::path::Path) -> Result<(), String> {
    use glint_share::webhook;
    let stored = glint_share::win::read_secret(webhook::CREDENTIAL)
        .map_err(|e| e.to_string())?
        .ok_or("no webhook stored")?;
    let url = webhook::discord(&stored).ok_or("the stored webhook is not Discord's")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let form = webhook::form(&name, &bytes);
    let headers = format!("Content-Type: {}\r\n", form.content_type);
    let (status, _) = glint_share::win::request(
        "POST",
        &url,
        &headers,
        &form.body,
        std::time::Duration::from_secs(120),
    )
    .map_err(|e| e.to_string())?;
    tracing::info!(status, bytes = bytes.len(), "sent to the webhook");
    if webhook::sent(status) {
        Ok(())
    } else {
        Err(glint_share::ShareError::Status(status).to_string())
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

/// Asks GitHub for `repo`'s latest release: one GET, no identifiers, nothing but the
/// app's name and version in the user agent. `None` when there is no usable answer.
#[cfg(windows)]
fn ask_latest(repo: &str) -> Option<String> {
    let url = glint_share::http::parse_https(&glint_core::update::api_url(repo))?;
    let headers = "Accept: application/vnd.github+json\r\n";
    match glint_share::win::request(
        "GET",
        &url,
        headers,
        &[],
        std::time::Duration::from_secs(10),
    ) {
        Ok((200, body)) => glint_core::update::latest(&body),
        Ok((status, _)) => {
            tracing::info!(status, "update check: no release read");
            None
        }
        Err(error) => {
            tracing::info!(%error, "update check: not reached");
            None
        }
    }
}

#[cfg(not(windows))]
fn ask_latest(_repo: &str) -> Option<String> {
    None
}

/// `presets.toml`, or the seed when it is missing or cannot be used.
/// Writes each cap picked into `presets.toml` in turn. When the queue
/// is empty and the last was kept, reads the file back, so the app shows it. When
/// the last was not kept, the choice the app already made lasts the session:
/// reading the file back would put the seed or an older pick over it.
fn cap_writer(picks: &mpsc::Receiver<(String, f64)>, proxy: &EventLoopProxy<UserEvent>) {
    let path = glint_core::paths::presets_file();
    while let Ok(first) = picks.recv() {
        let mut kept = false;
        for (preset, size_mb) in std::iter::once(first).chain(picks.try_iter()) {
            kept = match glint_app::settings::set_cap(&path, &preset, size_mb) {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!(%error, preset, "the cap was not kept");
                    false
                }
            };
        }
        if kept {
            let presets = read_presets(&path);
            let _ = proxy.send_event(UserEvent::Share(Msg::Presets(Box::new(presets))));
        }
    }
}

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

/// What is beside a clip for its editor: the edit list saved
/// last time, the waveform peaks, the webcam file's picture size. Each is only read;
/// one that is missing or unreadable is `None`.
fn read_editor(id: String, video: &std::path::Path) -> glint_app::editor::Loaded {
    use glint_core::schema::load;
    let paths = glint_core::layout::ClipPaths::for_video(video);
    let stem = video
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let edits = std::fs::read_to_string(video.with_file_name(glint_core::edits::file_name(&stem)))
        .ok()
        .and_then(|text| load::<glint_core::edits::EditList>(&text).ok())
        .map(|l| l.value);
    let peaks = std::fs::read(&paths.peaks)
        .ok()
        .and_then(|bytes| glint_core::peaks::decode(&bytes).ok());
    let webcam = std::fs::read_to_string(&paths.sidecar)
        .ok()
        .and_then(|text| load::<glint_core::sidecar::Sidecar>(&text).ok())
        .and_then(|l| l.value.webcam)
        .map(|w| (w.width, w.height))
        .filter(|_| paths.webcam.exists());
    glint_app::editor::Loaded {
        id,
        edits,
        peaks,
        webcam,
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

/// Frame-to-frame intervals while animating, logged now and then: the check that
/// the window draws at the display's refresh rate.
#[derive(Default)]
struct Pacing {
    last: Option<Instant>,
    intervals: Vec<f64>,
}

impl Pacing {
    /// One presented frame; `refresh_hz` is the display's, for the log.
    fn frame(&mut self, animating: bool, refresh_hz: Option<f64>) {
        let now = Instant::now();
        if animating && let Some(last) = self.last {
            self.intervals
                .push(now.duration_since(last).as_secs_f64() * 1000.0);
        }
        self.last = animating.then_some(now);
        if self.intervals.len() >= 240 {
            let mean = self.intervals.iter().sum::<f64>() / self.intervals.len() as f64;
            self.intervals.sort_by(f64::total_cmp);
            let pick = |p: f64| self.intervals[((self.intervals.len() - 1) as f64 * p) as usize];
            tracing::info!(
                frames = self.intervals.len(),
                refresh_hz = refresh_hz.unwrap_or(0.0),
                display_ms = refresh_hz.map_or(0.0, |hz| 1000.0 / hz),
                mean_ms = mean,
                p50_ms = pick(0.5),
                p99_ms = pick(0.99),
                max_ms = pick(1.0),
                "frame pacing while animating"
            );
            self.intervals.clear();
        }
    }
}

struct Shell {
    app: App,
    tokens: Tokens,
    fonts: Fonts,
    clock: SystemClock,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    layout: Layout,
    asks: Sender<Ask>,
    proxy: EventLoopProxy<UserEvent>,
    cues: Option<Cues>,
    mods: ModifiersState,
    previews: Option<glint_app::studio::PreviewPlan>,
    /// The meters show and the window has focus, so the line asks for levels.
    levels: bool,
    /// Studio or System shows, so the status lists the sources again.
    sources: bool,
    pacing: Pacing,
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
    /// The system fonts being loaded meanwhile.
    fonts_early: Option<std::thread::JoinHandle<Fonts>>,
    /// The first frame's scene and layout, built while the GPU was opening.
    prebuilt: Option<(glint_ui::scene::Scene, Layout)>,
    /// The pointer's shape as last set.
    shape: glint_app::pointer::Shape,
    /// The caps picked, to the one thread that writes them.
    caps: Option<Sender<(String, f64)>>,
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
    /// While only the sky moves: when to draw its next frame, at the ambient rate
    /// rather than the display's.
    ambient_tick: Option<Instant>,
}

fn theme_of(window: &Window) -> Theme {
    match window.theme() {
        Some(winit::window::Theme::Light) => Theme::Light,
        _ => Theme::Dark,
    }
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

    fn dispatch(&mut self, msg: Msg) {
        let now = self.clock.now();
        let cmds = self.app.update(msg, now, &self.layout, &self.tokens);
        self.relayout();
        for cmd in cmds {
            self.perform(cmd);
        }
        // What the screen now shows may need reading (thumbnails in view).
        for cmd in self.app.wants(&self.layout) {
            self.perform(cmd);
        }
        self.ask();
        self.set_shape();
        if let Some(window) = &self.window {
            window.request_redraw();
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
            Shape::Arrow => CursorIcon::Default,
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
        }
    }

    /// Asks the service for the live preview, the levels and the sources the window
    /// shows now, when that changed: after each message, and as the window is
    /// minimized or back.
    fn ask(&mut self) {
        // Away with the canvas frosted, no preview is asked for.
        let want =
            (self.app.tab == Tab::Studio && self.app.first_run.is_none() && self.app.canvas_runs())
                .then(|| self.app.preview_plan());
        if want != self.previews {
            self.previews = want;
            let _ = self.asks.send(Ask::Previews(want));
        }
        // Minimized, no meter shows: none is asked for, whatever the setting.
        let minimized = self
            .window
            .as_ref()
            .is_some_and(|w| w.is_minimized() == Some(true));
        let meters = self.app.wants_levels(&self.layout) && !minimized;
        if meters != self.levels {
            self.levels = meters;
            let _ = self.asks.send(Ask::Levels(meters));
        }
        // Only Studio's pickers and System's names read the sources: on Clips, or
        // minimized, the service lists none.
        let sources = matches!(self.app.tab, Tab::Studio | Tab::System) && !minimized;
        if sources != self.sources {
            self.sources = sources;
            let _ = self.asks.send(Ask::Sources(sources));
        }
    }

    fn save_cache(&self) {
        let cache = cache::Cache {
            status: self.app.status.clone(),
            profiles: self.app.profiles.clone(),
            first_run_done: self.app.first_run.is_none(),
            tab: self.app.tab,
        };
        if let Err(error) = cache::write(&cache::path(), &cache) {
            tracing::warn!(%error, "app cache not written");
        }
    }

    fn perform(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Ask(request) => {
                let _ = self.asks.send(Ask::Request(request));
            }
            Cmd::Cue(name) => {
                if let Some(cues) = &self.cues {
                    (cues.play)(name);
                }
            }
            Cmd::Close => {
                self.save_cache();
                std::process::exit(0);
            }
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
            Cmd::PickFolder => {
                let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
                let picked = platform::pick_folder(hwnd);
                self.dispatch(Msg::FolderPicked(picked));
            }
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
            Cmd::PickVideo => {
                let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
                let picked = platform::pick_video(hwnd);
                self.dispatch(Msg::VideoPicked(picked));
            }
            Cmd::PickSlides => {
                let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
                let picked = platform::pick_folder(hwnd);
                self.dispatch(Msg::SlidesPicked(picked));
            }
            Cmd::ListSlides(folder) => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-slides".into())
                    .spawn(move || {
                        let files = list_slides(&folder);
                        let _ = proxy.send_event(UserEvent::Share(Msg::Slides { folder, files }));
                    });
            }
            Cmd::PickImage => {
                let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
                let picked = platform::pick_image(hwnd);
                self.dispatch(Msg::ImagePicked(picked));
            }
            Cmd::LoadImage(path) => {
                let proxy = self.proxy.clone();
                let _ = std::thread::Builder::new()
                    .name("glint-image".into())
                    .spawn(move || {
                        let picture = std::fs::read(&path)
                            .ok()
                            .and_then(|bytes| glint_compose::images::Animation::decode(&bytes).ok())
                            .map(|a| {
                                let frame = a.frames[0].0.clone();
                                Picture {
                                    key: path.bytes().fold(0x1A6E_0000_u64, |h, b| {
                                        h.rotate_left(5) ^ u64::from(b)
                                    }),
                                    width: frame.width,
                                    height: frame.height,
                                    bgra: frame.data,
                                }
                            });
                        let _ = proxy.send_event(UserEvent::Image(path, picture));
                    });
            }
            Cmd::SetSaveHotkey(combo) => {
                if let Err(error) =
                    settings::set(&glint_core::paths::config_file(), "hotkeys", "save", &combo)
                {
                    tracing::warn!(%error, "save hotkey not written");
                }
            }
            Cmd::SetClipsFolder(folder) => {
                if let Err(error) = settings::set(
                    &glint_core::paths::config_file(),
                    "clips",
                    "folder",
                    &folder,
                ) {
                    tracing::warn!(%error, "clips folder not written");
                }
            }
            Cmd::SetOverlay(overlay) => {
                if let Err(error) =
                    settings::set_overlay(&glint_core::paths::config_file(), &overlay)
                {
                    tracing::warn!(%error, "overlay settings not written");
                }
            }
            Cmd::FirstRunDone => self.save_cache(),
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
                // One writer, in the order picked: a quick second pick is never
                // overwritten by the first still writing.
                let pick = (preset, size_mb);
                let pick = match &self.caps {
                    Some(tx) => tx.send(pick).err().map(|e| e.0),
                    None => Some(pick),
                };
                if let Some(pick) = pick {
                    let (tx, rx) = mpsc::channel();
                    let proxy = self.proxy.clone();
                    let spawned = std::thread::Builder::new()
                        .name("glint-presets".into())
                        .spawn(move || cap_writer(&rx, &proxy));
                    if spawned.is_ok() && tx.send(pick).is_ok() {
                        self.caps = Some(tx);
                    }
                }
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
            Cmd::CopyFile(path) => self.copy_file(&path),
            Cmd::Reveal(path) => reveal(path),
            Cmd::Send(path) => self.send(path),
            Cmd::SetSection(section) => {
                if let settings::Section::Sound(sound) = section.as_ref()
                    && let Some(cues) = &self.cues
                {
                    (cues.volume)(sound.master_volume.get());
                }
                if let Err(error) =
                    settings::set_section(&glint_core::paths::config_file(), &section)
                {
                    tracing::warn!(%error, table = section.table(), "settings not written");
                }
                // Switched on: check now, if a day has passed since the last ask.
                if let settings::Section::System(system) = section.as_ref() {
                    self.check_for_update(system.update_check);
                }
            }
            Cmd::PickExe(pick) => {
                let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
                let picked = platform::pick_program(hwnd);
                self.dispatch(Msg::ExePicked(pick, picked));
            }
            Cmd::SetStartup(on) => {
                if let Err(error) = platform::set_startup(on) {
                    tracing::warn!(%error, on, "start with Windows not changed");
                }
                self.dispatch(Msg::Startup(platform::startup()));
            }
            Cmd::OpenRelease => {
                if let Some(repo) = RELEASES.filter(|r| glint_core::update::valid_repo(r))
                    && let Err(error) = platform::open(&glint_core::update::page(repo))
                {
                    tracing::warn!(%error, "releases page not opened");
                }
            }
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
                let dir = glint_core::paths::log_dir();
                if let Err(error) = platform::open(&dir.to_string_lossy()) {
                    tracing::warn!(%error, "logs folder not opened");
                }
            }
        }
    }

    /// The update check: shows a newer release the last answer knew, and asks
    /// again on a thread of its own once a day has passed. Nothing at all while it is
    /// off or the build names no releases.
    fn check_for_update(&mut self, enabled: bool) {
        use glint_core::update;
        let current = env!("CARGO_PKG_VERSION");
        let state = read_update_state();
        let plan = update::plan(RELEASES, enabled, state.as_ref(), unix_now(), current);
        if plan.known.is_some() {
            self.dispatch(Msg::Newer(plan.known));
        }
        let Some(repo) = RELEASES.filter(|_| plan.ask) else {
            return;
        };
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("glint-update".into())
            .spawn(move || {
                let answer = ask_latest(repo);
                let next = update::after(state.as_ref(), unix_now(), answer.clone());
                let file = glint_core::paths::update_file();
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Ok(text) = serde_json::to_vec_pretty(&next)
                    && let Err(error) = glint_core::fsx::atomic_write(&file, &text)
                {
                    tracing::warn!(%error, "update check not remembered");
                }
                let newer = answer.filter(|tag| update::newer(tag, current));
                tracing::info!(newer = ?newer, "update check");
                if newer.is_some() {
                    let _ = proxy.send_event(UserEvent::Share(Msg::Newer(newer)));
                }
            });
    }

    /// Takes a webhook address from the clipboard and stores it in Credential
    /// Manager, if it is a Discord webhook's. The text is never logged: it may
    /// be the secret, or anything else the user copied.
    #[cfg(windows)]
    fn paste_webhook(&mut self) {
        let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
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
        self.dispatch(Msg::Pasted(taken));
        self.load_webhook();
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
                let stored = match glint_share::win::read_secret(glint_share::webhook::CREDENTIAL) {
                    Ok(found) => {
                        found.is_some_and(|url| glint_share::webhook::discord(&url).is_some())
                    }
                    Err(error) => {
                        tracing::warn!(%error, "webhook not read");
                        false
                    }
                };
                let _ = proxy.send_event(UserEvent::Share(Msg::Webhook(stored)));
            });
    }

    #[cfg(not(windows))]
    fn load_webhook(&mut self) {}

    /// Puts `path` on the clipboard as a file, owned by the window.
    #[cfg(windows)]
    fn copy_file(&mut self, path: &std::path::Path) {
        let hwnd = self.window.as_ref().map_or(0, |w| hwnd_of(w));
        let copied = glint_share::win::copy_files(hwnd, &[path.to_path_buf()]);
        if let Err(error) = &copied {
            tracing::warn!(%error, "not copied to the clipboard");
        }
        self.dispatch(Msg::Copied(copied.is_ok()));
    }

    #[cfg(not(windows))]
    fn copy_file(&mut self, _path: &std::path::Path) {
        self.dispatch(Msg::Copied(false));
    }

    /// Sends `path` to the stored webhook on a thread of its own. The
    /// address is read here and used only for this request; it is never logged.
    #[cfg(windows)]
    fn send(&mut self, path: std::path::PathBuf) {
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("glint-send".into())
            .spawn(move || {
                let sent = send_to_webhook(&path);
                if let Err(error) = &sent {
                    tracing::warn!(%error, "not sent to the webhook");
                }
                let _ = proxy.send_event(UserEvent::Share(Msg::Sent(sent.is_ok())));
            });
    }

    #[cfg(not(windows))]
    fn send(&mut self, _path: std::path::PathBuf) {
        self.dispatch(Msg::Sent(false));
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
        self.read_strip(
            "glint-film",
            video,
            fit,
            usize::MAX,
            0x0F11,
            move |at, picture| UserEvent::Film(from.clone(), at, picture),
        );
    }

    /// Reads a few moments of a clip, spread over it, each fitted inside its card's
    /// picture, for Clips' hover scrub; the file is only read.
    #[cfg(windows)]
    fn load_moments(&mut self, id: String, video: std::path::PathBuf, fit: (f64, f64)) {
        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
        let px = |v: f64| (v * scale).round().max(1.0) as u32;
        let most = glint_app::scrub::MOMENTS;
        self.read_strip(
            "glint-moments",
            video,
            (px(fit.0), px(fit.1)),
            most,
            0x5C2B,
            move |at, picture| UserEvent::Moment(id.clone(), at, picture),
        );
    }

    /// Reads up to `most` keyframes of `video` on a thread of its own with a device
    /// of its own, each fitted inside `fit` physical px and keyed apart by `salt`,
    /// handing each to the app as `event` makes it; the file is only read.
    #[cfg(windows)]
    fn read_strip(
        &self,
        name: &str,
        video: std::path::PathBuf,
        fit: (u32, u32),
        most: usize,
        salt: u64,
        event: impl Fn(u64, Picture) -> UserEvent + Send + 'static,
    ) {
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let device = match glint_capture::d3d::create_device() {
                    Ok(device) => device,
                    Err(error) => {
                        tracing::warn!(%error, "no device for a strip of pictures");
                        return;
                    }
                };
                let base = thumb_key(&video.to_string_lossy()) ^ (salt << 48);
                let result =
                    glint_editor::win::filmstrip(device, &video, fit, most, &mut |at, bgra| {
                        let picture = Picture {
                            key: base ^ at,
                            width: bgra.width,
                            height: bgra.height,
                            bgra: bgra.data,
                        };
                        proxy.send_event(event(at, picture)).is_ok()
                    });
                if let Err(error) = result {
                    tracing::warn!(%error, "strip of pictures not read");
                }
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
                self.player = None;
                self.other = None;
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
                self.player = None;
                self.other = None;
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
                // Without a second decoder, the first seeks as at any cut.
                if self.other.is_some() {
                    std::mem::swap(&mut self.player, &mut self.other);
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
        let (Some(engine), Some(gfx)) = (self.player.as_mut(), self.gfx.as_mut()) else {
            return false;
        };
        let handed = (
            engine.handed(),
            self.other.as_ref().and_then(|o| o.handed()),
        );
        let position = self.app.source_position(now);
        if let (Some(other), Some(at)) = (self.other.as_mut(), self.app.other_position(now))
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

    fn draw(&mut self) {
        if let Some(fonts) = self.fonts_early.take().and_then(|h| h.join().ok()) {
            self.fonts = fonts;
            self.shown = None;
        }
        let size = self.logical_size();
        if self.window.is_none() || self.gfx.is_none() {
            return;
        }
        let now = self.clock.now();
        let cmds = self.app.frame(now, &self.tokens);
        for cmd in cmds {
            self.perform(cmd);
        }
        let new_video = self.player_frame(now);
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
            return;
        }
        self.hidden_tick = None;
        let (Some(window), Some(gfx)) = (self.window.clone(), self.gfx.as_mut()) else {
            return;
        };
        let scale = window.scale_factor() as f32;
        let theme = theme_of(&window);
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
            self.schedule(animating, now);
            return;
        }
        let texture = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                self.shown = None;
                window.request_redraw();
                return;
            }
            _ => return,
        };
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
        };
        mark("first surface texture");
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
        window.pre_present_notify();
        gfx.gpu.queue.present(texture);
        let [(scene, _)] = scenes;
        self.shown = Some(scene);
        let refresh = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map(|mhz| f64::from(mhz) / 1000.0);
        self.pacing.frame(animating, refresh);
        if !self.painted {
            self.painted = true;
            tracing::info!(
                ms = self.started.elapsed().as_secs_f64() * 1000.0,
                tab = ?self.app.tab,
                clips = self.app.clips.index.entries.len(),
                "first frame"
            );
        }
        self.schedule(animating, now);
    }

    /// After a frame, presented or standing: when the next is drawn.
    fn schedule(&mut self, animating: bool, now: glint_core::clock::Timestamp) {
        // A slideshow changes on its own: drawn then, though nothing else moves.
        self.slide_tick = (!animating)
            .then(|| self.app.slides_due(now))
            .flatten()
            .map(|due| Instant::now() + due);
        if animating {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            self.ambient_tick = None;
        } else {
            self.ambient_tick = self.app.ambient_frames(now, &self.tokens).then(|| {
                Instant::now()
                    + std::time::Duration::from_secs_f64(1.0 / self.tokens.sky.ambient_fps)
            });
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

fn start_gpu(started: Instant) -> Option<Early> {
    std::thread::Builder::new()
        .name("glint-gpu".into())
        .spawn(move || {
            let gpu = Gpu::new(Gpu::instance(), None).map_err(|e| e.to_string())?;
            let device_ms = started.elapsed().as_secs_f64() * 1000.0;
            let renderer = Renderer::new(&gpu, LIKELY_FORMAT);
            Ok((gpu, renderer, device_ms))
        })
        .ok()
}

/// The system fonts, loaded and used once at every size and weight the window
/// draws text in, on a thread of their own: the first use of each face reads it
/// from disk, which held the first frame back by about 60 ms.
fn start_fonts(tokens: &Tokens) -> Option<std::thread::JoinHandle<Fonts>> {
    let t = tokens.type_;
    std::thread::Builder::new()
        .name("glint-fonts".into())
        .spawn(move || {
            let mut fonts = Fonts::with_system();
            for size in [t.label, t.body, t.title] {
                for weight in [Weight::Regular, Weight::SemiBold, Weight::SemiBold] {
                    let _ = fonts.layout(
                        "Roblox 0:30 2026-12-01 Ag",
                        size as f32,
                        weight,
                        t.line as f32,
                        1.0,
                    );
                }
            }
            fonts
        })
        .ok()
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
        _ => (
            Gpu::new(Gpu::instance(), None).map_err(|e| e.to_string())?,
            None,
        ),
    };
    let surface = gpu
        .instance
        .create_surface(window.clone())
        .map_err(|e| e.to_string())?;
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
fn window_icon(tokens: &Tokens, size: u32) -> Option<winit::window::Icon> {
    let pixmap = glint_ui::identity::app_icon(tokens, size)?;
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
        let [min_w, min_h] = self.tokens.layout.window_min;
        let attributes = Window::default_attributes()
            .with_title(glint_ui::strings::APP_NAME)
            .with_window_icon(window_icon(&self.tokens, ICON_SMALL))
            .with_decorations(false)
            .with_min_inner_size(LogicalSize::new(min_w, min_h))
            .with_inner_size(LogicalSize::new(min_w * 1.4, min_h * 1.4));
        // The taskbar and Alt+Tab show the large icon.
        #[cfg(windows)]
        let attributes = {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes
                .with_taskbar_icon(window_icon(&self.tokens, ICON_LARGE))
                // The service finds the window by it, to close it when Glint quits.
                .with_class_name(glint_core::ipc::APP_WINDOW_CLASS)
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
            self.fonts = fonts;
        }
        self.window = Some(window.clone());
        self.relayout();
        let now = self.clock.now();
        let scene = view::view(
            &self.app,
            &self.layout,
            now,
            &self.tokens,
            theme_of(&window),
            window.scale_factor() as f32,
            &mut self.fonts,
        );
        self.prebuilt = Some((scene, self.layout.clone()));
        at("first scene built ahead");
        match open_gfx(window.clone(), self.early.take(), self.started) {
            Ok(gfx) => {
                at("gpu and renderer");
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
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.save_cache();
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(gfx) = self.gfx.as_mut() {
                    gfx.config.width = size.width.max(1);
                    gfx.config.height = size.height.max(1);
                    gfx.surface.configure(&gfx.gpu.device, &gfx.config);
                }
                self.shown = None;
                self.relayout();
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
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::Focused(focused) => {
                self.dispatch(Msg::Focused(focused));
                // Gaining focus starts the sky again; losing it, the last frame stays.
                if focused && let Some(w) = &self.window {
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
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                self.dispatch(Msg::Pointer(position.x / scale, position.y / scale));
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
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, lines) => {
                        -f64::from(lines) * self.tokens.layout.row * glint_app::app::WHEEL_ROWS
                    }
                    MouseScrollDelta::PixelDelta(p) => {
                        let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
                        -p.y / scale
                    }
                };
                // A wheel's notches glide; a touchpad's fine steps follow the
                // fingers.
                match delta {
                    MouseScrollDelta::LineDelta(..) => self.dispatch(Msg::Wheel(dy)),
                    MouseScrollDelta::PixelDelta(_) => self.dispatch(Msg::Scroll(dy)),
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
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
                if let Some(key) = key_of(code) {
                    let m = self.mods;
                    let mods = Mods {
                        ctrl: m.control_key(),
                        alt: m.alt_key(),
                        shift: m.shift_key(),
                        win: m.super_key(),
                    };
                    self.dispatch(Msg::Key(key, mods));
                }
            }
            _ => {}
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        let msg = match event {
            UserEvent::News(News::Connected(up)) => {
                if up == self.app.connected {
                    return;
                }
                Msg::Connected(up)
            }
            UserEvent::News(News::Answer(request, response)) => match (request, response) {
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
                (_, Response::Levels(levels)) => Msg::Levels(levels),
                (Request::SetProfile(_), answer) => Msg::Answer(answer),
                (Request::Export { .. } | Request::Share { .. }, answer) => {
                    Msg::ExportAnswer(answer)
                }
                (Request::SaveEdits { id, .. }, Response::Failed(failure)) => {
                    tracing::warn!(clip = %id, ?failure, "edit list not saved");
                    return;
                }
                _ => return,
            },
            UserEvent::Reference(exe, picture) => Msg::Reference(exe, picture),
            UserEvent::Image(path, picture) => Msg::Image(path, picture),
            UserEvent::Thumb(key, picture) => Msg::Thumb(key, picture),
            UserEvent::Editor(loaded) => Msg::EditorLoaded(loaded),
            UserEvent::Film(from, at, picture) => Msg::Film(from, at, picture),
            UserEvent::Moment(id, at, picture) => Msg::Moment(id, at, picture),
            UserEvent::Share(msg) => msg,
            UserEvent::Settings => Msg::Reduced(platform::reduced_motion()),
            UserEvent::Show(glint_core::ipc::Show::Clips) => Msg::Show(Tab::Clips),
            // Already in front, as it was.
            UserEvent::Show(glint_core::ipc::Show::AsItWas) => return,
        };
        self.dispatch(msg);
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        // The minimized step's timer: run it (draw returns before drawing).
        if matches!(cause, StartCause::ResumeTimeReached { .. }) && self.hidden_tick.is_some() {
            self.draw();
        }
        // The sky's next frame is due, or a slideshow's change: draw it like any other.
        let due = |tick: Option<Instant>| tick.is_some_and(|at| Instant::now() >= at);
        if matches!(cause, StartCause::ResumeTimeReached { .. })
            && (due(self.ambient_tick) || due(self.slide_tick))
        {
            self.ambient_tick = None;
            self.slide_tick = None;
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let soonest = [self.ambient_tick, self.slide_tick]
            .into_iter()
            .flatten()
            .min();
        event_loop.set_control_flow(match self.hidden_tick.or(soonest) {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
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
        Box::new(move |rate| {
            let mut tokens = tokens.clone();
            tokens.sfx.sample_rate = rate;
            tokens
                .sfx
                .cue
                .iter()
                .map(|(name, cue)| {
                    let rendered = glint_ui::sfx::render(&tokens, cue);
                    (name.clone(), Arc::from(rendered.samples))
                })
                .collect()
        }),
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
    let clock = SystemClock::new();
    let tokens = Tokens::builtin();
    let fonts_early = start_fonts(&tokens);
    let config = std::fs::read_to_string(glint_core::paths::config_file())
        .ok()
        .and_then(|text| glint_core::schema::load::<glint_core::config::Config>(&text).ok())
        .map(|loaded| loaded.value)
        .unwrap_or_default();
    let cached = cache::read(&cache::path()).unwrap_or_default();
    // A config file means first run was done (or set up by hand), even when the
    // cache is gone or from an older Glint.
    let configured = glint_core::paths::config_file().exists();
    let mut app = App::new(
        cached.status,
        cached.profiles,
        !(cached.first_run_done || configured),
        clock.now(),
    );
    app.tab = if show == glint_core::ipc::Show::Clips {
        Tab::Clips
    } else {
        cached.tab
    };
    app.reduced = platform::reduced_motion();
    // Every launch opens on the intro; it starts on the first frame drawn.
    app.begin_intro();
    app.hotkey.clone_from(&config.hotkeys.save);
    app.overlay = config.clone().sanitized().overlay;
    app.config = config.clone().sanitized();
    app.studio.config_height = app.config.encode.height;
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

    let proxy = event_loop.create_proxy();
    let (asks, asked) = mpsc::channel();
    let news_proxy = proxy.clone();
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
    let mut shell = Shell {
        app,
        cues: cue_player(shared_clock, &tokens, config.sound.master_volume.get()),
        tokens,
        // A stand-in until the warmed fonts arrive, before the first frame.
        fonts: Fonts::embedded(),
        fonts_early,
        prebuilt: None,
        shape: glint_app::pointer::Shape::Arrow,
        caps: None,
        clock,
        window: None,
        gfx: None,
        layout: Layout::default(),
        asks,
        proxy,
        mods: ModifiersState::empty(),
        previews: None,
        levels: false,
        sources: false,
        pacing: Pacing::default(),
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
        ambient_tick: None,
        early,
    };
    let check = shell.app.config.system.update_check;
    shell.check_for_update(check);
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
