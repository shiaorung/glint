//! The tray icon, on a thread of its own: a taskbar that hangs holds a call about it for
//! half a minute, and the hotkeys never wait for that.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use glint_core::tokens::Tokens;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFY_ICON_MESSAGE, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

use crate::service::TrayState;
use crate::win::icon;

const TRAY_ID: u32 = 1;
/// How long one poll of an icon that is not there yet lasts.
const POLL: Duration = Duration::from_secs(1);
/// How long closing waits for the taskbar to take the icon away.
const LEAVE: Duration = Duration::from_secs(1);

/// Something for the icon to do.
enum Ask {
    /// Show this state.
    Show(TrayState),
    /// The taskbar is a new one: go there again.
    Again,
    /// Windows' settings changed: the taskbar may be light now, or dark.
    Themed,
}

/// The icon's thread, from the shell's side: nothing here waits for the taskbar.
pub struct Tray {
    asks: Option<Sender<Ask>>,
    left: Receiver<()>,
}

impl Tray {
    /// Puts the icon in the tray. Its clicks come to `hwnd` as `message`.
    pub fn start(hwnd: HWND, message: u32, tokens: Tokens) -> Self {
        let (asks, heard) = mpsc::channel();
        let (leaving, left) = mpsc::channel();
        let hwnd = hwnd.0 as isize;
        let started = std::thread::Builder::new()
            .name("glint-tray".into())
            .spawn(move || {
                let mut icon = Icon {
                    hwnd: HWND(hwnd as *mut std::ffi::c_void),
                    message,
                    tokens,
                    image: None,
                    light: false,
                    state: TrayState::Idle,
                    placed: Placed::default(),
                };
                icon.add();
                icon.follow(&heard);
                icon.remove();
                let _ = leaving.send(());
            });
        if let Err(error) = started {
            tracing::error!(%error, "no tray icon");
        }
        Self {
            asks: Some(asks),
            left,
        }
    }

    fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(ask);
        }
    }

    /// Shows `state`.
    pub fn show(&self, state: TrayState) {
        self.ask(Ask::Show(state));
    }

    /// Explorer restarted: the tray is empty again.
    pub fn again(&self) {
        self.ask(Ask::Again);
    }

    /// Windows' settings changed.
    pub fn themed(&self) {
        self.ask(Ask::Themed);
    }

    /// Takes the icon away. A taskbar that does not answer lets it go once the process
    /// has ended.
    pub fn close(&mut self) {
        self.asks = None;
        let _ = self.left.recv_timeout(LEAVE);
    }
}

/// The icon as its thread keeps it.
struct Icon {
    hwnd: HWND,
    message: u32,
    tokens: Tokens,
    image: Option<HICON>,
    /// Whether the image was drawn for a light taskbar.
    light: bool,
    state: TrayState,
    placed: Placed,
}

impl Icon {
    /// Does what is asked, and tries again while the icon is not there, until nobody is
    /// left to ask.
    fn follow(&mut self, asks: &Receiver<Ask>) {
        loop {
            let heard = if self.placed.there() {
                asks.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                asks.recv_timeout(POLL)
            };
            match heard {
                Ok(Ask::Show(state)) => self.show(state),
                Ok(Ask::Again) => self.add(),
                // It would be lost on a taskbar that went light or dark.
                Ok(Ask::Themed) if self.light != icon::light_taskbar() => self.show(self.state),
                Err(RecvTimeoutError::Timeout) if self.placed.due() => self.add(),
                Ok(Ask::Themed) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: self.message,
            hIcon: self.image.unwrap_or_default(),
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

    fn redraw(&mut self) {
        self.light = icon::light_taskbar();
        let fresh = icon::create(&self.tokens, self.state, self.light);
        if let Some(old) = std::mem::replace(&mut self.image, fresh) {
            // SAFETY: the old icon is ours and no longer shown after the modify below.
            let _ = unsafe { DestroyIcon(old) };
        }
    }

    fn add(&mut self) {
        self.redraw();
        let mut data = self.data();
        let there = place(|message| {
            if message == NIM_SETVERSION {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            }
            // SAFETY: `data` describes the shell's window and our icon.
            unsafe { Shell_NotifyIconW(message, &data) }.as_bool()
        });
        self.placed.tried(there);
        if !there {
            tracing::warn!("the taskbar did not take the tray icon");
        }
    }

    fn show(&mut self, state: TrayState) {
        self.state = state;
        self.redraw();
        if self.placed.there() {
            let data = self.data();
            // SAFETY: as in `add`.
            let there = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool();
            self.placed.tried(there);
        }
    }

    fn remove(&mut self) {
        let data = self.data();
        // SAFETY: removes our icon; then frees it.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            if let Some(image) = self.image.take() {
                let _ = DestroyIcon(image);
            }
        }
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
    /// The longest wait between two tries, in polls.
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

#[cfg(test)]
mod tests {
    use super::{NIM_ADD, NIM_MODIFY, NIM_SETVERSION, Placed, place};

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
}
