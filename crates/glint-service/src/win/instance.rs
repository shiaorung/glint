//! One service per user session, through a named mutex.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

/// Holds the mutex for the life of the process.
pub struct Instance(HANDLE);

impl Instance {
    /// Claims the session's service mutex. `None` if another service holds it.
    pub fn claim() -> Option<Self> {
        // SAFETY: creates or opens a named mutex in this session's namespace; the
        // last-error read right after tells which.
        unsafe {
            let handle = CreateMutexW(None, true, w!(r"Local\Glint.Service")).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self(handle))
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
