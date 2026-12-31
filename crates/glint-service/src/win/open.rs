//! Handing a folder, a file or a web address to whatever opens it on this PC.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::ffi::OsStr;

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

/// This thread's place in a COM apartment, for the shell's objects: joined before the
/// first of them, left when dropped, after the last.
pub struct Apartment(bool);

impl Apartment {
    /// Joins this thread to one of its own.
    pub fn join() -> Self {
        // SAFETY: joins this thread to a single-threaded apartment. A thread
        // already in one stays there (S_FALSE, still counted); one in another
        // kind fails, and is not left either.
        let joined =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self(joined.is_ok())
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the CoInitializeEx that succeeded in `join`.
            unsafe { CoUninitialize() };
        }
    }
}

/// Opens `target` with `args` (empty for none), on a thread of its own: another
/// program may stand in for Explorer or the browser, and nothing that records or draws
/// waits for it to answer.
pub fn open(target: impl AsRef<OsStr>, args: &str) {
    let (target, args) = (HSTRING::from(target.as_ref()), HSTRING::from(args));
    let _ = std::thread::Builder::new()
        .name("glint-open".into())
        .spawn(move || {
            let _com = Apartment::join();
            let mut asked = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                // The thread ends once this returns, so it is done by then. No error
                // box: it could come up over a game.
                fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                lpVerb: w!("open"),
                lpFile: PCWSTR(target.as_ptr()),
                lpParameters: PCWSTR(args.as_ptr()),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            // SAFETY: a structure of its own size whose terminated strings outlive the
            // call; no window and no item list is passed.
            if let Err(error) = unsafe { ShellExecuteExW(&mut asked) } {
                tracing::warn!(%error, %target, "not opened");
            }
        });
}
