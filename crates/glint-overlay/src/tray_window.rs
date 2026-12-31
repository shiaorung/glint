//! The tray's menu on screen: a layered popup on the service's shell
//! thread, drawn on the CPU as the overlay is (`crate::tray` decides everything).
//! Unlike the overlay it takes the focus, so it hears the keys and closes when
//! another window takes over; its messages come through the shell's own loop, with
//! frames on a timer only while something moves or a resting hand is due. It is
//! kept out of captures, and lives until its way out ends.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "the menu's window is Win32 calls")]

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

use glint_core::clock::{Clock, Timestamp};
use glint_core::config::Look;
use glint_core::tokens::Tokens;
use glint_ui::text::Fonts;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, KillTimer, SW_SHOW, SetForegroundWindow, SetTimer, ShowWindow, WA_INACTIVE,
    WINDOW_EX_STYLE, WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER,
};
use windows::core::w;

use crate::layered::Layered;
use crate::tray::{Key, Menu, Out, place};

/// The hand left the window (`WM_MOUSELEAVE`), once asked with `TrackMouseEvent`.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// The menu's one timer: its next frame, or a resting hand's moment.
const TIMER: usize = 1;
/// Between frames while something moves: about 60 a second, as the overlay.
const FRAME_MS: u32 = 16;

thread_local! {
    /// The menu open on this thread, or on its way out.
    static OPEN: RefCell<Option<Popup>> = const { RefCell::new(None) };
    /// The face its words are set in, and the font it was loaded for: loaded at the
    /// first open, then kept.
    static FONTS: RefCell<Option<(String, Fonts)>> = const { RefCell::new(None) };
}

/// The theme and the font the menu opens in: set from the service's thread, read
/// on the shell's.
static LOOK: Mutex<Option<Look>> = Mutex::new(None);

/// The menu opens in `look` from now on.
pub fn wear(look: &Look) {
    *LOOK.lock().unwrap_or_else(PoisonError::into_inner) = Some(look.clone());
}

/// The fonts for the family `font`; the embedded ones, which take no reading, for
/// Glint's own.
fn fonts<'a>(kept: &'a mut Option<(String, Fonts)>, font: &str) -> &'a mut Fonts {
    if kept.as_ref().is_none_or(|(name, _)| name != font) {
        let own = font.is_empty() || font == glint_ui::text::FAMILY;
        let new = if own {
            Fonts::embedded()
        } else {
            Fonts::with_system(font)
        };
        *kept = Some((font.to_owned(), new));
    }
    &mut kept
        .get_or_insert_with(|| (String::new(), Fonts::embedded()))
        .1
}

struct Popup {
    menu: Menu,
    window: Layered,
    tokens: Tokens,
    /// The font it is set in.
    font: String,
    clock: Arc<dyn Clock>,
    heard: Box<dyn Fn(Out)>,
    /// Windows was asked to say when the hand leaves.
    tracking: bool,
}

/// Opens the tray's menu where the hand opened it (`anchor`, physical px), with
/// Pause or Resume as `paused` says; one already open goes at once. `heard` is
/// called on this thread, at once, with what was chosen, and when a press or a key
/// opens the flyout (the select cue). Must run on a thread that pumps messages,
/// while it may take the foreground (the tray's click gives the shell that).
pub fn open(anchor: (i32, i32), paused: bool, clock: Arc<dyn Clock>, heard: Box<dyn Fn(Out)>) {
    drop(OPEN.with(|o| o.borrow_mut().take()));
    let look = LOOK.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let look = look.unwrap_or_default();
    let tokens = Tokens::of(&look);
    let (work, scale) = display(anchor);
    let placed = place(anchor, work, scale, &tokens);
    let reduced = crate::window::system_reduced_motion();
    let now = clock.now();
    let menu = FONTS.with_borrow_mut(|f| {
        Menu::open(placed, paused, reduced, now, &tokens, fonts(f, &look.font))
    });
    let window = match Layered::new(
        w!("GlintTrayMenu"),
        Some(proc),
        WINDOW_EX_STYLE(0),
        menu.placed().window,
    ) {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the tray's menu has no window");
            return;
        }
    };
    window.exclude_from_capture();
    let hwnd = window.hwnd;
    let mut popup = Popup {
        menu,
        window,
        tokens,
        font: look.font,
        clock,
        heard,
        tracking: false,
    };
    popup.frame(now);
    OPEN.with(|o| *o.borrow_mut() = Some(popup));
    // SAFETY: our own window, shown and given the focus outside any borrow of
    // `OPEN`, since both send it messages at once.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// The work area (left, top, right, bottom) of the display under `p`, and its scale.
fn display(p: (i32, i32)) -> ([i32; 4], f64) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = (96u32, 96u32);
    // SAFETY: the nearest display always exists; plain out-parameters.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: p.0, y: p.1 }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
    }
    let r = info.rcWork;
    ([r.left, r.top, r.right, r.bottom], f64::from(dpi.0) / 96.0)
}

impl Popup {
    fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// Client px to the menu's logical px.
    fn logical(&self, lparam: LPARAM) -> (f64, f64) {
        let x = f64::from((lparam.0 & 0xffff) as u16 as i16);
        let y = f64::from(((lparam.0 >> 16) & 0xffff) as u16 as i16);
        let k = self.menu.placed().scale;
        (x / k, y / k)
    }

    /// What the menu said, passed on.
    fn tell(&self, out: Option<Out>) {
        if let Some(out) = out {
            (self.heard)(out);
        }
    }

    /// Draws the menu as it is at `now`, and sets the timer for what comes next.
    fn frame(&mut self, now: Timestamp) {
        let scene = self.menu.scene(now, &self.tokens);
        let scale = self.menu.placed().scale;
        let drawn = FONTS.with_borrow_mut(|f| {
            let fonts = fonts(f, &self.font);
            self.window.render(&scene, &self.tokens, scale, fonts)
        });
        if let Err(error) = drawn {
            tracing::warn!(%error, "the tray's menu was not drawn");
        }
        let next = if self.menu.moving(now) {
            Some(FRAME_MS)
        } else {
            self.menu.due().map(|at| {
                let wait = at.saturating_since(now).as_millis();
                u32::try_from(wait).unwrap_or(u32::MAX).max(1)
            })
        };
        // SAFETY: our own window's timer; setting it again replaces it.
        unsafe {
            match next {
                Some(ms) => {
                    SetTimer(Some(self.window.hwnd), TIMER, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(self.window.hwnd), TIMER);
                }
            }
        }
    }

    /// Handles one message; false when it is not the menu's.
    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
        let now = self.now();
        let tokens = &self.tokens;
        match msg {
            WM_MOUSEMOVE => {
                if !self.tracking {
                    let mut leave = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.window.hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: asks for WM_MOUSELEAVE on our own window.
                    self.tracking = unsafe { TrackMouseEvent(&mut leave) }.is_ok();
                }
                let at = self.logical(lparam);
                self.menu.point(Some(at), now, tokens);
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.menu.point(None, now, tokens);
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                let at = self.logical(lparam);
                self.menu.press(at, now);
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let at = self.logical(lparam);
                let out = self.menu.release(at, now, tokens);
                self.tell(out);
            }
            WM_KEYDOWN => {
                let Some(key) = key(VIRTUAL_KEY(wparam.0 as u16)) else {
                    return true;
                };
                let out = self.menu.key(key, now, tokens);
                self.tell(out);
            }
            WM_ACTIVATE if (wparam.0 & 0xffff) as u32 == WA_INACTIVE => {
                self.menu.close(now, tokens);
            }
            WM_TIMER if wparam.0 == TIMER => self.menu.tick(now, tokens),
            _ => return false,
        }
        self.frame(now);
        true
    }
}

/// The menu's key for a virtual key, if it answers it.
fn key(vk: VIRTUAL_KEY) -> Option<Key> {
    Some(match vk {
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_RETURN | VK_SPACE => Key::Enter,
        VK_ESCAPE => Key::Escape,
        _ => return None,
    })
}

extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // A message sent while the menu is busy (it is being shown or taken down) goes
    // to Windows as it is.
    let handled = OPEN.with(|o| {
        let Ok(mut open) = o.try_borrow_mut() else {
            return None;
        };
        let popup = open.as_mut().filter(|p| p.window.hwnd == hwnd)?;
        let handled = popup.handle(msg, wparam, lparam);
        let gone = popup.menu.gone(popup.now());
        Some((handled, gone.then(|| open.take())))
    });
    if let Some((handled, gone)) = handled {
        // Its way out has ended: the window goes, outside the borrow.
        drop(gone);
        if handled {
            return LRESULT(0);
        }
    }
    // SAFETY: forwarding the unmodified message to the default procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
