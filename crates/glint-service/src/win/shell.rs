//! The service's hidden window. It owns the tray icon and the global hotkeys
//! (`RegisterHotKey`, no keyboard hooks), opens the tray's menu, and once
//! a second reads the foreground window and the config file's timestamp. Everything
//! it learns goes to the control loop as events.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use glint_core::clock::Clock;
use glint_core::config::Config;
use glint_core::hotkey::Hotkey;
use glint_core::ipc::HotkeyAction;
use glint_core::profiles::Profiles;
use glint_core::schema::load;
use glint_core::tokens::Tokens;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFY_ICON_MESSAGE, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetMessageW,
    HICON, KillTimer, MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetTimer, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_ENDSESSION, WM_HOTKEY, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

use glint_core::ipc::Show;
use glint_overlay::tray::{Choice, Out};
use glint_overlay::tray_window;
use glint_overlay::window::system_reduced_motion;

use crate::logic::watch::Watch;
use crate::service::{Event, TrayCommand, TrayState};
use crate::win::{detect, icon};

/// Tray icon callbacks.
const WM_TRAY: u32 = WM_APP + 1;
/// The control thread changed the tray state.
pub const WM_SET_TRAY: u32 = WM_APP + 2;
/// The control thread wants new hotkeys (sent synchronously).
pub const WM_HOTKEYS: u32 = WM_APP + 3;
/// The control thread is done; close the shell.
const WM_QUIT_SHELL: u32 = WM_APP + 4;
/// The overlay's wrong-target chip was clicked: retarget, as the hotkey does.
pub const WM_OVERLAY_RETARGET: u32 = WM_APP + 5;

const TIMER_POLL: usize = 1;
const POLL_MS: u32 = 1000;
const TRAY_ID: u32 = 1;
/// `NIN_SELECT` and `NIN_KEYSELECT` (`WM_USER` and `WM_USER + 1`).
const NIN_SELECT: u32 = 0x400;
const NIN_KEYSELECT: u32 = 0x401;

/// State the control thread writes and the shell reads.
#[derive(Default)]
pub struct Shared {
    /// What the tray icon should show.
    pub tray: Mutex<Option<TrayState>>,
    /// Hotkeys to register on the next `WM_HOTKEYS`.
    pub wanted: Mutex<Vec<(HotkeyAction, Hotkey)>>,
    /// Which of `wanted` Windows granted.
    pub granted: Mutex<Vec<bool>>,
    /// Set when the control loop has finished (every queued clip written).
    pub stopped: (Mutex<bool>, std::sync::Condvar),
}

impl Shared {
    /// Marks the control loop finished.
    pub fn mark_stopped(&self) {
        if let Ok(mut stopped) = self.stopped.0.lock() {
            *stopped = true;
            self.stopped.1.notify_all();
        }
    }

    /// Waits up to `timeout` for the control loop to finish.
    fn wait_stopped(&self, timeout: std::time::Duration) {
        if let Ok(guard) = self.stopped.0.lock() {
            let _ = self
                .stopped
                .1
                .wait_timeout_while(guard, timeout, |stopped| !*stopped);
        }
    }
}

struct State {
    hwnd: HWND,
    events: Sender<Event>,
    clock: Arc<dyn Clock>,
    shared: Arc<Shared>,
    tokens: Tokens,
    icon: Option<HICON>,
    /// Whether the icon was drawn for a light taskbar.
    light: bool,
    /// Whether Windows' animation effects were off when last looked at.
    reduced: bool,
    placed: Placed,
    tray_state: TrayState,
    taskbar_created: u32,
    detector: detect::Detector,
    /// The hotkeys Windows granted, each registered under its action's number.
    hotkeys: Vec<(HotkeyAction, Hotkey)>,
    config: SettingsFile,
    profiles: SettingsFile,
}

/// A settings file, polled for changes.
pub struct SettingsFile {
    path: PathBuf,
    watch: Watch,
}

impl SettingsFile {
    /// The file at `path`, used as it stood when last changed at `taken` (`None`: it
    /// could not be). `optional`: it need not be there.
    pub fn new(path: PathBuf, taken: Option<SystemTime>, optional: bool) -> Self {
        let watch = Watch::new(taken, optional);
        Self { path, watch }
    }

    /// What it says now, if that is news.
    fn news(&mut self) -> Option<Result<String, String>> {
        let stamp = modified(&self.path);
        let due = self.watch.due(stamp);
        due.then(|| std::fs::read_to_string(&self.path))
            .and_then(|read| self.watch.look(stamp, read))
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Creates the hidden window, the tray icon and the poll timer on this thread.
pub fn create(
    events: Sender<Event>,
    clock: Arc<dyn Clock>,
    shared: Arc<Shared>,
    config: SettingsFile,
    profiles: SettingsFile,
) -> windows::core::Result<HWND> {
    // SAFETY: registers a class with our procedure and creates a hidden popup on
    // this thread; the handles stay valid until WM_DESTROY.
    let hwnd = unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: w!("GlintService"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WINDOW_EX_STYLE(0),
            w!("GlintService"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?
    };
    // SAFETY: a static NUL-terminated name.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            hwnd,
            events,
            clock,
            shared,
            tokens: Tokens::builtin(),
            icon: None,
            light: false,
            reduced: system_reduced_motion(),
            placed: Placed::default(),
            tray_state: TrayState::Idle,
            taskbar_created,
            detector: detect::Detector::default(),
            hotkeys: Vec::new(),
            config,
            profiles,
        });
    });
    with_state(|s| s.add_tray());
    // SAFETY: a timer on our own window.
    unsafe { SetTimer(Some(hwnd), TIMER_POLL, POLL_MS, None) };
    Ok(hwnd)
}

/// Runs the message loop until the shell closes.
pub fn run() {
    let mut msg = MSG::default();
    // SAFETY: the standard message loop for this thread.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Closes the shell once the control loop is done, however it ended: the window goes,
/// and the process with it.
pub fn close(hwnd: isize, shared: &Shared) {
    shared.mark_stopped();
    let hwnd = HWND(hwnd as *mut std::ffi::c_void);
    // SAFETY: posts to the shell's own window, which closes itself and its loop.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_QUIT_SHELL, WPARAM(0), LPARAM(0)) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

/// When the file at `path` last changed, if it can be asked.
pub fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// `profiles.toml`, if there is one: the profiles, or why they cannot be used.
pub fn read_profiles(path: &std::path::Path) -> Option<Result<Box<Profiles>, String>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => return Some(Err(error.to_string())),
    };
    Some(parse_profiles(&text))
}

fn parse_profiles(text: &str) -> Result<Box<Profiles>, String> {
    let loaded = load::<Profiles>(text).map_err(|e| e.to_string())?;
    if !loaded.unknown_keys.is_empty() {
        tracing::warn!(keys = ?loaded.unknown_keys, "unknown profile keys ignored");
    }
    Ok(Box::new(loaded.value))
}

impl State {
    /// Sends to the control loop; a closed loop means the service is stopping anyway.
    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    fn notify_data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icon.unwrap_or_default(),
            ..Default::default()
        };
        for (dst, src) in data
            .szTip
            .iter_mut()
            .zip(glint_ui::strings::APP_NAME.encode_utf16())
        {
            *dst = src;
        }
        data
    }

    fn refresh_icon(&mut self) {
        self.light = icon::light_taskbar();
        let fresh = icon::create(&self.tokens, self.tray_state, self.light);
        if let Some(old) = std::mem::replace(&mut self.icon, fresh) {
            // SAFETY: the old icon is ours and no longer shown after the modify below.
            let _ = unsafe { DestroyIcon(old) };
        }
    }

    fn add_tray(&mut self) {
        self.refresh_icon();
        let mut data = self.notify_data();
        let there = place(|message| {
            if message == NIM_SETVERSION {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            }
            // SAFETY: `data` describes our window and icon.
            unsafe { Shell_NotifyIconW(message, &data) }.as_bool()
        });
        self.placed.tried(there);
        if !there {
            tracing::warn!("the taskbar did not take the tray icon");
        }
    }

    fn set_tray(&mut self, state: TrayState) {
        self.tray_state = state;
        self.refresh_icon();
        if self.placed.there() {
            let data = self.notify_data();
            // SAFETY: as in `add_tray`.
            let there = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool();
            self.placed.tried(there);
        }
    }

    fn remove_tray(&mut self) {
        let data = self.notify_data();
        // SAFETY: removes our icon; then frees it.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            if let Some(icon) = self.icon.take() {
                let _ = DestroyIcon(icon);
            }
        }
    }

    fn register_hotkeys(&mut self) {
        let wanted = self
            .shared
            .wanted
            .lock()
            .map(|w| w.clone())
            .unwrap_or_default();
        let hwnd = self.hwnd;
        let granted = regrant(
            &mut self.hotkeys,
            &wanted,
            |action| {
                // SAFETY: unregisters an id this window registered before.
                let _ = unsafe { UnregisterHotKey(Some(hwnd), action as i32) };
            },
            |action, hotkey| {
                let (mods, vk) = virtual_key(&hotkey);
                // SAFETY: registers on our window; a taken combination returns an error.
                unsafe {
                    RegisterHotKey(Some(hwnd), action as i32, mods | MOD_NOREPEAT, vk).is_ok()
                }
            },
        );
        if let Ok(mut out) = self.shared.granted.lock() {
            *out = granted;
        }
    }

    fn poll(&mut self) {
        if self.placed.due() {
            self.add_tray();
        }
        // Sent every tick, changed or not: the control loop also uses it to notice a
        // captured window that is gone while the user stays in another app.
        let window = self.detector.foreground();
        let _ = self.events.send(Event::Foreground(window));
        if let Some(news) = self.config.news() {
            let result = news
                .and_then(|text| load::<Config>(&text).map_err(|e| e.to_string()))
                .map(|loaded| {
                    if !loaded.unknown_keys.is_empty() {
                        tracing::warn!(keys = ?loaded.unknown_keys, "unknown config keys ignored");
                    }
                    Box::new(loaded.value)
                });
            let _ = self.events.send(Event::Config(result));
        }
        if let Some(news) = self.profiles.news() {
            let result = news.and_then(|text| parse_profiles(&text));
            let _ = self.events.send(Event::Profiles(result));
        }
    }

    fn hotkey(&mut self, id: usize) {
        let key = self.hotkeys.iter().find(|(a, _)| *a as usize == id);
        if let Some((action, _)) = key.copied() {
            self.act(action);
        }
    }

    /// `action` now, with the window focused at this moment, as a hotkey press.
    fn act(&mut self, action: HotkeyAction) {
        let at = self.clock.now();
        let focused = self.detector.foreground();
        let _ = self.events.send(Event::Hotkey {
            action,
            at,
            focused,
        });
    }
}

/// Whether the tray holds the icon, and when to try again while it does not. At
/// sign-in a busy taskbar takes no icon, and nothing says when it would.
#[derive(Debug, Default)]
struct Placed {
    /// Polls left until the next try, and how many that wait has in all.
    waits: Option<(u32, u32)>,
}

impl Placed {
    /// The longest wait between two tries, in polls: each may hold this thread, and the
    /// hotkeys with it, for as long as the taskbar does not answer.
    const LONGEST: u32 = 60;

    fn there(&self) -> bool {
        self.waits.is_none()
    }

    /// After a try: `there` when the tray took it. Each one that fails doubles the
    /// wait.
    fn tried(&mut self, there: bool) {
        let before = self.waits.map_or(0, |(_, before)| before);
        let next = (before * 2).clamp(1, Self::LONGEST);
        self.waits = (!there).then_some((next, next));
    }

    /// One poll: whether to try now.
    fn due(&mut self) -> bool {
        let Some((left, _)) = &mut self.waits else {
            return false;
        };
        *left = left.saturating_sub(1);
        *left == 0
    }
}

/// Puts the icon in the tray; `call` is one message about it and whether the taskbar
/// took it. An add it was too slow to answer may have gone through all the same: the
/// icon then takes a change, and no second add. Without the version its clicks come in
/// a form this window does not read.
fn place(mut call: impl FnMut(NOTIFY_ICON_MESSAGE) -> bool) -> bool {
    (call(NIM_MODIFY) || call(NIM_ADD)) && call(NIM_SETVERSION)
}

/// What the tray's menu said, as the control loop hears it.
fn command(out: Out) -> TrayCommand {
    match out {
        Out::Opened => TrayCommand::Opened,
        Out::Chose(Choice::Open) => TrayCommand::Show(Show::AsItWas),
        Out::Chose(Choice::ClipsInGlint) => TrayCommand::Show(Show::Clips),
        Out::Chose(Choice::ClipsInExplorer) => TrayCommand::OpenClips,
        Out::Chose(Choice::Pause) => TrayCommand::Pause,
        Out::Chose(Choice::Resume) => TrayCommand::Resume,
        Out::Chose(Choice::Quit) => TrayCommand::Quit,
    }
}

/// Makes the `held` hotkeys the `wanted` ones, as far as Windows grants them, and says
/// which it did. One held already is left as it is: it works all the while the others
/// are asked for again.
fn regrant(
    held: &mut Vec<(HotkeyAction, Hotkey)>,
    wanted: &[(HotkeyAction, Hotkey)],
    release: impl Fn(HotkeyAction),
    ask: impl Fn(HotkeyAction, Hotkey) -> bool,
) -> Vec<bool> {
    held.retain(|key| {
        let kept = wanted.contains(key);
        if !kept {
            release(key.0);
        }
        kept
    });
    wanted
        .iter()
        .map(|key| {
            let granted = held.contains(key) || ask(key.0, key.1);
            if granted && !held.contains(key) {
                held.push(*key);
            }
            granted
        })
        .collect()
}

/// Windows virtual-key code and modifiers for a hotkey.
pub fn virtual_key(hotkey: &Hotkey) -> (HOT_KEY_MODIFIERS, u32) {
    let m = hotkey.modifiers;
    let mut mods = HOT_KEY_MODIFIERS(0);
    for (on, flag) in [
        (m.ctrl, MOD_CONTROL),
        (m.alt, MOD_ALT),
        (m.shift, MOD_SHIFT),
        (m.win, MOD_WIN),
    ] {
        if on {
            mods |= flag;
        }
    }
    (mods, hotkey.key.virtual_key(m))
}

extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wparam.0 == TIMER_POLL => {
            with_state(State::poll);
            LRESULT(0)
        }
        WM_HOTKEY => {
            with_state(|s| s.hotkey(wparam.0));
            LRESULT(0)
        }
        WM_OVERLAY_RETARGET => {
            with_state(|s| s.act(HotkeyAction::Retarget));
            LRESULT(0)
        }
        WM_TRAY => {
            // NOTIFYICON_VERSION_4: the event is in the low word of lParam.
            match (lparam.0 & 0xffff) as u32 {
                // Glint's own menu, opened outside the shell's state:
                // showing it sends this thread's windows messages at once. Version 4
                // puts where it goes in wParam: the hand, or the icon from the keys.
                WM_CONTEXTMENU => {
                    let anchor = (
                        i32::from(wparam.0 as u16 as i16),
                        i32::from((wparam.0 >> 16) as u16 as i16),
                    );
                    let menu = with_state(|s| {
                        s.send(Event::Tray(TrayCommand::Opened));
                        let paused = s.tray_state == TrayState::Paused;
                        (
                            paused,
                            s.tokens.clone(),
                            Arc::clone(&s.clock),
                            s.events.clone(),
                        )
                    });
                    if let Some((paused, tokens, clock, events)) = menu {
                        let heard = move |out: Out| {
                            let _ = events.send(Event::Tray(command(out)));
                        };
                        tray_window::open(anchor, paused, tokens, clock, Box::new(heard));
                    }
                }
                // NIN_SELECT and NIN_KEYSELECT: a click or Enter on the icon opens
                // Glint, as it was.
                NIN_SELECT | NIN_KEYSELECT => {
                    with_state(|s| s.send(Event::Tray(TrayCommand::Show(Show::AsItWas))));
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_SET_TRAY => {
            with_state(|s| {
                let state = s.shared.tray.lock().ok().and_then(|t| *t);
                if let Some(state) = state {
                    s.set_tray(state);
                }
            });
            LRESULT(0)
        }
        WM_HOTKEYS => {
            with_state(State::register_hotkeys);
            LRESULT(0)
        }
        WM_ENDSESSION if wparam.0 != 0 => {
            // Logging off or shutting down: Windows may end the process when this
            // returns, so wait (briefly) for queued clips to be written.
            let shared = with_state(|s| {
                s.send(Event::Quit);
                Arc::clone(&s.shared)
            });
            if let Some(shared) = shared {
                shared.wait_stopped(std::time::Duration::from_secs(5));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // Someone asked the service to close: go through the control loop, which
            // writes queued clips and then closes the shell with WM_QUIT_SHELL.
            with_state(|s| s.send(Event::Quit));
            LRESULT(0)
        }
        WM_QUIT_SHELL => {
            with_state(|s| {
                s.remove_tray();
                // SAFETY: our own timer.
                let _ = unsafe { KillTimer(Some(s.hwnd), TIMER_POLL) };
            });
            // SAFETY: destroys our own window; WM_DESTROY follows.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => told_all(hwnd, msg, wparam, lparam),
    }
}

/// What Windows tells every window, and anything else.
fn told_all(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    with_state(|s| {
        if s.taskbar_created != 0 && msg == s.taskbar_created {
            // Explorer restarted: the tray is empty again.
            s.add_tray();
        } else if msg == WM_SETTINGCHANGE {
            // The taskbar went light or dark: the icon would be lost on it.
            if s.light != icon::light_taskbar() {
                s.set_tray(s.tray_state);
            }
            let reduced = system_reduced_motion();
            if s.reduced != reduced {
                s.reduced = reduced;
                s.send(Event::Animations);
            }
        }
    });
    // SAFETY: forwarding the unmodified message to the default procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::{NIM_ADD, NIM_MODIFY, NIM_SETVERSION, Placed, place, regrant};
    use glint_core::hotkey::Hotkey;
    use glint_core::ipc::HotkeyAction::{self, Marker, Retarget, Save};
    use std::cell::RefCell;

    /// Windows' hotkeys: every combination in use, those of other programs as `None`,
    /// and each call made.
    #[derive(Default)]
    struct Windows {
        taken: RefCell<Vec<(Option<HotkeyAction>, Hotkey)>>,
        calls: RefCell<Vec<String>>,
    }

    impl Windows {
        fn set(
            &self,
            held: &mut Vec<(HotkeyAction, Hotkey)>,
            wanted: &[(HotkeyAction, &str)],
        ) -> (Vec<bool>, Vec<String>) {
            let wanted: Vec<_> = wanted.iter().map(|(a, k)| (*a, key(k))).collect();
            let granted = regrant(
                held,
                &wanted,
                |action| {
                    self.calls.borrow_mut().push(format!("release {action:?}"));
                    self.taken.borrow_mut().retain(|(a, _)| *a != Some(action));
                },
                |action, hotkey| {
                    self.calls.borrow_mut().push(format!("ask {action:?}"));
                    let mut taken = self.taken.borrow_mut();
                    let free = taken.iter().all(|(_, k)| *k != hotkey);
                    if free {
                        taken.push((Some(action), hotkey));
                    }
                    free
                },
            );
            (granted, self.calls.take())
        }
    }

    fn key(text: &str) -> Hotkey {
        Hotkey::parse(text).expect("a hotkey")
    }

    /// A taskbar that answers `slow` messages too late, though it does as they say, and
    /// what it holds: the icon, and whether it knows the version.
    #[derive(Default)]
    struct Tray {
        slow: u32,
        icon: bool,
        version: bool,
    }

    impl Tray {
        fn try_place(&mut self) -> bool {
            place(|message| {
                let took = match message {
                    NIM_ADD if !self.icon => {
                        self.icon = true;
                        true
                    }
                    NIM_MODIFY => self.icon,
                    NIM_SETVERSION => {
                        self.version = self.icon;
                        self.icon
                    }
                    _ => false,
                };
                let late = self.slow > 0;
                self.slow = self.slow.saturating_sub(1);
                took && !late
            })
        }
    }

    #[test]
    fn an_icon_the_taskbar_was_too_busy_for_is_put_there_later() {
        for slow in 0..10 {
            let mut tray = Tray {
                slow,
                ..Tray::default()
            };
            let mut placed = Placed::default();
            placed.tried(tray.try_place());
            for _ in 0..60 {
                if placed.due() {
                    placed.tried(tray.try_place());
                }
            }
            assert!(tray.icon && tray.version && placed.there(), "{slow}");
        }
    }

    #[test]
    fn tries_grow_further_apart_and_stop_once_it_is_there() {
        let mut placed = Placed::default();
        assert!(!placed.due(), "there at first");
        placed.tried(false);
        let mut tried = Vec::new();
        for poll in 1..=200 {
            if placed.due() {
                tried.push(poll);
                placed.tried(false);
            }
        }
        assert_eq!(tried, [1, 3, 7, 15, 31, 63, 123, 183]);
        placed.tried(true);
        assert!((0..100).all(|_| !placed.due()));
        // The taskbar lost it: soon again.
        placed.tried(false);
        assert!(placed.due());
    }

    #[test]
    fn asking_again_for_a_taken_key_leaves_the_others_registered() {
        let windows = Windows::default();
        windows.taken.borrow_mut().push((None, key("Alt+F10")));
        let mut held = Vec::new();
        let wanted = [(Save, "Alt+F10"), (Marker, "Alt+F9")];
        let (granted, calls) = windows.set(&mut held, &wanted);
        assert_eq!(granted, [false, true]);
        assert_eq!(calls, ["ask Save", "ask Marker"]);
        assert_eq!(held, [(Marker, key("Alt+F9"))]);
        // Asked again while the other program holds it, then after it let go.
        let (granted, calls) = windows.set(&mut held, &wanted);
        assert_eq!(
            (granted, calls),
            (vec![false, true], vec!["ask Save".into()])
        );
        windows.taken.borrow_mut().retain(|(a, _)| a.is_some());
        let (granted, calls) = windows.set(&mut held, &wanted);
        assert_eq!(
            (granted, calls),
            (vec![true, true], vec!["ask Save".into()])
        );
        assert_eq!(held.len(), 2);
    }

    #[test]
    fn two_actions_can_trade_their_keys() {
        let windows = Windows::default();
        let mut held = Vec::new();
        windows.set(
            &mut held,
            &[(Save, "F9"), (Marker, "F10"), (Retarget, "F8")],
        );
        let (granted, calls) = windows.set(&mut held, &[(Save, "F10"), (Marker, "F9")]);
        assert_eq!(granted, [true, true]);
        assert_eq!(
            calls,
            [
                "release Save",
                "release Marker",
                "release Retarget",
                "ask Save",
                "ask Marker"
            ]
        );
        assert_eq!(held, [(Save, key("F10")), (Marker, key("F9"))]);
    }
}
