//! The Windows calls behind the setup: LZMS (the system's Compression API), the
//! user's known folders, the registry under the current user, the Start menu
//! shortcut, and asking a running Glint to quit.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, HWND, LPARAM, WAIT_ABANDONED, WAIT_OBJECT_0,
    WPARAM,
};
use windows::Win32::Storage::Compression::{
    COMPRESS_ALGORITHM_LZMS, COMPRESSOR_HANDLE, CloseCompressor, CloseDecompressor, Compress,
    CreateCompressor, CreateDecompressor, DECOMPRESSOR_HANDLE, Decompress,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile,
};
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW,
    RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, ReleaseMutex, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Programs, FOLDERID_UserProgramFiles, IShellLinkW, KF_FLAG_CREATE, KNOWN_FOLDER_FLAG,
    SHGetKnownFolderPath, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowW, GetWindowThreadProcessId, IDRETRY, IsWindow, IsWindowVisible,
    MB_ICONERROR, MB_RETRYCANCEL, MessageBoxW, PostMessageW, SMTO_BLOCK, SendMessageTimeoutW,
    WM_CLOSE, WM_NULL,
};
use windows::core::{BOOL, GUID, HSTRING, Interface, Owned, PWSTR};

use crate::install::Quit;
use crate::plan::{APP_EXE, SERVICE_EXE, Value, runs_as};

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

/// The SHA-256 of `bytes`, as lowercase hex (a pinned file, checked at package
/// time).
pub fn sha256(bytes: &[u8]) -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut digest = [0u8; 32];
    // SAFETY: the SHA-256 pseudo-handle needs no opening; the input and the
    // 32-byte output are valid slices for the call.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) };
    status.ok().map_err(failed("SHA-256"))?;
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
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

/// Waits for process `pid` to end, at most until `until`.
fn wait_for(pid: u32, until: Instant) -> bool {
    // SAFETY: the handle is opened only to wait on, and closed.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return true;
        };
        let process = Owned::new(process);
        let left = until.saturating_duration_since(Instant::now());
        WaitForSingleObject(*process, left.as_millis() as u32) == WAIT_OBJECT_0
    }
}

/// What became of the processes `pids` once `wait` is up.
fn waited(pids: &[u32], wait: Duration) -> Quit {
    let until = Instant::now() + wait;
    if pids.is_empty() {
        Quit::NotRunning
    } else if pids.iter().all(|pid| wait_for(*pid, until)) {
        Quit::Ended
    } else {
        Quit::StillEnding
    }
}

/// The full path of a process's program as it is now, if it can be read. Its handle must
/// allow that query.
fn image_of(process: &Owned<HANDLE>) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    let name = PWSTR(buf.as_mut_ptr());
    // SAFETY: a live handle; the buffer's length is passed in and the written length
    // read back.
    unsafe { QueryFullProcessImageNameW(**process, PROCESS_NAME_WIN32, name, &mut len) }.ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(
        &buf[..len as usize],
    )))
}

/// Process `pid`, opened for `access`, if it runs `program` from the install folder `dir`.
/// While the handle is held no other process gets that number.
fn ours(
    pid: u32,
    access: PROCESS_ACCESS_RIGHTS,
    dir: &Path,
    program: &str,
) -> Option<Owned<HANDLE>> {
    let access = access | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: the handle is closed by its owner.
    let process = unsafe { Owned::new(OpenProcess(access, false, pid).ok()?) };
    runs_as(&image_of(&process)?, dir, program).then_some(process)
}

/// The processes that run `program` from the install folder `dir`, a window or none.
fn running(dir: &Path, program: &str) -> Vec<u32> {
    let mut pids = vec![0u32; 1024];
    loop {
        let size = std::mem::size_of_val(&pids[..]) as u32;
        let mut filled = 0u32;
        // SAFETY: the buffer is passed with its size in bytes; how much was filled is read
        // back.
        if unsafe { EnumProcesses(pids.as_mut_ptr(), size, &mut filled) }.is_err() {
            return Vec::new();
        }
        // Filled to its end there may be more.
        if filled < size {
            pids.truncate(filled as usize / size_of::<u32>());
            break;
        }
        pids.resize(pids.len() * 2, 0);
    }
    let own = |pid: &u32| ours(*pid, PROCESS_ACCESS_RIGHTS(0), dir, program).is_some();
    pids.retain(own);
    pids
}

/// A top-level window, and the process it belongs to.
struct Top {
    hwnd: HWND,
    pid: u32,
}

impl Top {
    fn all() -> Vec<Self> {
        unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` is the address of the Vec below, alive for EnumWindows.
            let found = unsafe { &mut *(lparam.0 as *mut Vec<Top>) };
            let mut pid = 0u32;
            // SAFETY: a plain query on a window handle Windows just gave.
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            found.push(Top { hwnd, pid });
            BOOL(1)
        }
        let mut found: Vec<Self> = Vec::new();
        // SAFETY: the callback only pushes into `found`, which outlives the call.
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
        found
    }

    fn visible(&self) -> bool {
        // SAFETY: a plain query; a window that is gone is not visible.
        unsafe { IsWindowVisible(self.hwnd) }.as_bool()
    }

    /// Asks it to close, as its close button would.
    fn close(&self) {
        // SAFETY: posts a message; no memory is shared.
        let _ = unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// Closes the app running from the install folder `dir`, as its close button would, and
/// waits for it to end. One whose window is closed already may still have something to
/// write or to send.
pub fn close_app(dir: &Path, wait: Duration) -> Quit {
    let pids = running(dir, APP_EXE);
    let its = |w: &Top| pids.contains(&w.pid) && w.visible();
    Top::all().into_iter().filter(its).for_each(|w| w.close());
    waited(&pids, wait)
}

/// Asks the running service to quit, as its tray's Quit does, and waits for it: the one
/// with a window of this class, wherever it runs from, and any from the install folder
/// `dir`.
pub fn stop_service(dir: &Path, window_class: &str, wait: Duration) -> Quit {
    let mut pids = running(dir, SERVICE_EXE);
    let class = HSTRING::from(window_class);
    // SAFETY: finds a window by its class, a terminated name.
    let window = unsafe { FindWindowW(&class, None) }.ok();
    if let Some(hwnd) = window {
        let mut pid = 0u32;
        // SAFETY: a plain query on that window.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        Top { hwnd, pid }.close();
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    let quit = waited(&pids, wait);
    // One that writes clips goes on answering while it does.
    if quit == Quit::StillEnding && window.is_some_and(|w| hangs(w, ANSWER_WAIT)) {
        return Quit::Hung;
    }
    quit
}

/// How long a window has to answer: as long as Windows gives one.
const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// Whether the window `hwnd` is there and does not answer in `wait`.
fn hangs(hwnd: HWND, wait: Duration) -> bool {
    let ms = wait.as_millis() as u32;
    // SAFETY: a message with no meaning, sent to find out whether it is taken; no memory
    // is shared.
    let answer =
        unsafe { SendMessageTimeoutW(hwnd, WM_NULL, WPARAM(0), LPARAM(0), SMTO_BLOCK, ms, None) };
    // SAFETY: a plain query; one that has gone meanwhile is ending.
    answer.0 == 0 && unsafe { IsWindow(Some(hwnd)) }.as_bool()
}

/// How long a process that was ended has to be gone: Windows closes its files first.
const END_WAIT: Duration = Duration::from_secs(5);

/// Ends what still runs `program` from the install folder `dir`, and nothing else.
pub fn end(dir: &Path, program: &str) -> Quit {
    let pids = running(dir, program);
    for pid in &pids {
        if let Some(process) = ours(*pid, PROCESS_TERMINATE, dir, program) {
            // SAFETY: a handle opened to end the process it is, which was just seen to
            // run Glint's own program.
            let _ = unsafe { TerminateProcess(*process, 1) };
        }
    }
    match waited(&pids, END_WAIT) {
        Quit::NotRunning | Quit::Ended => Quit::Ended,
        quit @ (Quit::StillEnding | Quit::Hung) => quit,
    }
}

/// Held while this setup works, so another started meanwhile (a second double-click:
/// it shows no window) leaves its files alone.
pub struct Claim(Option<Owned<HANDLE>>);

impl Claim {
    /// The mutex `name`, `None` if another setup still holds it after `wait`.
    pub fn take(name: &str, wait: Duration) -> Option<Self> {
        // SAFETY: a mutex under a terminated name, owned and closed by the claim; the
        // wait takes it for this thread, also from a setup that ended holding it.
        unsafe {
            let Ok(mutex) = CreateMutexW(None, false, &HSTRING::from(name)) else {
                return Some(Self(None)); // better two at once than none
            };
            let mutex = Owned::new(mutex);
            let taken = WaitForSingleObject(*mutex, wait.as_millis() as u32);
            (taken == WAIT_OBJECT_0 || taken == WAIT_ABANDONED).then_some(Self(Some(mutex)))
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(mutex) = &self.0 {
            // SAFETY: taken by this thread in `take`.
            let _ = unsafe { ReleaseMutex(**mutex) };
        }
    }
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
    fn sha256_matches_the_standard_s_examples() {
        // FIPS 180-2's examples.
        assert_eq!(
            sha256(b"").expect("hashed"),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256(b"abc").expect("hashed"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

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
    fn one_setup_at_a_time_works() {
        let name = format!(r"Local\GlintTest.Setup.{}", std::process::id());
        let first = Claim::take(&name, Duration::ZERO).expect("free");
        let second = move |wait| std::thread::spawn(move || Claim::take(&name, wait).is_some());
        assert!(!second.clone()(Duration::ZERO).join().expect("asked"));
        // One started by the first to go on after it waits for it to end.
        let waits = second(Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50));
        drop(first);
        assert!(waits.join().expect("asked"));
    }

    #[test]
    fn nothing_running_means_nothing_to_stop() {
        let wait = Duration::from_millis(10);
        let dir = tempfile::tempdir().expect("dir");
        assert_eq!(stop_service(dir.path(), NO_CLASS, wait), Quit::NotRunning);
        assert_eq!(close_app(dir.path(), wait), Quit::NotRunning);
        assert_eq!(end(dir.path(), APP_EXE), Quit::Ended);
    }

    /// A class no window has: a test asks no real service to quit.
    const NO_CLASS: &str = "GlintNoSuchWindowClass";

    /// A program that knows nothing of being asked to quit, run for a minute at most.
    struct Stubborn(std::process::Child);

    impl Stubborn {
        fn start(at: &Path) -> Self {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let ping = std::env::var("SystemRoot").expect("Windows") + r"\System32\ping.exe";
            std::fs::copy(ping, at).expect("copy");
            let child = std::process::Command::new(at)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            Self(child.expect("runs"))
        }

        fn runs(&mut self) -> bool {
            self.0.try_wait().expect("asked").is_none()
        }
    }

    impl Drop for Stubborn {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Ended is only what runs Glint's own program from its own folder: not a Glint from
    /// elsewhere, nor another program in that folder.
    #[test]
    fn only_glint_s_own_programs_in_its_own_folder_are_ended() {
        let (here, elsewhere) = (tempfile::tempdir(), tempfile::tempdir());
        let (here, elsewhere) = (here.expect("dir"), elsewhere.expect("dir"));
        let wait = Duration::from_millis(100);
        let mut app = Stubborn::start(&here.path().join(APP_EXE));
        let mut service = Stubborn::start(&here.path().join(SERVICE_EXE));
        let mut game = Stubborn::start(&here.path().join("game.exe"));
        let mut other = Stubborn::start(&elsewhere.path().join(APP_EXE));
        assert_eq!(close_app(here.path(), wait), Quit::StillEnding);
        assert_eq!(stop_service(here.path(), NO_CLASS, wait), Quit::StillEnding);
        assert!(app.runs() && service.runs(), "asked, not ended");
        assert_eq!(end(here.path(), APP_EXE), Quit::Ended);
        assert!(!app.runs());
        assert!(service.runs() && game.runs() && other.runs());
        // One an update moved aside while it ran, before it could be ended.
        let aside = here.path().join(crate::plan::aside(SERVICE_EXE, 0));
        std::fs::rename(here.path().join(SERVICE_EXE), aside).expect("moved");
        assert_eq!(end(here.path(), SERVICE_EXE), Quit::Ended);
        assert!(!service.runs());
        assert!(game.runs() && other.runs());
        assert_eq!(close_app(here.path(), wait), Quit::NotRunning);
    }

    /// A window whose thread takes its messages answers; one whose thread is stuck hangs,
    /// and one that is gone does neither.
    #[test]
    fn only_a_window_that_takes_no_message_hangs() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, MSG, PM_REMOVE, PeekMessageW, WINDOW_EX_STYLE, WINDOW_STYLE,
        };
        use windows::core::w;
        const WAIT: Duration = Duration::from_millis(300);
        for stuck in [false, true] {
            let (made, window) = std::sync::mpsc::channel();
            let (stop, stopped) = std::sync::mpsc::channel::<()>();
            let thread = std::thread::spawn(move || {
                let (ex, style) = (WINDOW_EX_STYLE(0), WINDOW_STYLE(0));
                // SAFETY: a hidden window of a class of Windows' own, which goes with this
                // thread.
                let hwnd = unsafe {
                    CreateWindowExW(
                        ex,
                        w!("STATIC"),
                        None,
                        style,
                        0,
                        0,
                        1,
                        1,
                        None,
                        None,
                        None,
                        None,
                    )
                };
                made.send(hwnd.expect("window").0 as isize).expect("told");
                while stopped.try_recv().is_err() {
                    let mut msg = MSG::default();
                    // SAFETY: this thread's own queue and a message of its own.
                    let mut take = || unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) };
                    // Taking one is enough: a message sent is answered while it looks.
                    if !stuck {
                        let _ = take();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let hwnd = HWND(window.recv().expect("made") as *mut _);
            assert_eq!(hangs(hwnd, WAIT), stuck);
            stop.send(()).expect("told");
            thread.join().expect("ended");
            assert!(!hangs(hwnd, WAIT), "it has gone");
        }
    }

    #[test]
    fn the_known_folders_are_the_users_own() {
        // Only read: the test makes nothing.
        let programs = user_programs(false).expect("programs");
        assert!(programs.ends_with("Programs"), "{}", programs.display());
        assert!(start_menu().expect("start menu").is_dir());
    }
}
