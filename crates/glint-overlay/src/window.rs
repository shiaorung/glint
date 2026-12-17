//! The overlay window and its thread.
//!
//! - **The window:** layered (per-pixel alpha), click-through
//!   (`WS_EX_TRANSPARENT` and `HTTRANSPARENT`), never activated, topmost, out of
//!   the taskbar and out of every capture (`WDA_EXCLUDEFROMCAPTURE`).
//! - **Drawing:** on the CPU, the same display list as the app, into a DIB handed
//!   to DWM; it never touches the GPU queue the game uses.
//! - **While something shows,** frames come at most 60 a second.
//! - **Idle,** the window is hidden and the thread blocks on its command event and
//!   its window messages (so system broadcasts never wait on it), with no timer.
//! - **The mini HUD alone** is still: drawn when its state changes, with no
//!   timer in between.
//! - **Holding the interact keys**, while something shows, drops
//!   `WS_EX_TRANSPARENT` and answers hit tests, so the card and chips take clicks;
//!   the window still never activates. Clicks become [`Action`]s for the service.
//! - **In true exclusive fullscreen,** where no window can draw, nothing is shown;
//!   the service's cues still play.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(
    unsafe_code,
    reason = "the layered window and its timer are Win32 calls"
)]

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_core::clock::Clock;
use glint_core::config::{Corner, Overlay as Settings};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::hotkey::Hold;
use glint_core::tokens::Tokens;
use glint_ui::scene::Picture;
use glint_ui::text::Fonts;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateEventW,
    CreateWaitableTimerExW, GetCurrentThreadId, INFINITE, SetEvent, SetWaitableTimer,
    TIMER_ALL_ACCESS,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DispatchMessageW, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HTCLIENT,
    HTTRANSPARENT, MA_NOACTIVATE, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
    QS_ALLINPUT, SetWindowLongPtrW, TranslateMessage, WM_LBUTTONDOWN, WM_MOUSEACTIVATE,
    WM_NCHITTEST, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, w};

use crate::board::{Action, Board, stage};
use crate::layered::Layered;

/// Time between frames while something shows: at most 60 a second (the
/// overlay is paced to the game's display or lower).
const FRAME: Duration = Duration::from_micros(16_667);

/// What the service tells the overlay.
pub enum Command {
    /// An event happened. A saved clip's thumbnail is read on the overlay thread.
    Event(OverlayEvent),
    /// The captured game's monitor (an `HMONITOR`), where the overlay goes.
    Monitor(isize),
    /// New settings, and whether reduced motion is on.
    Settings(Box<Settings>, bool),
    /// The mini HUD's state, or `None` while there is nothing to show.
    Hud(Option<Hud>),
}

thread_local! {
    /// Whether the window takes clicks now (the interact keys are held).
    static INTERACTIVE: Cell<bool> = const { Cell::new(false) };
    /// The last click on the window, client px, not yet handled.
    static CLICK: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    /// While the keys are held: the chips and card, screen px. Only these answer
    /// hit tests; the HUD, the ring and the gaps say transparent.
    static REGIONS: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
}

/// The overlay thread, as the service holds it.
pub struct OverlayHandle {
    tx: Option<Sender<Command>>,
    wake: isize,
    thread: Option<JoinHandle<()>>,
    draws: Arc<AtomicU64>,
}

impl OverlayHandle {
    /// Starts the overlay thread; its window is created hidden. `on_action` is
    /// called on that thread when a click asks for something.
    pub fn start(
        tokens: Tokens,
        clock: Arc<dyn Clock>,
        settings: Settings,
        reduced: bool,
        on_action: Box<dyn Fn(Action) + Send>,
    ) -> Option<Self> {
        // SAFETY: an unnamed auto-reset event, closed in Drop.
        let wake = unsafe { CreateEventW(None, false, false, None) }.ok()?;
        let wake_raw = wake.0 as isize;
        let (tx, rx) = mpsc::channel();
        let draws = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&draws);
        let thread = std::thread::Builder::new()
            .name("glint-overlay".into())
            .spawn(move || {
                // SAFETY: reads this thread's id.
                let tid = unsafe { GetCurrentThreadId() };
                tracing::info!(tid, "overlay thread");
                run(
                    &rx,
                    wake_raw,
                    &tokens,
                    &*clock,
                    settings,
                    reduced,
                    &counter,
                    &*on_action,
                );
            })
            .ok()?;
        Some(Self {
            tx: Some(tx),
            wake: wake_raw,
            thread: Some(thread),
            draws,
        })
    }

    /// Frames drawn since the thread started (the zero-idle proof).
    pub fn draws(&self) -> u64 {
        self.draws.load(Ordering::Relaxed)
    }

    /// Hands the thread a command and wakes it.
    pub fn send(&self, command: Command) {
        if let Some(tx) = &self.tx
            && tx.send(command).is_ok()
        {
            // SAFETY: the event lives until Drop.
            let _ = unsafe { SetEvent(HANDLE(self.wake as *mut c_void)) };
        }
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        self.tx.take();
        // SAFETY: wakes the thread so it sees the closed channel; the event lives
        // until the thread is joined, then it is closed.
        unsafe {
            let _ = SetEvent(HANDLE(self.wake as *mut c_void));
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // SAFETY: closed once, after the thread that waits on it has ended.
        unsafe {
            let _ = CloseHandle(HANDLE(self.wake as *mut c_void));
        }
    }
}

/// Whether Windows' animation effects are off.
pub fn system_reduced_motion() -> bool {
    let mut on = BOOL(1);
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !on.as_bool()
}

/// A saved clip's thumbnail, if it was written.
fn thumbnail(event: &OverlayEvent) -> Option<Picture> {
    let OverlayEvent::Saved { thumbnail, .. } = event else {
        return None;
    };
    let bytes = std::fs::read(thumbnail).ok()?;
    Picture::from_png(&bytes, thumbnail)
}

/// Whether a game holds true exclusive fullscreen, where no window can draw.
pub fn exclusive_fullscreen() -> bool {
    // SAFETY: fills one enum value.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// Where the overlay goes on `monitor`, and its scale: physical px per stage px.
fn placement(monitor: isize, tokens: &Tokens, settings: &Settings) -> (RECT, f64) {
    // SAFETY: plain struct out-parameters; an unknown monitor falls back to the primary.
    unsafe {
        let mut hmon = HMONITOR(monitor as *mut c_void);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if monitor == 0 || !GetMonitorInfoW(hmon, &mut info).as_bool() {
            hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let _ = GetMonitorInfoW(hmon, &mut info);
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = f64::from(dx) / 96.0 * f64::from(settings.size);
        let (sw, sh) = stage(tokens, settings);
        let (w, h) = ((sw * scale).ceil() as i32, (sh * scale).ceil() as i32);
        // It reaches the display's corner; what it shows sits `inset` in.
        let m = info.rcMonitor;
        let x = match settings.corner {
            Corner::TopLeft | Corner::BottomLeft => m.left,
            Corner::TopRight | Corner::BottomRight => m.right - w,
        };
        let y = match settings.corner {
            Corner::TopLeft | Corner::TopRight => m.top,
            Corner::BottomLeft | Corner::BottomRight => m.bottom - h,
        };
        (
            RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            scale,
        )
    }
}

/// Whether every key in `keys` is down now: its modifiers, and its key if it has
/// one.
fn keys_down(keys: Hold) -> bool {
    // SAFETY: reads the asynchronous state of a key; no pointers.
    let down = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0;
    let m = keys.modifiers;
    let key = keys
        .key
        .is_none_or(|k| u16::try_from(k.virtual_key()).is_ok_and(|vk| down(VIRTUAL_KEY(vk))));
    (!m.ctrl || down(VK_CONTROL))
        && (!m.alt || down(VK_MENU))
        && (!m.shift || down(VK_SHIFT))
        && (!m.win || down(VK_LWIN) || down(VK_RWIN))
        && key
        && !(m.is_empty() && keys.key.is_none())
}

/// The pointer in screen px.
fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    // SAFETY: fills one POINT.
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}

#[expect(clippy::too_many_arguments, reason = "the thread's whole world, once")]
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "the overlay thread's loop: its messages, then its frame"
)]
fn run(
    rx: &Receiver<Command>,
    wake: isize,
    tokens: &Tokens,
    clock: &dyn Clock,
    mut settings: Settings,
    mut reduced: bool,
    draws: &AtomicU64,
    on_action: &dyn Fn(Action),
) {
    // Fonts load now, while nothing waits on them: loaded on the first event they
    // held its first frame back by about 400 ms (system fonts, for any game's
    // name), past the 100 ms acknowledgement.
    let loading = std::time::Instant::now();
    let mut fonts = Fonts::with_system();
    tracing::info!(ms = loading.elapsed().as_millis(), "overlay fonts loaded");
    let mut board = Board::new();
    let mut monitor = 0isize;
    let mut window: Option<Layered> = None;
    let mut visible = false;
    let mut frames = 0u64;
    // The board as last drawn, and whether it was moving then: a still board (the
    // HUD alone) is drawn again only when it changed.
    let mut drawn: Option<u64> = None;
    let mut was_animating = false;
    let mut scale: f64 = 1.0;
    let capturable = std::env::var_os("GLINT_OVERLAY_CAPTURABLE").is_some();
    // Paces frames while something moves; disarmed otherwise, so a hidden or still
    // overlay waits on nothing but commands and messages.
    let timer = FrameTimer::new();
    loop {
        let moving = visible && board.animating(clock.now(), tokens);
        if moving {
            timer.arm(FRAME);
        }
        let mut handles = vec![HANDLE(wake as *mut c_void)];
        handles.extend(timer.handle());
        let timeout = if moving && timer.handle().is_none() {
            FRAME.as_millis() as u32
        } else {
            INFINITE
        };
        // SAFETY: waits on our own handles plus this thread's message queue.
        unsafe {
            let _ = MsgWaitForMultipleObjects(Some(&handles), false, timeout, QS_ALLINPUT);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        loop {
            match rx.try_recv() {
                Ok(Command::Event(event)) => {
                    if !settings.shows(event.name()) {
                        continue;
                    }
                    if exclusive_fullscreen() {
                        // No window can draw over it; the cue already sounded.
                        tracing::info!(event = event.name(), "exclusive fullscreen: sound only");
                        continue;
                    }
                    let picture = thumbnail(&event);
                    board.push(event, picture, clock.now(), tokens, &settings, reduced);
                }
                Ok(Command::Hud(reading)) => {
                    let reading = reading.filter(|_| settings.hud);
                    board.hud(reading, clock.now(), reduced);
                }
                Ok(Command::Monitor(m)) => {
                    monitor = m;
                    drawn = None;
                }
                Ok(Command::Settings(s, r)) => {
                    settings = *s;
                    reduced = r;
                    if !settings.hud {
                        board.hud(None, clock.now(), reduced);
                    }
                    board.release(clock.now(), tokens);
                    window = None;
                    visible = false;
                    drawn = None;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let now = clock.now();

        // Hold to interact: only while something shows, so a hidden overlay
        // never looks at the keyboard.
        if visible && let (Some(keys), Some(w)) = (settings.interact_keys(), window.as_ref()) {
            // Only while something takes clicks: over the HUD alone, the game keeps
            // them.
            let down = keys_down(keys) && (board.held() || board.interactive(now, tokens));
            if down != board.held() {
                if down {
                    board.hold(now, tokens);
                } else {
                    board.release(now, tokens);
                }
                w.set_interactive(down);
            }
            if board.held() {
                let pointer = cursor().map(|(x, y)| {
                    (
                        f64::from(x - w.x) / scale.max(1e-6),
                        f64::from(y - w.y) / scale.max(1e-6),
                    )
                });
                board.point(pointer, now, tokens, &settings, &mut fonts);
                let k = scale;
                let regions = board
                    .regions(now, tokens, &settings, &mut fonts)
                    .iter()
                    .map(|(r, _)| RECT {
                        left: w.x + (r.x * k).floor() as i32,
                        top: w.y + (r.y * k).floor() as i32,
                        right: w.x + ((r.x + r.w) * k).ceil() as i32,
                        bottom: w.y + ((r.y + r.h) * k).ceil() as i32,
                    })
                    .collect();
                REGIONS.set(regions);
            }
        }
        if let Some((x, y)) = CLICK.take()
            && board.held()
        {
            let point = (
                f64::from(x) / scale.max(1e-6),
                f64::from(y) / scale.max(1e-6),
            );
            if let Some(hit) = board.hit(point, now, tokens, &settings, &mut fonts) {
                tracing::info!(?hit, "overlay clicked");
                if let Some(action) = board.act(hit, now) {
                    on_action(action);
                }
            }
        }

        if board.idle(now, tokens) {
            if board.held() {
                board.release(now, tokens);
            }
            board.prune(now, tokens);
            if visible {
                if let Some(w) = &window {
                    w.set_interactive(false);
                    w.hide();
                }
                visible = false;
                timer.disarm();
                tracing::info!(draws = frames, "overlay hidden: no draws, no timer");
            }
            continue;
        }
        let animating = board.animating(now, tokens);
        let still = !animating && !was_animating;
        was_animating = animating;
        if visible && still && drawn == Some(board.revision()) {
            continue;
        }
        let (rect, k) = placement(monitor, tokens, &settings);
        scale = k;
        let size = (rect.right - rect.left, rect.bottom - rect.top);
        if window.as_ref().is_none_or(|w| (w.w, w.h) != size) {
            window = Layered::new(
                w!("GlintOverlay"),
                Some(proc),
                WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
                [rect.left, rect.top, size.0, size.1],
            )
            .ok();
            if let Some(w) = &window
                && !capturable
            {
                w.exclude_from_capture();
            }
            visible = false;
        }
        let Some(w) = window.as_mut() else {
            continue;
        };
        w.x = rect.left;
        w.y = rect.top;
        let Some(scene) = board.scene(now, tokens, &settings, scale as f32, &mut fonts) else {
            continue;
        };
        if w.render(&scene, tokens, scale, &mut fonts).is_ok() {
            frames += 1;
            drawn = Some(board.revision());
            draws.store(frames, Ordering::Relaxed);
            if !animating {
                tracing::debug!(draws = frames, "overlay still frame");
            }
            if !visible {
                w.show();
                visible = true;
                tracing::info!(
                    x = rect.left,
                    y = rect.top,
                    w = size.0,
                    h = size.1,
                    draws = frames,
                    "overlay shown"
                );
            }
        }
    }
}

/// A high-resolution one-shot timer (a plain wait timeout rounds to the system
/// tick, about 15.6 ms, which would halve the frame rate).
struct FrameTimer(Option<HANDLE>);

impl FrameTimer {
    fn new() -> Self {
        // SAFETY: an unnamed timer, closed in Drop. `None` on systems without
        // high-resolution timers: frames then fall back to a wait timeout.
        let handle = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        Self(handle.ok())
    }

    fn handle(&self) -> Option<HANDLE> {
        self.0
    }

    fn arm(&self, after: Duration) {
        if let Some(h) = self.0 {
            // Negative: relative, in 100 ns units.
            let due = -i64::try_from(after.as_nanos() / 100).unwrap_or(i64::MAX);
            // SAFETY: our own timer; no completion routine.
            let _ = unsafe { SetWaitableTimer(h, &due, 0, None, None, false) };
        }
    }

    fn disarm(&self) {
        if let Some(h) = self.0 {
            // SAFETY: our own timer.
            let _ = unsafe { CancelWaitableTimer(h) };
        }
    }
}

impl Drop for FrameTimer {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            // SAFETY: closed once, by its owner.
            let _ = unsafe { CloseHandle(h) };
        }
    }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            // Belt and braces with WS_EX_TRANSPARENT: no click unless the interact
            // keys are held, and then only on a chip or the card.
            let x = i32::from((lparam.0 & 0xffff) as u16 as i16);
            let y = i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16);
            let on_target = INTERACTIVE.get()
                && REGIONS.with_borrow(|regions| {
                    regions
                        .iter()
                        .any(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
                });
            let hit = if on_target {
                HTCLIENT as isize
            } else {
                HTTRANSPARENT as isize
            };
            return LRESULT(hit);
        }
        // A click never activates the overlay: the game keeps focus.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN if INTERACTIVE.get() => {
            let x = i32::from((lparam.0 & 0xffff) as u16 as i16);
            let y = i32::from(((lparam.0 >> 16) & 0xffff) as u16 as i16);
            CLICK.set(Some((x, y)));
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: forwarding the unmodified message to the default procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl Layered {
    /// Takes clicks (`true`) while the interact keys are held, or lets every click
    /// through to the game.
    fn set_interactive(&self, on: bool) {
        INTERACTIVE.set(on);
        // SAFETY: hwnd is owned by this object; only the transparent bit changes.
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let transparent = WS_EX_TRANSPARENT.0 as isize;
            let style = if on {
                style & !transparent
            } else {
                style | transparent
            };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style);
        }
        if !on {
            CLICK.set(None);
            REGIONS.set(Vec::new());
        }
    }
}
