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
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetMessageW,
    HICON, KillTimer, MSG, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer,
    TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION,
    WM_HOTKEY, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

use glint_core::ipc::Show;
use glint_overlay::tray::{Choice, Out};
use glint_overlay::tray_window;

use crate::service::{Event, TrayCommand, TrayState};
use crate::win::{detect, icon};

/// Tray icon callbacks.
const WM_TRAY: u32 = WM_APP + 1;
/// The control thread changed the tray state.
pub const WM_SET_TRAY: u32 = WM_APP + 2;
/// The control thread wants new hotkeys (sent synchronously).
pub const WM_HOTKEYS: u32 = WM_APP + 3;
/// The control thread is done; close the shell.
pub const WM_QUIT_SHELL: u32 = WM_APP + 4;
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
    tray_state: TrayState,
    taskbar_created: u32,
    detector: detect::Detector,
    hotkeys: Vec<HotkeyAction>,
    config_path: PathBuf,
    config_stamp: Option<SystemTime>,
    profiles_path: PathBuf,
    profiles_stamp: Option<SystemTime>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Creates the hidden window, the tray icon and the poll timer on this thread.
pub fn create(
    events: Sender<Event>,
    clock: Arc<dyn Clock>,
    shared: Arc<Shared>,
    config_path: PathBuf,
    profiles_path: PathBuf,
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
    let config_stamp = modified(&config_path);
    let profiles_stamp = modified(&profiles_path);
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            hwnd,
            events,
            clock,
            shared,
            tokens: Tokens::builtin(),
            icon: None,
            tray_state: TrayState::Idle,
            taskbar_created,
            detector: detect::Detector::default(),
            hotkeys: Vec::new(),
            config_path,
            config_stamp,
            profiles_path,
            profiles_stamp,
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

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// `profiles.toml`, if there is one: the profiles, or why they cannot be used.
pub fn read_profiles(path: &std::path::Path) -> Option<Result<Box<Profiles>, String>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => return Some(Err(error.to_string())),
    };
    Some(
        load::<Profiles>(&text)
            .map(|loaded| {
                if !loaded.unknown_keys.is_empty() {
                    tracing::warn!(keys = ?loaded.unknown_keys, "unknown profile keys ignored");
                }
                Box::new(loaded.value)
            })
            .map_err(|e| e.to_string()),
    )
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
        let fresh = icon::create(&self.tokens, self.tray_state);
        if let Some(old) = std::mem::replace(&mut self.icon, fresh) {
            // SAFETY: the old icon is ours and no longer shown after the modify below.
            let _ = unsafe { DestroyIcon(old) };
        }
    }

    fn add_tray(&mut self) {
        self.refresh_icon();
        let mut data = self.notify_data();
        // SAFETY: `data` describes our window and icon.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }

    fn set_tray(&mut self, state: TrayState) {
        self.tray_state = state;
        self.refresh_icon();
        let data = self.notify_data();
        // SAFETY: as in `add_tray`.
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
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
        for id in 0..self.hotkeys.len() {
            // SAFETY: unregisters an id this window registered before.
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), id as i32) };
        }
        let wanted = self
            .shared
            .wanted
            .lock()
            .map(|w| w.clone())
            .unwrap_or_default();
        let mut granted = Vec::with_capacity(wanted.len());
        for (id, (_, hotkey)) in wanted.iter().enumerate() {
            let (mods, vk) = virtual_key(hotkey);
            // SAFETY: registers on our window; a taken combination returns an error.
            let ok = unsafe {
                RegisterHotKey(Some(self.hwnd), id as i32, mods | MOD_NOREPEAT, vk).is_ok()
            };
            granted.push(ok);
        }
        self.hotkeys = wanted.iter().map(|(action, _)| *action).collect();
        if let Ok(mut out) = self.shared.granted.lock() {
            *out = granted;
        }
    }

    fn poll(&mut self) {
        // Sent every tick, changed or not: the control loop also uses it to notice a
        // captured window that is gone while the user stays in another app.
        let window = self.detector.foreground();
        let _ = self.events.send(Event::Foreground(window));
        let stamp = modified(&self.config_path);
        if stamp != self.config_stamp {
            self.config_stamp = stamp;
            let result = std::fs::read_to_string(&self.config_path)
                .map_err(|e| e.to_string())
                .and_then(|text| load::<Config>(&text).map_err(|e| e.to_string()))
                .map(|loaded| {
                    if !loaded.unknown_keys.is_empty() {
                        tracing::warn!(keys = ?loaded.unknown_keys, "unknown config keys ignored");
                    }
                    Box::new(loaded.value)
                });
            let _ = self.events.send(Event::Config(result));
        }
        let stamp = modified(&self.profiles_path);
        if stamp != self.profiles_stamp {
            self.profiles_stamp = stamp;
            if let Some(result) = read_profiles(&self.profiles_path) {
                let _ = self.events.send(Event::Profiles(result));
            }
        }
    }

    fn hotkey(&mut self, id: usize) {
        if let Some(action) = self.hotkeys.get(id).copied() {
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
    (mods, hotkey.key.virtual_key())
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
        _ => {
            let recreated =
                with_state(|s| s.taskbar_created != 0 && msg == s.taskbar_created).unwrap_or(false);
            if recreated {
                // Explorer restarted: the tray is empty again.
                with_state(State::add_tray);
                return LRESULT(0);
            }
            // SAFETY: forwarding the unmodified message to the default procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
