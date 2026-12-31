//! The Windows [`Platform`]: Graphics Capture into AMF on one D3D11 device, hotkeys
//! and the tray through the shell window, Explorer for folders.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use glint_capture::wgc::{Target, Wgc};
use glint_compose::d3d11::D3d11Compositor;
use glint_compose::{Composed, Stage};
use glint_core::clock::Clock;
use glint_core::config::{CaptureMode, Config, Look, Overlay as OverlaySettings, Priority};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::hotkey::Hotkey;
use glint_core::ipc::{EncoderOffer, HotkeyAction, Show};
use glint_core::profiles::Profile;
use glint_core::ring::RingBuffer;
use glint_editor::ExportError;
use glint_editor::win::WinBackend;
use glint_encode::Settings;
use glint_encode::gpu;
use glint_overlay::board::Action;
use glint_overlay::window::{Command, OverlayHandle, system_reduced_motion};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Shell::{FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, PostMessageW, SendMessageW, WM_CLOSE,
};
use windows::core::HSTRING;

use glint_audio::capture::Capture;
use glint_capture::CaptureSource;
use glint_capture::apart::Apart;
use glint_capture::camera::Camera;
use glint_core::audio_ring::AudioRing;
use glint_core::config::{Encode, EncoderChoice, Webcam};
use glint_core::media::Codec;
use glint_encode::mf::MfAac;
use glint_encode::upload::Upload;
use std::time::Duration;

use crate::audio::{self, AudioHandle, Track};
use crate::pipeline::{Pace, Pipeline, PipelineError, PipelineHandle, spawn};
use crate::service::{
    AudioTarget, Event, Exporter, FreeSpace, MainDisplay, Platform, RunningApp, TrackSpec,
    TrayState, Usage, Window, forward,
};
use crate::webcam::{self, Camera as Recording, Leaving, WebcamHandle};
use crate::win::detect;
use crate::win::gpu::EncoderLoad;
use crate::win::shell::{Shared, WM_HOTKEYS, WM_OVERLAY_RETARGET, WM_SET_TRAY};

/// The platform, held by the control thread.
pub struct WindowsPlatform {
    hwnd: isize,
    shared: Arc<Shared>,
    clock: Arc<dyn Clock>,
    /// The overlay thread, while the overlay is on.
    overlay: Option<OverlayHandle>,
    /// The captured game's monitor, for an overlay started later.
    monitor: isize,
    /// The theme and the font, for the same.
    look: Look,
    /// The GPU counters for the encoder's load: opened on the first reading;
    /// `Some(None)` when they cannot be.
    encoder_load: Option<Option<EncoderLoad>>,
    /// The apps with a window, as last listed and when, and their names
    /// by executable path, each read from its file once.
    app_windows: Mutex<AppWindows>,
    /// The video capture devices as last listed, and when.
    devices: Arc<Mutex<Devices>>,
    /// The audio inputs as last listed, and when.
    inputs: Arc<Mutex<Devices>>,
    /// The apps with sound open as last listed, and when.
    sounding: Arc<Mutex<Sounding>>,
}

/// The apps with sound open, listed at most every [`SOUNDING_EVERY`] on a thread of
/// their own: the audio devices need COM's free-threaded apartment, and can be slow
/// to answer while one wakes. Names by executable path, each read once.
#[derive(Default)]
struct Sounding {
    listed: Option<(
        glint_core::clock::Timestamp,
        Vec<glint_core::ipc::AppWindow>,
    )>,
    listing: bool,
    names: std::collections::HashMap<String, String>,
}

/// How long a list of the apps with sound open stands.
const SOUNDING_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// Devices by name (the video capture devices, or the audio inputs), listed at
/// most every [`DEVICES_EVERY`] on a thread of their own: Windows can take a while
/// to answer, and needs COM on the thread that asks.
#[derive(Default)]
struct Devices {
    listed: Option<(glint_core::clock::Timestamp, Vec<String>)>,
    listing: bool,
}

/// How long a list of the video capture devices, or of the audio inputs, stands.
const DEVICES_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// Lists `slot`'s devices again with `list`, on a thread named `name`, when its
/// list is older than [`DEVICES_EVERY`] and none is being made.
fn relist(
    slot: &Arc<Mutex<Devices>>,
    clock: &Arc<dyn Clock>,
    name: &str,
    list: fn() -> Vec<String>,
) {
    let Ok(mut devices) = slot.lock() else {
        return;
    };
    let now = clock.now();
    let stale = devices
        .listed
        .as_ref()
        .is_none_or(|(at, _)| now.saturating_since(*at) >= DEVICES_EVERY);
    if stale && !devices.listing {
        devices.listing = true;
        let (slot, clock) = (Arc::clone(slot), Arc::clone(clock));
        let lister = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let names = list();
                if let Ok(mut devices) = slot.lock() {
                    devices.listed = Some((clock.now(), names));
                    devices.listing = false;
                }
            });
        if lister.is_err() {
            devices.listing = false;
        }
    }
}

/// The names `slot` last listed; none before its first list.
fn listed(slot: &Mutex<Devices>) -> Vec<String> {
    slot.lock()
        .ok()
        .and_then(|d| d.listed.as_ref().map(|(_, names)| names.clone()))
        .unwrap_or_default()
}

/// The apps with a window, listed at most every [`WINDOWS_EVERY`]: the status asks
/// four times a second, and the list changes when an app opens or closes.
#[derive(Default)]
struct AppWindows {
    listed: Option<(
        glint_core::clock::Timestamp,
        Vec<glint_core::ipc::AppWindow>,
    )>,
    names: std::collections::HashMap<String, String>,
}

/// How long a list of the apps with a window stands.
const WINDOWS_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

impl WindowsPlatform {
    /// A platform talking to the shell window `hwnd`.
    pub fn new(hwnd: HWND, shared: Arc<Shared>, clock: Arc<dyn Clock>) -> Self {
        // The encoders, listed once off this thread: Media Foundation needs COM on
        // the thread that asks, and the status never waits on them.
        let _ = std::thread::Builder::new()
            .name("glint-encoders".into())
            .spawn(|| gpu::built_in().len());
        Self {
            hwnd: hwnd.0 as isize,
            shared,
            clock,
            overlay: None,
            monitor: 0,
            look: Look::default(),
            encoder_load: None,
            app_windows: Mutex::default(),
            devices: Arc::default(),
            inputs: Arc::default(),
            sounding: Arc::default(),
        }
    }

    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut std::ffi::c_void)
    }
    /// The apps with a window listed again when the list is older than
    /// [`WINDOWS_EVERY`], here (quick enough for the status to wait on).
    fn list_windows(&self) {
        let Ok(mut apps) = self.app_windows.lock() else {
            return;
        };
        let now = self.clock.now();
        if apps
            .listed
            .as_ref()
            .is_none_or(|(at, _)| now.saturating_since(*at) >= WINDOWS_EVERY)
        {
            let list = detect::apps_with_windows(&mut apps.names);
            apps.listed = Some((now, list));
        }
    }

    /// The apps with sound open listed again on a thread of their own when the list
    /// is older than [`SOUNDING_EVERY`]: it arrives for a later status.
    fn list_sounding(&self) {
        let Ok(mut sounding) = self.sounding.lock() else {
            return;
        };
        let now = self.clock.now();
        let stale = sounding
            .listed
            .as_ref()
            .is_none_or(|(at, _)| now.saturating_since(*at) >= SOUNDING_EVERY);
        if stale && !sounding.listing {
            sounding.listing = true;
            let (slot, clock) = (Arc::clone(&self.sounding), Arc::clone(&self.clock));
            let lister = std::thread::Builder::new()
                .name("glint-sounding".into())
                .spawn(move || {
                    let pids = glint_audio::capture::sounding();
                    if let Ok(mut sounding) = slot.lock() {
                        let list = detect::apps_of(&pids, &mut sounding.names);
                        sounding.listed = Some((clock.now(), list));
                        sounding.listing = false;
                    }
                });
            if lister.is_err() {
                sounding.listing = false;
            }
        }
    }

    /// The video capture devices and the audio inputs, each listed again on a
    /// thread of its own when its list is older than [`DEVICES_EVERY`]: it arrives
    /// for a later status.
    fn list_devices(&self) {
        relist(
            &self.devices,
            &self.clock,
            "glint-devices",
            glint_capture::camera::cameras,
        );
        relist(
            &self.inputs,
            &self.clock,
            "glint-inputs",
            glint_audio::capture::inputs,
        );
    }
}

/// Shows `clip` selected in Explorer (the overlay's card, clicked).
fn reveal(clip: &str) {
    super::open::open("explorer.exe", &format!("/select,\"{clip}\""));
}

/// The user's Videos folder joined with `Glint`, the default clip root.
pub fn videos_root() -> PathBuf {
    // SAFETY: the returned string is freed with CoTaskMemFree after copying.
    let videos = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None)
            .ok()
            .map(|p| {
                let path = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0.cast()));
                path
            })
    };
    let videos = videos
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| glint_core::paths::data_dir().join("Videos"));
    glint_core::layout::default_root(&videos)
}

impl Platform for WindowsPlatform {
    fn start_pipeline(
        &mut self,
        id: u64,
        target: &Window,
        config: &Config,
        profile: &Profile,
        held: Option<u32>,
        stage: Arc<Stage>,
        ring: Arc<Mutex<RingBuffer>>,
        events: Sender<Event>,
    ) -> PipelineHandle {
        // The desktop has no window: it is the main display.
        let monitor = if target.is_desktop() {
            detect::monitor_named("").unwrap_or(target.monitor)
        } else {
            target.monitor
        };
        self.overlay_display(monitor);
        let capture_target = match config.capture.mode {
            CaptureMode::Window if !target.is_desktop() => Target::Window(target.handle),
            CaptureMode::Window | CaptureMode::Monitor => Target::Monitor(monitor),
        };
        let cursor = config.capture.cursor;
        let game = target.game();
        let game_shown = target.shows_game(config.capture.desktop);
        let encode = config.encode.clone();
        let output = profile.output;
        let displays = detect::displays();
        // The display captured, by the names a scene's display source may give it.
        let captured = displays
            .iter()
            .filter(|(at, _)| capture_target == Target::Monitor(*at))
            .flat_map(|(_, d)| {
                let main = d.primary.then(String::new);
                [Some(d.name.clone()), main].into_iter().flatten()
            })
            .filter_map(|name| glint_core::scene::Source::display(name).capture_key())
            .collect();
        let displays: Vec<_> = displays.into_iter().map(|(_, d)| d).collect();
        let canvas = glint_core::profiles::canvas(&displays);
        let refresh = detect::refresh_rate(monitor);
        let clock = Arc::clone(&self.clock);
        let pace = Pace::RealTime(Arc::clone(&clock));
        spawn(
            id,
            pace,
            move || {
                // SAFETY: initializes WinRT for this thread; already-initialized is fine.
                let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
                let device = glint_capture::d3d::create_device()?;
                let output = output.with_defaults(encode.height, encode.fps);
                let asked = output.rate(encode.fps);
                let fps = glint_core::profiles::recording_rate(asked, refresh, held);
                let capture = Wgc::start(&device, capture_target, cursor, fps, Arc::clone(&clock))?;
                let (w, h) = capture.size();
                if w < 16 || h < 16 {
                    return Err(PipelineError::Start(format!("source is {w}x{h}")));
                }
                // The profile's size against the main display, or the frame the buffer
                // holds, so a restart or the next game continues the buffer whatever
                // the window's size.
                let held = ring.lock().ok().and_then(|r| r.held_size());
                let canvas = glint_core::profiles::recording_canvas(canvas, held, (w, h));
                let (ow, oh, _) = output.resolve(canvas, encode.fps);
                let settings = Settings::from_config(&encode, ow, oh, fps);
                let encoder = gpu::open(&device, encode.encoder, settings)?;
                // Windows' own encoder works on this thread, for milliseconds a frame,
                // and x264 has each picture copied for it: that is not to be taken from
                // a game.
                if encoder.on_the_card() {
                    super::priority::go_ahead();
                }
                // The size it takes, which may be smaller: a frame of another never
                // fits it.
                let taken = encoder.settings();
                let compositor = D3d11Compositor::new(&device)
                    .map_err(|e| PipelineError::Start(e.to_string()))?
                    .with_filter(encode.filter);
                let arrival = Arc::clone(&clock);
                let source = Composed::new(capture, compositor, stage, (taken.width, taken.height))
                    .with_game_shown(game_shown)
                    .holding(captured)
                    .with_captures(open_captures(&device, cursor, fps, &clock), clock);
                Ok(Pipeline::new(source, encoder, ring, game, arrival))
            },
            forward(events, Event::Pipeline),
        )
    }

    fn start_audio(
        &mut self,
        id: u64,
        spec: &TrackSpec,
        ring: Arc<Mutex<AudioRing>>,
        outlets: &audio::Outlets,
        events: Sender<Event>,
    ) -> AudioHandle {
        let clock = Arc::clone(&self.clock);
        let source_clock = Arc::clone(&clock);
        let target = spec.target.clone();
        let bitrate = spec.bitrate;
        let news = forward(events, Event::Audio);
        if let AudioTarget::Mix(sources) = target {
            return audio::spawn_mix(
                id,
                clock,
                sources,
                Arc::clone(outlets),
                ring,
                move || MfAac::new(bitrate).map_err(|e| e.to_string()),
                news,
            );
        }
        audio::spawn(
            id,
            clock.now(),
            clock,
            &spec.strip,
            ring,
            audio::outlet(outlets, &spec.key),
            move || {
                let source = match target {
                    AudioTarget::ProcessTree(pid) => Capture::process_tree(pid, source_clock),
                    // Not the service's own cues: they are not the desktop's.
                    AudioTarget::Everything => Capture::all_but(std::process::id(), source_clock),
                    AudioTarget::Input(device) => Capture::input(&device, source_clock),
                    AudioTarget::Mix(_) => return Err("a mix has no device".into()),
                }
                .map_err(|e| e.to_string())?;
                let encoder = MfAac::new(bitrate).map_err(|e| e.to_string())?;
                super::priority::go_ahead();
                Ok(Track { source, encoder })
            },
            news,
        )
    }

    fn start_webcam(
        &mut self,
        id: u64,
        webcam: &Webcam,
        ring: Arc<Mutex<RingBuffer>>,
        stage: Arc<Stage>,
        after: Option<Leaving>,
        events: Sender<Event>,
    ) -> WebcamHandle {
        let clock = Arc::clone(&self.clock);
        let wanted = webcam.clone();
        webcam::spawn(
            id,
            ring,
            stage,
            after,
            move |opening| {
                let names = glint_capture::camera::cameras();
                let camera = glint_core::config::pick_camera(&wanted.device, &names)
                    .map(|i| names[i].clone());
                opening(camera)?;
                let source = Camera::open(
                    &wanted.device,
                    wanted.width,
                    wanted.height,
                    wanted.fps,
                    Arc::clone(&clock),
                )
                .map_err(|e| e.to_string())?;
                let (w, h, fps) = source.mode();
                let name = source.describe();
                let open = || {
                    // The raw camera file is H.264: it plays anywhere.
                    let encode = Encode {
                        codec: Codec::H264,
                        ..Encode::default()
                    };
                    let settings = Settings::from_config(&encode, w & !1, h & !1, fps);
                    let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
                    // Glint's pick, not the game's choice: the camera's file is H.264
                    // on whichever encoder opens.
                    gpu::open(&device, EncoderChoice::Auto, settings)
                        .and_then(|inner| Upload::new(&device, inner))
                        .map_err(|e| e.to_string())
                };
                let encoder = wanted.separate.then(open).transpose()?;
                Ok(Recording {
                    source,
                    encoder,
                    device: name,
                    keyframe: Duration::from_secs(1),
                    clock,
                })
            },
            forward(events, Event::Webcam),
        )
    }

    fn running_apps(&self, exes: &[String]) -> Vec<RunningApp> {
        // The names the windows list keeps: read from each program once.
        let Ok(mut apps) = self.app_windows.lock() else {
            return Vec::new();
        };
        detect::running_apps(exes, &mut apps.names)
    }
    fn register_hotkeys(&mut self, wanted: &[(HotkeyAction, Hotkey)]) -> Vec<bool> {
        if let Ok(mut w) = self.shared.wanted.lock() {
            *w = wanted.to_vec();
        }
        // SAFETY: a synchronous message to the shell window, which registers the keys
        // on its own thread (hotkeys belong to the registering thread's queue).
        unsafe { SendMessageW(self.hwnd(), WM_HOTKEYS, Some(WPARAM(0)), Some(LPARAM(0))) };
        self.shared
            .granted
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    fn set_tray(&mut self, state: TrayState) {
        if let Ok(mut t) = self.shared.tray.lock() {
            *t = Some(state);
        }
        // SAFETY: posts to our own window; the shell reads the state when it runs.
        let _ = unsafe { PostMessageW(Some(self.hwnd()), WM_SET_TRAY, WPARAM(0), LPARAM(0)) };
    }

    fn priority(&mut self, priority: Priority) {
        super::priority::set(priority);
    }

    fn open_folder(&mut self, path: &Path) {
        super::open::open(path, "");
    }

    fn copy_file(&mut self, path: PathBuf) {
        let owner = self.hwnd;
        // On a thread of its own: a program that hung after it copied something holds
        // whoever asks for the clipboard.
        let _ = std::thread::Builder::new()
            .name("glint-clipboard".into())
            .spawn(move || {
                if let Err(error) = glint_share::win::copy_files(owner, &[path]) {
                    tracing::warn!(%error, "the clip is not on the clipboard");
                }
            });
    }

    fn open_app(&mut self, show: Show) {
        // The app sits beside the service. One started while another is open hands
        // `show` to it and ends.
        let Some(app) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("glint-app.exe")))
        else {
            return;
        };
        let started = std::process::Command::new(&app)
            .args(show.args())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match started {
            // The tray's click let the service take the foreground; it passes that
            // on, so the app's window comes to the front.
            Ok(child) => {
                // SAFETY: a plain call with the new process's id.
                let _ = unsafe { AllowSetForegroundWindow(child.id()) };
            }
            Err(error) => tracing::warn!(%error, path = %app.display(), "the app did not start"),
        }
    }

    fn default_clips_root(&self) -> PathBuf {
        videos_root()
    }

    fn last_clips_root(&self) -> PathBuf {
        glint_core::paths::data_dir()
    }

    fn profiles_path(&self) -> PathBuf {
        glint_core::paths::profiles_file()
    }

    fn library_file(&self) -> PathBuf {
        glint_core::paths::library_file()
    }

    fn reference_dir(&self) -> PathBuf {
        glint_core::paths::reference_dir()
    }

    fn overlay(&mut self, event: OverlayEvent) {
        if let Some(overlay) = &self.overlay {
            overlay.send(Command::Event(event));
        }
    }

    fn look(&mut self, look: &Look) {
        self.look = look.clone();
        glint_overlay::tray_window::wear(look);
        if let Some(overlay) = &self.overlay {
            overlay.send(Command::Look(Box::new(look.clone())));
        }
    }

    fn overlay_settings(&mut self, settings: &OverlaySettings, reduced: Option<bool>) {
        if !settings.enabled {
            // Off: no thread, no window.
            self.overlay = None;
            return;
        }
        let reduced = reduced.unwrap_or_else(system_reduced_motion);
        if let Some(overlay) = &self.overlay {
            overlay.send(Command::Settings(Box::new(settings.clone()), reduced));
        } else {
            // A click on the overlay: retarget goes through the shell
            // window, as the hotkey does, so it sees the focused window too.
            let shell = self.hwnd;
            let on_action = Box::new(move |action: Action| match action {
                Action::Retarget => {
                    // SAFETY: posts to the shell window, which lives as long as
                    // the service.
                    let _ = unsafe {
                        PostMessageW(
                            Some(HWND(shell as *mut std::ffi::c_void)),
                            WM_OVERLAY_RETARGET,
                            WPARAM(0),
                            LPARAM(0),
                        )
                    };
                }
                Action::Reveal(clip) => reveal(&clip),
            });
            self.overlay = OverlayHandle::start(
                self.look.clone(),
                Arc::clone(&self.clock),
                settings.clone(),
                reduced,
                on_action,
            );
            if let Some(overlay) = &self.overlay {
                overlay.send(Command::Monitor(self.monitor));
            } else {
                tracing::warn!("overlay did not start");
            }
        }
    }

    fn overlay_hud(&mut self, hud: Option<Hud>) {
        if let Some(overlay) = &self.overlay {
            overlay.send(Command::Hud(hud));
        }
    }

    fn overlay_display(&mut self, monitor: isize) {
        self.monitor = monitor;
        if let Some(overlay) = &self.overlay {
            overlay.send(Command::Monitor(monitor));
        }
    }

    fn encoder_load(&mut self) -> Option<f32> {
        let counters = self.encoder_load.get_or_insert_with(|| {
            let opened = EncoderLoad::open();
            if opened.is_none() {
                tracing::warn!("GPU engine counters unavailable: no encoder load");
            }
            opened
        });
        counters.as_mut().and_then(EncoderLoad::read)
    }

    fn recycler(&self) -> crate::library::Recycler {
        Arc::new(crate::win::recycle::recycle)
    }

    fn disk_free(&self) -> FreeSpace {
        // The clip folder may not exist yet: ask about the nearest folder that does.
        Box::new(|path| super::disk::free_bytes(path.ancestors().find(|p| p.is_dir())?))
    }

    fn is_alive(&self, target: &Window) -> bool {
        detect::is_alive(target)
    }

    fn displays(&self) -> Vec<glint_core::ipc::Display> {
        let mut displays = detect::displays();
        // The overlay's display: the captured game's, else the main one, as the
        // overlay places itself. The main one is listed first.
        let at = displays
            .iter()
            .position(|(handle, _)| *handle == self.monitor && self.monitor != 0)
            .unwrap_or(0);
        if let Some((_, d)) = displays.get_mut(at) {
            d.overlay = true;
        }
        displays.into_iter().map(|(_, d)| d).collect()
    }

    fn main_display(&self) -> Option<MainDisplay> {
        detect::main_display()
    }

    fn encoders(&self) -> Vec<EncoderOffer> {
        // The search for an x264 runs programs of the user's: only once a window is
        // open to list it, or where it records.
        static SEARCH: std::sync::Once = std::sync::Once::new();
        SEARCH.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("glint-x264".into())
                .spawn(|| gpu::offers().len());
        });
        gpu::listed().to_vec()
    }

    fn list_sources(&self) {
        self.list_windows();
        self.list_sounding();
        self.list_devices();
    }

    fn devices(&self) -> Vec<String> {
        listed(&self.devices)
    }

    fn inputs(&self) -> Vec<String> {
        listed(&self.inputs)
    }

    fn sounding(&self) -> Vec<glint_core::ipc::AppWindow> {
        self.sounding
            .lock()
            .ok()
            .and_then(|s| s.listed.as_ref().map(|(_, list)| list.clone()))
            .unwrap_or_default()
    }

    fn windows(&self) -> Vec<glint_core::ipc::AppWindow> {
        self.app_windows
            .lock()
            .ok()
            .and_then(|a| a.listed.as_ref().map(|(_, list)| list.clone()))
            .unwrap_or_default()
    }

    fn usage(&self) -> Option<Usage> {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        let (mut created, mut exited, mut kernel, mut user) = Default::default();
        let mut memory = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        // SAFETY: the pseudo handle of this process needs no closing; each out
        // parameter is a plain struct of the stated size.
        unsafe {
            let process = GetCurrentProcess();
            GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user).ok()?;
            GetProcessMemoryInfo(
                process,
                (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
                memory.cb,
            )
            .ok()?;
        }
        Some(Usage {
            cpu: Duration::from_nanos((ticks(kernel) + ticks(user)) * 100),
            memory: memory.PrivateUsage as u64,
        })
    }

    fn exporter(&self) -> Exporter {
        // A device of its own, so an export never waits on the capture's.
        Box::new(|order, progress| {
            let bitrate = order.audio_bitrate;
            let choice = order.encoder;
            crate::exporter::run(
                order,
                |path, file| {
                    let device = glint_capture::d3d::create_device()
                        .map_err(|e| ExportError::Unsupported(e.to_string()))?;
                    WinBackend::new(device, path, file.clone(), bitrate).map(|b| b.choosing(choice))
                },
                progress,
            )
        })
    }

    fn close_app(&mut self) {
        let class = HSTRING::from(glint_core::ipc::APP_WINDOW_CLASS);
        let mut after: Option<HWND> = None;
        loop {
            // SAFETY: finds top-level windows of the app's own class; `class` outlives
            // the call.
            let Ok(window) = (unsafe { FindWindowExW(None, after, &class, None) }) else {
                break;
            };
            if window.is_invalid() {
                break;
            }
            // SAFETY: posts the app's own close message to the app's own window.
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            after = Some(window);
        }
    }

    fn quit(&mut self) {
        super::shell::close(self.hwnd, &self.shared);
    }
}

/// The pipeline's device, handed to the display opener.
struct SharedDevice(windows::Win32::Graphics::Direct3D11::ID3D11Device);

// SAFETY: D3D11 devices are free-threaded, and this one is created
// multithread-protected (`d3d::create_device`), as `Wgc` relies on too.
unsafe impl Send for SharedDevice {}

/// Opens each display, window, video and device a scene shows on the game's
/// device, so their frames stay on the GPU: a display by its device name (empty: the
/// main display), a window by its app's executable (its largest window), a video by
/// its file, a video capture device by its name.
fn open_captures(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    cursor: bool,
    fps: u32,
    clock: &Arc<dyn Clock>,
) -> glint_compose::OpenCapture<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D> {
    use glint_capture::CaptureError;
    use glint_core::scene::Kind;
    let device = SharedDevice(device.clone());
    let clock = Arc::clone(clock);
    Box::new(move |kind, name| {
        if kind == Kind::Video {
            let (path, clock) = (name.to_owned(), Arc::clone(&clock));
            let device = SharedDevice(device.0.clone());
            // Its first picture, or a share that is off, can take long to come.
            let video = Apart::open(&format!("video {name}"), move || {
                let device = device;
                super::video_file::VideoFile::open(&device.0, &path, clock)
            })?;
            return Ok(Box::new(video) as Box<dyn CaptureSource<Image = _>>);
        }
        if kind == Kind::Device {
            let camera = super::device::Device::open(&device.0, name, Arc::clone(&clock))?;
            return Ok(Box::new(camera) as Box<dyn CaptureSource<Image = _>>);
        }
        let target = match kind {
            Kind::Window => detect::window_of(name)
                .map(Target::Window)
                .ok_or_else(|| CaptureError::Failed(format!("no window of {name:?}")))?,
            Kind::Game
            | Kind::Webcam
            | Kind::Image
            | Kind::Display
            | Kind::Color
            | Kind::Text
            | Kind::Slideshow
            | Kind::Video
            | Kind::Device => detect::monitor_named(name)
                .map(Target::Monitor)
                .ok_or_else(|| CaptureError::Failed(format!("no display named {name:?}")))?,
        };
        let capture = Wgc::start(&device.0, target, cursor, fps, Arc::clone(&clock))?;
        Ok(Box::new(capture) as Box<dyn CaptureSource<Image = _>>)
    })
}
