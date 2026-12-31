//! The overlay window and its thread.
//!
//! - **The window:** layered (per-pixel alpha), click-through
//!   (`WS_EX_TRANSPARENT` and `HTTRANSPARENT`), never activated, topmost, out of
//!   the taskbar and out of every capture (`WDA_EXCLUDEFROMCAPTURE`).
//! - **Drawing:** on the CPU, the same display list as the app, into a DIB handed
//!   to DWM; it never touches the GPU queue the game uses.
//! - **While something moves,** frames come at most 60 a second. While what shows
//!   stands still nothing is drawn: the thread sleeps until the board next changes.
//! - **Idle,** the window is hidden and the thread blocks on its command event and
//!   its window messages (so system broadcasts never wait on it), with no timer.
//! - **The mini HUD alone** is still: drawn when its state changes, with no
//!   timer in between.
//! - **The interact keys**, if set, are looked at once a frame while something takes
//!   clicks: modifiers alone send no message. Looking draws nothing. However often a
//!   mouse reports itself, it is looked at once a frame, last place last.
//! - **Holding them** drops `WS_EX_TRANSPARENT` and answers hit tests, so the card and
//!   chips take clicks; the window still never activates. Clicks become [`Action`]s for
//!   the service.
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

use glint_core::clock::{Clock, Timestamp};
use glint_core::config::{Corner, Look, Overlay as Settings};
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
use crate::pace::Pace;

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
    /// A new theme or font.
    Look(Box<Look>),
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
        look: Look,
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
                    look,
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
        .is_none_or(|k| u16::try_from(k.virtual_key(m)).is_ok_and(|vk| down(VIRTUAL_KEY(vk))));
    (!m.ctrl || down(VK_CONTROL))
        && (!m.alt || down(VK_MENU))
        && (!m.shift || down(VK_SHIFT))
        && (!m.win || down(VK_LWIN) || down(VK_RWIN))
        && key
        && !(m.is_empty() && keys.key.is_none())
}

/// One drawing of the board: which one, where, and at what scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    revision: u64,
    rect: RECT,
    scale: f64,
}

/// Whether a board that is `still` stands as `last` drawn: nothing on it changed, and
/// its display neither changed size nor scale.
fn stands(still: bool, last: Option<Drawn>, next: Drawn) -> bool {
    still && last == Some(next)
}

/// What a drawing does to the window's place among those always on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Front {
    /// It was hidden: showing it brings it in front.
    Show,
    /// It stood there for the HUD: it is brought in front.
    Raise,
    /// It stays where it is.
    Stay,
}

/// Windows puts the window always on top that was raised last in front of the others,
/// so one that stays for the HUD ends behind the taskbar or a full-screen game that is
/// raised after it. An event that `begins` comes in front again.
fn front(visible: bool, begins: bool) -> Front {
    match (visible, begins) {
        (false, _) => Front::Show,
        (true, true) => Front::Raise,
        (true, false) => Front::Stay,
    }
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
    mut look: Look,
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
    let mut fonts = Fonts::with_system(&look.font);
    tracing::info!(ms = loading.elapsed().as_millis(), "overlay fonts loaded");
    let mut tokens = Tokens::of(&look);
    let mut board = Board::new();
    let mut monitor = 0isize;
    let mut window: Option<Layered> = None;
    let mut visible = false;
    let mut frames = 0u64;
    // The board as last drawn, and when it was last looked at: it is drawn again only
    // when it changed since.
    let mut drawn: Option<Drawn> = None;
    let mut seen = Timestamp::ZERO;
    let mut pace = Pace::default();
    // An event began to show since the window was last drawn.
    let mut begins = false;
    let mut scale: f64 = 1.0;
    let capturable = std::env::var_os("GLINT_OVERLAY_CAPTURABLE").is_some();
    // Wakes the thread for the board's next change, a frame away while it moves;
    // disarmed where none will come, so a hidden or still overlay waits on nothing but
    // commands and messages.
    let timer = FrameTimer::new();
    loop {
        let watching = visible
            && settings.interact_keys().is_some()
            && (board.held() || board.interactive(seen, &tokens));
        let after = pace
            .wakes(watching, board.next_change(seen, &tokens))
            .map(|at| at.saturating_since(clock.now()));
        match after {
            Some(after) => timer.arm(after),
            None => timer.disarm(),
        }
        let mut handles = vec![HANDLE(wake as *mut c_void)];
        handles.extend(timer.handle());
        let timeout = match after {
            Some(after) if timer.handle().is_none() => {
                u32::try_from(after.as_millis()).unwrap_or(INFINITE)
            }
            _ => INFINITE,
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
                    let shows = settings.shows(event.name());
                    if shows && exclusive_fullscreen() {
                        // No window can draw over it; the cue already sounded.
                        tracing::info!(event = event.name(), "exclusive fullscreen: sound only");
                        board.unshown(&event, clock.now(), &tokens);
                        continue;
                    }
                    begins |= shows;
                    let picture = shows.then(|| thumbnail(&event)).flatten();
                    board.push(event, picture, clock.now(), &tokens, &settings, reduced);
                }
                Ok(Command::Hud(reading)) => {
                    let reading = reading.filter(|_| settings.hud);
                    board.hud(reading, clock.now(), reduced);
                }
                Ok(Command::Monitor(m)) => {
                    monitor = m;
                    drawn = None;
                }
                Ok(Command::Look(l)) => {
                    if l.font != look.font {
                        fonts = Fonts::with_system(&l.font);
                    }
                    look = *l;
                    tokens = Tokens::of(&look);
                    drawn = None;
                }
                Ok(Command::Settings(s, r)) => {
                    reduced = r;
                    // Only how things move: what shows stays, and what comes next moves
                    // by it.
                    if *s == settings {
                        continue;
                    }
                    settings = *s;
                    if !settings.hud {
                        board.hud(None, clock.now(), reduced);
                    }
                    board.release(clock.now(), &tokens);
                    window = None;
                    visible = false;
                    drawn = None;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let now = clock.now();
        // A click is the board's at once; its picture comes with the next frame.
        if let Some((x, y)) = CLICK.take()
            && board.held()
        {
            let point = (
                f64::from(x) / scale.max(1e-6),
                f64::from(y) / scale.max(1e-6),
            );
            if let Some(hit) = board.hit(point, now, &tokens, &settings, &mut fonts) {
                tracing::info!(?hit, "overlay clicked");
                if let Some(action) = board.act(hit, now) {
                    on_action(action);
                }
            }
        }
        if !pace.looks(now) {
            continue;
        }
        let still = !board.changed(seen, now, &tokens);
        seen = now;

        // Hold to interact: only while something shows, so a hidden overlay
        // never looks at the keyboard.
        if visible && let (Some(keys), Some(w)) = (settings.interact_keys(), window.as_ref()) {
            // Only while something takes clicks: over the HUD alone, the game keeps
            // them.
            let down = keys_down(keys) && (board.held() || board.interactive(now, &tokens));
            if down != board.held() {
                if down {
                    board.hold(now, &tokens);
                } else {
                    board.release(now, &tokens);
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
                board.point(pointer, now, &tokens, &settings, &mut fonts);
                let k = scale;
                let regions = board
                    .regions(now, &tokens, &settings, &mut fonts)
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

        if board.idle(now, &tokens) {
            if board.held() {
                board.release(now, &tokens);
            }
            board.prune(now, &tokens);
            if visible {
                if let Some(w) = &window {
                    w.set_interactive(false);
                    w.hide();
                }
                visible = false;
                tracing::info!(draws = frames, "overlay hidden: no draws, no timer");
            }
            continue;
        }
        // A display that changes wakes this thread through its window.
        let (rect, k) = placement(monitor, &tokens, &settings);
        let next = Drawn {
            revision: board.revision(),
            rect,
            scale: k,
        };
        if visible && stands(still, drawn, next) {
            continue;
        }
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
            pace.failed(now);
            continue;
        };
        w.x = rect.left;
        w.y = rect.top;
        let Some(scene) = board.scene(now, &tokens, &settings, scale as f32, &mut fonts) else {
            continue;
        };
        // What could not be drawn is not in the window: the next look draws it.
        drawn = None;
        if w.render(&scene, &tokens, scale, &mut fonts).is_ok() {
            frames += 1;
            drawn = Some(next);
            draws.store(frames, Ordering::Relaxed);
            pace.drew(clock.now());
            if board.next_change(now, &tokens) != Some(now) {
                tracing::debug!(draws = frames, "overlay still frame");
            }
            match front(visible, std::mem::take(&mut begins)) {
                Front::Show => {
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
                Front::Raise => w.raise(),
                Front::Stay => {}
            }
        } else {
            // A window that takes no picture, gone perhaps: the next look makes another.
            window = None;
            visible = false;
            pace.failed(now);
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
            // Negative: relative, in 100 ns units. Zero would be a date.
            let due = -i64::try_from(after.as_nanos() / 100)
                .unwrap_or(i64::MAX)
                .max(1);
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

#[cfg(test)]
mod tests {
    use super::{Drawn, Front, RECT, front, stands};

    /// The HUD keeps the window up all the while, and the taskbar was raised over it:
    /// the next event comes in front of it, once, and what follows leaves it there.
    #[test]
    fn an_event_brings_a_window_that_stood_there_in_front() {
        assert_eq!(front(false, true), Front::Show);
        assert_eq!(front(true, true), Front::Raise);
        assert_eq!(front(true, false), Front::Stay, "not on every frame");
        assert_eq!(front(false, false), Front::Show, "the HUD alone");
    }

    /// The HUD alone at the bottom right, and the game sets another resolution: it is
    /// drawn again where the corner is now.
    #[test]
    fn a_still_board_is_drawn_again_when_its_display_changes() {
        let at = |right: i32, bottom: i32| RECT {
            left: right - 400,
            top: bottom - 300,
            right,
            bottom,
        };
        let last = Drawn {
            revision: 7,
            rect: at(2560, 1440),
            scale: 1.0,
        };
        assert!(stands(true, Some(last), last));
        assert!(!stands(false, Some(last), last), "it moves");
        assert!(!stands(true, None, last), "not drawn yet");
        for next in [
            Drawn {
                revision: 8,
                ..last
            },
            Drawn {
                rect: at(1920, 1080),
                ..last
            },
            Drawn { scale: 1.5, ..last },
        ] {
            assert!(!stands(true, Some(last), next), "{next:?}");
        }
    }
}
