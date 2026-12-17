//! The Windows calls behind the setup: LZMS (the system's Compression API), the
//! user's known folders, the registry under the current user, the Start menu
//! shortcut, and asking a running Glint to quit.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Storage::Compression::{
    COMPRESS_ALGORITHM_LZMS, COMPRESSOR_HANDLE, CloseCompressor, CloseDecompressor, Compress,
    CreateCompressor, CreateDecompressor, DECOMPRESSOR_HANDLE, Decompress,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW,
    RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Programs, FOLDERID_UserProgramFiles, IShellLinkW, KF_FLAG_CREATE, KNOWN_FOLDER_FLAG,
    SHGetKnownFolderPath, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetWindowThreadProcessId, IDRETRY, IsWindowVisible, MB_ICONERROR,
    MB_RETRYCANCEL, MessageBoxW, PostMessageW, WM_CLOSE,
};
use windows::core::{BOOL, GUID, HSTRING, Interface, PWSTR};

use crate::plan::Value;

fn failed(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// `bytes` compressed with LZMS (the payload, at package time).
pub fn compress(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut handle = COMPRESSOR_HANDLE::default();
    // SAFETY: the compressor is created here and closed below on every path; the
    // output buffer's length is passed with it, and only what was written is kept.
    unsafe {
        CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle)
            .map_err(failed("compressor"))?;
        // LZMS output is at most a little larger than its input.
        let mut out = vec![0u8; bytes.len() + bytes.len() / 8 + 4096];
        let mut written = 0usize;
        let done = Compress(
            handle,
            Some(bytes.as_ptr().cast()),
            bytes.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            &mut written,
        );
        let _ = CloseCompressor(handle);
        done.map_err(failed("compress"))?;
        out.truncate(written);
        Ok(out)
    }
}

/// The bytes `compress` made, restored.
pub fn decompress(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut handle = DECOMPRESSOR_HANDLE::default();
    // SAFETY: the decompressor is created here and closed below on every path; the
    // first call only asks the size (the block's header says it), the second writes
    // into a buffer of that size.
    unsafe {
        CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle)
            .map_err(failed("decompressor"))?;
        let mut size = 0usize;
        let _ = Decompress(
            handle,
            Some(bytes.as_ptr().cast()),
            bytes.len(),
            None,
            0,
            Some(&mut size),
        );
        let mut out = vec![0u8; size];
        let done = Decompress(
            handle,
            Some(bytes.as_ptr().cast()),
            bytes.len(),
            Some(out.as_mut_ptr().cast()),
            out.len(),
            Some(&mut size),
        );
        let _ = CloseDecompressor(handle);
        done.map_err(failed("decompress"))?;
        out.truncate(size);
        Ok(out)
    }
}

fn known_folder(id: &GUID, create: bool) -> Result<PathBuf, String> {
    let flags = if create {
        KF_FLAG_CREATE
    } else {
        KNOWN_FOLDER_FLAG(0)
    };
    // SAFETY: the returned string is copied, then freed with CoTaskMemFree once.
    unsafe {
        let path = SHGetKnownFolderPath(id, flags, None).map_err(failed("known folder"))?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        text.map(PathBuf::from).map_err(|e| e.to_string())
    }
}

/// The user's own programs folder (`%LOCALAPPDATA%\Programs`), made if missing
/// and `create`.
pub fn user_programs(create: bool) -> Result<PathBuf, String> {
    known_folder(&FOLDERID_UserProgramFiles, create)
}

/// The user's Start menu programs folder.
pub fn start_menu() -> Result<PathBuf, String> {
    known_folder(&FOLDERID_Programs, false)
}

/// Writes `values` under `key` (made if missing) in the current user's hive.
pub fn write_values(key: &str, values: &[(&str, Value)]) -> Result<(), String> {
    let key = HSTRING::from(key);
    for (name, value) in values {
        let name = HSTRING::from(*name);
        let (kind, bytes): (u32, Vec<u8>) = match value {
            Value::Text(text) => (
                REG_SZ.0,
                text.encode_utf16()
                    .chain(std::iter::once(0))
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            ),
            Value::Number(n) => (REG_DWORD.0, n.to_le_bytes().to_vec()),
        };
        // SAFETY: terminated names; `bytes` is passed with its length.
        let done = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &name,
                kind,
                Some(bytes.as_ptr().cast()),
                bytes.len() as u32,
            )
        };
        if done != ERROR_SUCCESS {
            return Err(format!("registry write: {}", done.0));
        }
    }
    Ok(())
}

/// Removes `key` and everything under it; a key that is not there is gone already.
pub fn delete_key(key: &str) -> Result<(), String> {
    let key = HSTRING::from(key);
    // SAFETY: a terminated name under the current user's hive.
    let done = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &key) };
    if done == ERROR_SUCCESS || done == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("registry delete: {}", done.0))
    }
}

/// A text value, `None` when it is not there.
pub fn read_text(key: &str, value: &str) -> Option<String> {
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let mut size = 0u32;
    // SAFETY: terminated names; the first call asks the size, the second fills a
    // buffer of it.
    unsafe {
        let first = RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        if first != ERROR_SUCCESS {
            return None;
        }
        let mut wide = vec![0u16; (size as usize).div_ceil(2)];
        let second = RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(wide.as_mut_ptr().cast()),
            Some(&mut size),
        );
        if second != ERROR_SUCCESS {
            return None;
        }
        let end = wide.iter().position(|u| *u == 0).unwrap_or(wide.len());
        Some(String::from_utf16_lossy(&wide[..end]))
    }
}

/// Removes one value; one that is not there is gone already.
pub fn delete_value(key: &str, value: &str) -> Result<(), String> {
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    // SAFETY: terminated names.
    let done = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &value) };
    if done == ERROR_SUCCESS || done == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("registry delete: {}", done.0))
    }
}

/// Makes (or replaces) the shortcut `lnk` to `target`, started in `dir`, showing
/// `icon`.
pub fn shortcut(lnk: &Path, target: &Path, dir: &Path, icon: &Path) -> Result<(), String> {
    // SAFETY: COM on this thread for this call; the link object and its file
    // interface are released when they drop; all strings outlive the calls.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(failed("shell link"))?;
        link.SetPath(&HSTRING::from(target.as_os_str()))
            .map_err(failed("shortcut target"))?;
        link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))
            .map_err(failed("shortcut folder"))?;
        link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)
            .map_err(failed("shortcut icon"))?;
        let file: IPersistFile = link.cast().map_err(failed("shortcut file"))?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)
            .map_err(failed("shortcut save"))
    }
}

/// Waits for process `pid` to end, at most `wait`.
fn wait_for(pid: u32, wait: Duration) -> bool {
    // SAFETY: the handle is opened only to wait on, and closed.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return true;
        };
        let ended = WaitForSingleObject(process, wait.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(process);
        ended
    }
}

/// Asks the running service to quit, as its tray's Quit does, and waits for it.
/// True when none is running any more.
pub fn stop_service(window_class: &str, wait: Duration) -> bool {
    let class = HSTRING::from(window_class);
    // SAFETY: finds a window by class and posts it WM_CLOSE; no memory is shared.
    unsafe {
        let Ok(hwnd) = FindWindowW(&class, None) else {
            return true;
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
            return false;
        }
        wait_for(pid, wait)
    }
}

/// The full path of process `pid`'s program, if it can be read.
fn image_of(pid: u32) -> Option<PathBuf> {
    // SAFETY: the handle is opened for a name query only and closed; the buffer's
    // length is passed in and the written length read back.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

/// Closes every visible window of programs running from `exe` (the app from the
/// install folder), as its close button would, and waits for them to end.
pub fn close_windows_of(exe: &Path, wait: Duration) -> bool {
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the address of the Vec below, alive for EnumWindows.
        let found = unsafe { &mut *(lparam.0 as *mut Vec<(HWND, u32)>) };
        // SAFETY: plain queries on a window handle Windows just gave.
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                found.push((hwnd, pid));
            }
        }
        BOOL(1)
    }
    let mut windows: Vec<(HWND, u32)> = Vec::new();
    // SAFETY: the callback only pushes into `windows`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut windows as *mut _ as isize)) };
    let want = exe.display().to_string().to_lowercase();
    let mut pids = Vec::new();
    for (hwnd, pid) in windows {
        let ours = image_of(pid).is_some_and(|p| p.display().to_string().to_lowercase() == want);
        if ours {
            // SAFETY: posts WM_CLOSE to a window of the app; nothing is shared.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            if !pids.contains(&pid) {
                pids.push(pid);
            }
        }
    }
    pids.into_iter().all(|pid| wait_for(pid, wait))
}

/// A failure the user must see (the setup has no window of its own), with its
/// action: Retry or Cancel, which Windows names in the user's language. True for
/// Retry.
pub fn ask_retry(text: &str) -> bool {
    let (text, caption) = (
        HSTRING::from(text),
        HSTRING::from(glint_ui::strings::APP_NAME),
    );
    // SAFETY: terminated strings that outlive the modal call.
    unsafe { MessageBoxW(None, &text, &caption, MB_RETRYCANCEL | MB_ICONERROR) == IDRETRY }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lzms_gives_back_what_it_took_and_shrinks_repetition() {
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let small = compress(&bytes).expect("compressed");
        assert!(small.len() < bytes.len() / 10, "{} bytes", small.len());
        assert_eq!(decompress(&small).expect("restored"), bytes);
        assert!(decompress(b"not lzms at all").is_err());
        assert_eq!(decompress(&[]).expect("empty"), Vec::<u8>::new());
    }

    #[test]
    fn registry_values_are_written_read_and_removed_under_a_throwaway_key() {
        let key = format!(r"Software\GlintTest\setup-{}", std::process::id());
        write_values(
            &key,
            &[
                ("Name", Value::Text("Glint é".into())),
                ("Size", Value::Number(7)),
            ],
        )
        .expect("write");
        assert_eq!(read_text(&key, "Name").as_deref(), Some("Glint é"));
        assert_eq!(read_text(&key, "Size"), None, "a number is not text");
        delete_value(&key, "Name").expect("delete value");
        delete_value(&key, "Name").expect("deleting again is fine");
        assert_eq!(read_text(&key, "Name"), None);
        delete_key(&key).expect("delete key");
        delete_key(&key).expect("deleting again is fine");
        let _ = delete_key(r"Software\GlintTest");
    }

    #[test]
    fn a_shortcut_is_written_where_it_is_asked() {
        let dir = tempfile::tempdir().expect("dir");
        let lnk = dir.path().join("Glint.lnk");
        let target = std::env::current_exe().expect("exe");
        shortcut(&lnk, &target, dir.path(), &dir.path().join("glint.ico")).expect("shortcut");
        let bytes = std::fs::read(&lnk).expect("read");
        assert_eq!(&bytes[..4], &[0x4C, 0, 0, 0], "a shell link header");
    }

    #[test]
    fn nothing_running_means_nothing_to_stop() {
        assert!(stop_service(
            "GlintNoSuchWindowClass",
            Duration::from_millis(10)
        ));
        let nowhere = std::env::temp_dir().join("glint-no-such-program.exe");
        assert!(close_windows_of(&nowhere, Duration::from_millis(10)));
    }

    #[test]
    fn the_known_folders_are_the_users_own() {
        // Only read: the test makes nothing.
        let programs = user_programs(false).expect("programs");
        assert!(programs.ends_with("Programs"), "{}", programs.display());
        assert!(start_menu().expect("start menu").is_dir());
    }
}
