//! Free space on the clip drive, for `glint doctor` and later the low-disk event.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::path::Path;

use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::HSTRING;

/// Bytes free to this user on the volume holding `path`.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let wide = HSTRING::from(path.as_os_str());
    let mut free = 0u64;
    // SAFETY: a valid path string and one out parameter.
    unsafe { GetDiskFreeSpaceExW(&wide, Some(&mut free), None, None) }.ok()?;
    Some(free)
}
