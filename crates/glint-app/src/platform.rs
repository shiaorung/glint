//! What the app asks of Windows: one instance, the animation setting, the pickers,
//! opening a folder or a page, and starting with Windows. Elsewhere these answer
//! plainly, so the app still builds and runs.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![cfg_attr(
    windows,
    expect(unsafe_code, reason = "FFI module: each block states its invariant")
)]

/// Held while this is the app's only instance in the session.
pub struct Instance(#[cfg(windows)] windows::Win32::Foundation::HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        #[cfg(windows)]
        // SAFETY: the handle came from CreateMutexW and is closed once.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// The work area of the display with handle `monitor`: all of it but the taskbar,
/// in the desktop's pixels. `None` when that display is gone.
#[cfg(windows)]
pub fn work_area(monitor: isize) -> Option<glint_ui::scene::Rect> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: fills a plain struct whose size is set; a handle no longer valid is
    // refused.
    let known = unsafe { GetMonitorInfoW(HMONITOR(monitor as *mut _), &mut info) }.as_bool();
    let r = info.rcWork;
    known.then(|| {
        glint_ui::scene::Rect::new(
            f64::from(r.left),
            f64::from(r.top),
            f64::from(r.right - r.left),
            f64::from(r.bottom - r.top),
        )
    })
}

/// Whether Windows has the window maximized.
#[cfg(windows)]
pub fn zoomed(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsZoomed;
    // SAFETY: a plain query; a handle no longer valid is not maximized.
    unsafe { IsZoomed(HWND(hwnd as *mut _)) }.as_bool()
}

/// Claims the app's single instance, or `None` when another app window runs.
#[cfg(windows)]
pub fn claim() -> Option<Instance> {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::w;
    // SAFETY: a named mutex in this session; the name is a static wide string.
    let handle = unsafe { CreateMutexW(None, true, w!(r"Local\Glint.App")) }.ok()?;
    // SAFETY: reads this thread's last error, set by CreateMutexW just above.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: closing the handle this call opened.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
        }
        return None;
    }
    Some(Instance(handle))
}

/// Claims the app's single instance (always granted off Windows).
#[cfg(not(windows))]
pub fn claim() -> Option<Instance> {
    Some(Instance())
}

/// The local date and time.
#[cfg(windows)]
pub fn local_now() -> glint_core::calendar::CivilTime {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: fills a plain struct with the local time.
    let t = unsafe { GetLocalTime() };
    glint_core::calendar::CivilTime {
        year: i32::from(t.wYear),
        month: t.wMonth as u8,
        day: t.wDay as u8,
        hour: t.wHour as u8,
        minute: t.wMinute as u8,
        second: t.wSecond as u8,
    }
}

/// The date and time in UTC (no zone off Windows).
#[cfg(not(windows))]
pub fn local_now() -> glint_core::calendar::CivilTime {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    glint_core::calendar::CivilTime::from_unix(unix, 0)
}

/// Whether Windows' "animation effects" are off.
#[cfg(windows)]
pub fn reduced_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    use windows::core::BOOL;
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

/// What Windows takes for a double click, as its mouse settings have it.
#[cfg(windows)]
pub fn double_click() -> crate::app::DoubleClick {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXDOUBLECLK, SM_CYDOUBLECLK,
    };
    // SAFETY: plain reads of the system's settings.
    let (ms, w, h) = unsafe {
        (
            GetDoubleClickTime(),
            GetSystemMetrics(SM_CXDOUBLECLK),
            GetSystemMetrics(SM_CYDOUBLECLK),
        )
    };
    crate::app::DoubleClick {
        time: std::time::Duration::from_millis(u64::from(ms)),
        // The first press is in the middle of the square the second has to be in.
        reach: (f64::from(w) / 2.0, f64::from(h) / 2.0),
    }
}

/// Windows' own defaults, off Windows.
#[cfg(not(windows))]
pub fn double_click() -> crate::app::DoubleClick {
    crate::app::DoubleClick::default()
}

/// Whether reduced motion is asked for (never, off Windows).
#[cfg(not(windows))]
pub fn reduced_motion() -> bool {
    false
}

/// What a picker gave: a path, nothing when it was closed without a choice, or why it
/// could not be shown or its choice not taken.
pub type Picked = Result<Option<String>, String>;

/// The Windows folder picker, owned by window `hwnd`.
#[cfg(windows)]
pub fn pick_folder(hwnd: isize) -> Picked {
    use windows::Win32::UI::Shell::FOS_PICKFOLDERS;
    show_picker(hwnd, FOS_PICKFOLDERS, None)
}

/// The folder picker for the clips folder: one that cannot be written is not taken.
pub fn pick_clips_folder(hwnd: isize) -> Picked {
    let picked = pick_folder(hwnd)?;
    if let Some(folder) = &picked {
        glint_core::fsx::takes_clips(std::path::Path::new(folder))
            .map_err(|error| format!("{folder}: {error}"))?;
    }
    Ok(picked)
}

/// The Windows file picker for an image source (PNG, JPEG, GIF, WebP), owned by
/// window `hwnd`.
#[cfg(windows)]
pub fn pick_image(hwnd: isize) -> Picked {
    pick_file(
        hwnd,
        glint_ui::strings::IMAGE_FILES,
        "*.png;*.jpg;*.jpeg;*.gif;*.webp",
    )
}

/// The Windows file picker for a video source (the containers Media Foundation
/// plays: MP4, MOV, MKV, WebM, WMV, AVI), owned by window `hwnd`.
#[cfg(windows)]
pub fn pick_video(hwnd: isize) -> Picked {
    pick_file(
        hwnd,
        glint_ui::strings::VIDEO_FILES,
        "*.mp4;*.m4v;*.mov;*.mkv;*.webm;*.wmv;*.avi",
    )
}

/// No video picker off Windows.
#[cfg(not(windows))]
pub fn pick_video(_hwnd: isize) -> Picked {
    Ok(None)
}

/// The Windows file picker for one file matching `spec`, its filter named `name`,
/// owned by window `hwnd`.
#[cfg(windows)]
fn pick_file(hwnd: isize, name: &str, spec: &str) -> Picked {
    use windows::Win32::UI::Shell::FOS_FILEMUSTEXIST;
    show_picker(hwnd, FOS_FILEMUSTEXIST, Some((name, spec)))
}

/// Shows Windows' picker, or what stands in for it, over window `hwnd`.
#[cfg(windows)]
fn show_picker(
    hwnd: isize,
    wanted: windows::Win32::UI::Shell::FILEOPENDIALOGOPTIONS,
    filter: Option<(&str, &str)>,
) -> Picked {
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, PCWSTR};
    let filter = filter.map(|(name, spec)| (HSTRING::from(name), HSTRING::from(spec)));
    let _com = glint_service::win::open::Apartment::join();
    let show = || -> windows::core::Result<Option<String>> {
        // SAFETY: COM is joined on this thread; the filter strings outlive the dialog;
        // the result string is freed with CoTaskMemFree after copying.
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(dialog.GetOptions()? | wanted | FOS_FORCEFILESYSTEM)?;
            if let Some((name, spec)) = &filter {
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(spec.as_ptr()),
                }])?;
            }
            match dialog.Show(Some(HWND(hwnd as *mut _))) {
                Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
                shown => shown?,
            }
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let text = path.to_string();
            CoTaskMemFree(Some(path.0.cast()));
            Ok(Some(text?))
        }
    };
    show().map_err(|error| error.to_string())
}

/// No image picker off Windows.
#[cfg(not(windows))]
pub fn pick_image(_hwnd: isize) -> Picked {
    Ok(None)
}

/// The Windows file picker for a program (`.exe`), owned by window `hwnd` (for app
/// tracks and game lists).
#[cfg(windows)]
pub fn pick_program(hwnd: isize) -> Picked {
    pick_file(hwnd, glint_ui::strings::PROGRAMS, "*.exe")
}

/// No program picker off Windows.
#[cfg(not(windows))]
pub fn pick_program(_hwnd: isize) -> Picked {
    Ok(None)
}

/// The per-user Run key: what Windows starts at sign-in.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager's Startup tab keeps each Run entry's switch.
pub const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// Glint's value name under both.
pub const RUN_VALUE: &str = "Glint";

/// The Run entry's command: the service, quoted, as it lives in a folder that may
/// hold spaces.
pub fn run_command(service: &std::path::Path) -> String {
    format!("\"{}\"", service.display())
}

/// Whether Task Manager lets a Run entry start: its StartupApproved value, when
/// there is one, starts with an even byte (2 or 6) when allowed and an odd one
/// (3 or 7) when switched off there.
pub fn approved(value: Option<&[u8]>) -> bool {
    value.is_none_or(|v| v.first().is_none_or(|b| b & 1 == 0))
}

/// Whether Glint starts with Windows: its Run entry is there and Task Manager lets
/// it start. `None` when the registry cannot be read.
#[cfg(windows)]
pub fn startup() -> Option<bool> {
    let Ok(run) = registry::read(RUN_KEY, RUN_VALUE) else {
        return None;
    };
    if run.is_none() {
        return Some(false);
    }
    let allowed = registry::read(APPROVED_KEY, RUN_VALUE).ok()?;
    Some(approved(allowed.as_deref()))
}

/// Not known off Windows.
#[cfg(not(windows))]
pub fn startup() -> Option<bool> {
    None
}

/// Starts the service with Windows, or stops it from doing so. On, the Run
/// entry names the service beside this app, and a switch-off left by Task Manager
/// is cleared, so the switch here means what it shows. Off, both go.
#[cfg(windows)]
pub fn set_startup(on: bool) -> Result<(), String> {
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let service = exe
            .parent()
            .map(|dir| dir.join("glint-service.exe"))
            .filter(|p| p.exists())
            .ok_or("the service is not beside the app")?;
        registry::write_text(RUN_KEY, RUN_VALUE, &run_command(&service))?;
    } else {
        registry::delete(RUN_KEY, RUN_VALUE)?;
    }
    registry::delete(APPROVED_KEY, RUN_VALUE)
}

/// Nothing to set off Windows.
#[cfg(not(windows))]
pub fn set_startup(_on: bool) -> Result<(), String> {
    Err("not on Windows".into())
}

/// What this PC is made of: its graphics card with the most memory of its own, its
/// processor and its memory. What Windows does not say is left out.
#[cfg(windows)]
pub fn pc() -> crate::advice::Pc {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    use windows::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory;
    // SAFETY: a plain call; the factory is released with its last reference.
    let factory: Option<IDXGIFactory1> = unsafe { CreateDXGIFactory1() }.ok();
    let cards = (0..).map_while(|i| {
        let factory = factory.as_ref()?;
        // SAFETY: the factory lives; past the last adapter it answers with an error,
        // and the description is a plain struct.
        unsafe { factory.EnumAdapters1(i).ok()?.GetDesc1() }.ok()
    });
    let best = cards.max_by_key(|card| card.DedicatedVideoMemory);
    let mut kilobytes = 0u64;
    // SAFETY: fills one integer; on failure it stays 0, which reads as not known.
    let _ = unsafe { GetPhysicallyInstalledSystemMemory(&mut kilobytes) };
    crate::advice::Pc {
        graphics: best.map_or_else(String::new, |card| text_of(&card.Description)),
        processor: registry::processor().unwrap_or_default(),
        memory_gb: (kilobytes >> 20) as u32,
    }
}

/// Not known off Windows.
#[cfg(not(windows))]
pub fn pc() -> crate::advice::Pc {
    crate::advice::Pc::default()
}

/// The text in a buffer of UTF-16, up to its end mark.
#[cfg(windows)]
fn text_of(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// The few registry calls start-with-Windows needs, all under the current user, and the
/// processor's name.
#[cfg(windows)]
mod registry {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_ANY, RegDeleteKeyValueW,
        RegGetValueW, RegSetKeyValueW,
    };
    use windows::core::HSTRING;

    /// The processor's name, as Windows shows it.
    pub(super) fn processor() -> Option<String> {
        const KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
        let bytes = read_under(HKEY_LOCAL_MACHINE, KEY, "ProcessorNameString").ok()??;
        let (wide, _) = bytes.as_chunks::<2>();
        let wide: Vec<u16> = wide.iter().map(|b| u16::from_le_bytes(*b)).collect();
        Some(super::text_of(&wide))
    }

    /// A value's bytes, `None` when it is not there.
    pub(super) fn read(key: &str, value: &str) -> Result<Option<Vec<u8>>, String> {
        read_under(HKEY_CURRENT_USER, key, value)
    }

    fn read_under(root: HKEY, key: &str, value: &str) -> Result<Option<Vec<u8>>, String> {
        let (key, value) = (HSTRING::from(key), HSTRING::from(value));
        let mut size = 0u32;
        // SAFETY: terminated strings; the first call only asks the size.
        let first =
            unsafe { RegGetValueW(root, &key, &value, RRF_RT_ANY, None, None, Some(&mut size)) };
        if first == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if first != ERROR_SUCCESS {
            return Err(format!("registry read: {}", first.0));
        }
        let mut data = vec![0u8; size as usize];
        // SAFETY: `data` holds `size` bytes, as the call is told.
        let second = unsafe {
            RegGetValueW(
                root,
                &key,
                &value,
                RRF_RT_ANY,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if second != ERROR_SUCCESS {
            return Err(format!("registry read: {}", second.0));
        }
        data.truncate(size as usize);
        Ok(Some(data))
    }

    /// Sets a text value, making the key if it is missing.
    pub(super) fn write_text(key: &str, value: &str, text: &str) -> Result<(), String> {
        let (key, value) = (HSTRING::from(key), HSTRING::from(value));
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is terminated and its byte length is passed with it.
        let done = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &value,
                REG_SZ.0,
                Some(wide.as_ptr().cast()),
                (wide.len() * 2) as u32,
            )
        };
        if done == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("registry write: {}", done.0))
        }
    }

    /// Removes a value; one that is not there is already gone.
    pub(super) fn delete(key: &str, value: &str) -> Result<(), String> {
        let (key, value) = (HSTRING::from(key), HSTRING::from(value));
        // SAFETY: terminated strings.
        let done = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &value) };
        if done == ERROR_SUCCESS || done == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("registry delete: {}", done.0))
        }
    }
}

/// The window subclass's id: Glint's own, one per window.
#[cfg(windows)]
const EDGES: usize = 0x6C17;

/// The id of the subclass that hears Windows' settings change and the
/// service's tray.
#[cfg(windows)]
const HEARS: usize = 0x6C18;

/// The message an app started while one is open sends that one, registered by this
/// name: bring yourself forward, showing the place in `wParam`.
#[cfg(windows)]
const SHOW_MESSAGE: windows::core::PCWSTR = windows::core::w!("Glint.Show");

/// What the window heard from outside.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// Windows says a system setting changed (`WM_SETTINGCHANGE`): what the app
    /// follows live is read again, reduced motion.
    Settings,
    /// Another start of the app handed it a place to show.
    Show(glint_core::ipc::Show),
}

/// The registered show message's number.
#[cfg(windows)]
fn show_message() -> u32 {
    use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    // SAFETY: a static, terminated name.
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(SHOW_MESSAGE) })
}

/// Keeps the window off the screen while it counts as shown and is drawn to (`on`), or
/// puts it there once what was drawn last has reached the desktop.
#[cfg(windows)]
pub fn cloak(hwnd: isize, on: bool) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmFlush, DwmSetWindowAttribute};
    use windows::core::BOOL;
    let value = BOOL::from(on);
    // SAFETY: our own window's handle; the attribute is a BOOL of the size given.
    let done = unsafe {
        if !on && let Err(error) = DwmFlush() {
            tracing::debug!(%error, "the desktop was not waited for");
        }
        DwmSetWindowAttribute(
            HWND(hwnd as *mut _),
            DWMWA_CLOAK,
            std::ptr::from_ref(&value).cast(),
            size_of::<BOOL>() as u32,
        )
    };
    if let Err(error) = done {
        tracing::warn!(%error, on, "the window's cloak");
    }
}

/// Calls `heard` on the window's thread each time Windows says a system setting
/// changed, or another start of the app hands it a place, for as long as the
/// window lives. False when the window could not be watched.
#[cfg(windows)]
pub fn watch(hwnd: isize, heard: Box<dyn Fn(Heard)>) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::SetWindowSubclass;
    // Registered before any message can need it.
    show_message();
    // The callback is kept for the life of the process: the subclass, which
    // Windows removes with the window, reads it on every message.
    let data = Box::into_raw(Box::new(heard)) as usize;
    // SAFETY: the window was made on this thread and outlives the subclass;
    // `data` points to a boxed callback that is never freed, so it stays valid
    // for every call of `hears`.
    unsafe { SetWindowSubclass(HWND(hwnd as *mut _), Some(hears), HEARS, data) }.as_bool()
}

/// The subclass: passes every message on, then tells the shell what it heard.
#[cfg(windows)]
unsafe extern "system" fn hears(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use glint_core::ipc::Show;
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE;
    // SAFETY: Windows calls this for this window's messages, on its thread; the
    // next procedure answers first.
    let answer = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    let what = if msg == WM_SETTINGCHANGE {
        Some(Heard::Settings)
    } else if msg == show_message() {
        Some(Heard::Show(if wparam.0 == 1 {
            Show::Clips
        } else {
            Show::AsItWas
        }))
    } else {
        None
    };
    if let Some(what) = what {
        // SAFETY: `data` is the boxed callback `watch` gave this subclass and
        // never frees.
        let heard = unsafe { &*(data as *const Box<dyn Fn(Heard)>) };
        heard(what);
    }
    answer
}

/// Brings the app window already open forward, restored if it was minimized, and
/// hands it `show`. This start of the app was given the foreground by
/// whoever started it (the tray, the Start menu), and passes it on. False when no
/// window of the app's is open.
#[cfg(windows)]
pub fn bring_forward(show: glint_core::ipc::Show) -> bool {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, PostMessageW, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    let class = windows::core::HSTRING::from(glint_core::ipc::APP_WINDOW_CLASS);
    // SAFETY: finds a top-level window of the app's own class; `class` outlives
    // the call.
    let Ok(window) = (unsafe { FindWindowW(&class, None) }) else {
        return false;
    };
    let place = usize::from(show == glint_core::ipc::Show::Clips);
    // SAFETY: the app's own window: restored, brought forward and sent the
    // registered show message, which it answers on its own thread.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
        PostMessageW(Some(window), show_message(), WPARAM(place), LPARAM(0)).is_ok()
    }
}

/// No other window off Windows.
#[cfg(not(windows))]
pub fn bring_forward(_show: glint_core::ipc::Show) -> bool {
    false
}

/// A move of the window, started and not yet ended.
#[cfg(windows)]
static MOVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The window is full screen: like maximized, it has no edges.
#[cfg(windows)]
static FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tells the edges whether the window is full screen.
#[cfg(windows)]
pub fn set_full(on: bool) {
    FULL.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// No edges off Windows.
#[cfg(not(windows))]
pub fn set_full(_on: bool) {}

/// Lets Windows size the frameless window from its edges: within
/// `grip` logical px of a side the window says it is that side, so Windows shows
/// the sizing pointer, sizes the window and snaps it as it does any other.
/// Maximized, it has no edges. False when the window could not be given them.
#[cfg(windows)]
pub fn sizable_edges(hwnd: isize, grip: f64) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::SetWindowSubclass;
    let grip_milli = (grip.max(0.0) * 1000.0).round() as usize;
    // SAFETY: the window was made on this thread and outlives the subclass, which
    // Windows removes with it; `edges` is a plain function of the program.
    unsafe { SetWindowSubclass(HWND(hwnd as *mut _), Some(edges), EDGES, grip_milli) }.as_bool()
}

/// The sides of the display `on` is on that a taskbar hides at: left, top, right,
/// bottom.
#[cfg(windows)]
fn hidden_taskbars(on: &windows::Win32::Foundation::RECT) -> [bool; 4] {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
    };
    use windows::Win32::UI::Shell::{
        ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, APPBARDATA, SHAppBarMessage,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: plain queries into a local whose size is set.
    let known = unsafe {
        let monitor = MonitorFromRect(on, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info)
    };
    [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM].map(|side| {
        let mut asked = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            uEdge: side,
            rc: info.rcMonitor,
            ..APPBARDATA::default()
        };
        // SAFETY: a query of the shell with a local whose size is set.
        known.as_bool() && unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut asked) } != 0
    })
}

/// The subclass: answers which part of the window a point is on, gives the press
/// back once a move ends, and keeps a maximized window clear of a hidden taskbar.
#[cfg(windows)]
unsafe extern "system" fn edges(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    grip_milli: usize,
) -> windows::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;

    use crate::chrome::Edge;
    use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP,
        HTTOPLEFT, HTTOPRIGHT, IsZoomed, NCCALCSIZE_PARAMS, PostMessageW, WM_EXITSIZEMOVE,
        WM_LBUTTONUP, WM_NCCALCSIZE, WM_NCHITTEST,
    };
    // SAFETY: Windows calls this for this window's messages, on its thread; the
    // next procedure (winit's) answers first.
    let answer = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    // A move started from the window's own press ended in Windows' loop, which
    // took the button's release: hand winit one, so its capture is let go and the
    // app hears the release, as winit's own move does.
    if msg == WM_EXITSIZEMOVE && MOVING.swap(false, Ordering::Relaxed) {
        // SAFETY: posting to this thread's own window.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), LPARAM(0)) };
        return answer;
    }
    if msg == WM_DRAG_FILES {
        let paths = (DRAGGED.lock()).map_or_else(|_| Vec::new(), |mut p| std::mem::take(&mut *p));
        if paths.is_empty() {
            return answer;
        }
        // Here and not where it was asked for: Windows' own loop runs until the drop,
        // and winit's handler has returned. That loop takes the button's release too.
        if let Err(error) = glint_share::win::drag_files(hwnd.0 as isize, &paths) {
            tracing::warn!(%error, "not dragged out");
        }
        // SAFETY: posting to this thread's own window.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_LBUTTONUP, WPARAM(0), LPARAM(0)) };
        return LRESULT(0);
    }
    if msg == WM_NCCALCSIZE && wparam.0 != 0 && !FULL.load(Ordering::Relaxed) {
        // SAFETY: a plain query of this window.
        if unsafe { IsZoomed(hwnd) }.as_bool() {
            // SAFETY: with a wParam, this message's lParam points to its parameters
            // for as long as it is handled; the first rect is the window's own area,
            // which winit has just set to the display's work area.
            let own = unsafe { &mut (*(lparam.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0] };
            let rect = [own.left, own.top, own.right, own.bottom];
            [own.left, own.top, own.right, own.bottom] =
                crate::chrome::clear_of_taskbars(rect, hidden_taskbars(own));
        }
        return answer;
    }
    if msg != WM_NCHITTEST || answer.0 != HTCLIENT as isize {
        return answer;
    }
    let mut rect = RECT::default();
    // SAFETY: plain queries of this window into a local.
    let (zoomed, placed, dpi) = unsafe {
        (
            IsZoomed(hwnd).as_bool(),
            GetWindowRect(hwnd, &mut rect).is_ok(),
            GetDpiForWindow(hwnd),
        )
    };
    if zoomed || FULL.load(Ordering::Relaxed) || !placed {
        return answer;
    }
    // The point, in screen px, packed as two signed words.
    let x = f64::from((lparam.0 & 0xFFFF) as u16 as i16) - f64::from(rect.left);
    let y = f64::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16) - f64::from(rect.top);
    let (w, h) = (
        f64::from(rect.right - rect.left),
        f64::from(rect.bottom - rect.top),
    );
    let grip = grip_milli as f64 / 1000.0 * f64::from(dpi.max(1)) / 96.0;
    let part = match crate::chrome::edge(x, y, w, h, grip) {
        Some(Edge::Left) => HTLEFT,
        Some(Edge::Right) => HTRIGHT,
        Some(Edge::Top) => HTTOP,
        Some(Edge::Bottom) => HTBOTTOM,
        Some(Edge::TopLeft) => HTTOPLEFT,
        Some(Edge::TopRight) => HTTOPRIGHT,
        Some(Edge::BottomLeft) => HTBOTTOMLEFT,
        Some(Edge::BottomRight) => HTBOTTOMRIGHT,
        None => return answer,
    };
    LRESULT(part as isize)
}

/// The files the message [`drag_files`] posts takes with the pointer.
#[cfg(windows)]
static DRAGGED: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Asks this window for what is in `DRAGGED`: a private message.
#[cfg(windows)]
const WM_DRAG_FILES: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

/// Hands `paths` to the pointer, asked while the main button is down: where it is let
/// go takes copies of them.
#[cfg(windows)]
pub fn drag_files(hwnd: isize, paths: Vec<std::path::PathBuf>) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    if let Ok(mut dragged) = DRAGGED.lock() {
        *dragged = paths;
    }
    // SAFETY: this thread's window. The press's capture is let go, so the drag that
    // starts once this handler returns can take the pointer.
    unsafe {
        let _ = ReleaseCapture();
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut _)),
            WM_DRAG_FILES,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

/// Moves the window with the pointer, as a title bar does: asked while
/// the main button is down, Windows moves it (and snaps it) until it comes up.
/// winit's own move is not used: it ignores every later move and size once one
/// fails to start.
#[cfg(windows)]
pub fn drag_window(hwnd: isize) {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, HTCAPTION, PostMessageW, WM_NCLBUTTONDOWN,
    };
    let mut at = POINT::default();
    // SAFETY: reads the pointer into a local.
    if unsafe { GetCursorPos(&mut at) }.is_err() {
        return;
    }
    let packed = (i32::from(at.y as i16) << 16) | i32::from(at.x as u16);
    MOVING.store(true, Ordering::Relaxed);
    // SAFETY: this thread's window. The press's capture is let go, so the posted
    // title-bar press starts Windows' own move once this handler returns.
    unsafe {
        let _ = ReleaseCapture();
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut _)),
            WM_NCLBUTTONDOWN,
            WPARAM(HTCAPTION as usize),
            LPARAM(packed as isize),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_managers_switch_reads_from_the_first_byte() {
        assert!(approved(None), "no switch: allowed");
        assert!(approved(Some(&[2, 0, 0, 0])));
        assert!(approved(Some(&[6, 0])));
        assert!(!approved(Some(&[3, 0, 0, 0])));
        assert!(!approved(Some(&[7])));
    }

    /// Every Windows PC names its processor; a card and the memory are named where
    /// Windows knows them.
    #[cfg(windows)]
    #[test]
    fn this_pc_s_parts_are_named() {
        let pc = pc();
        assert!(
            !pc.processor.is_empty() && !pc.processor.contains('\0'),
            "{pc:?}"
        );
    }

    #[test]
    fn the_run_command_is_quoted() {
        let path = std::path::Path::new(r"C:\Users\a b\Glint\glint-service.exe");
        assert_eq!(
            run_command(path),
            r#""C:\Users\a b\Glint\glint-service.exe""#
        );
    }
}

/// No folder picker off Windows.
#[cfg(not(windows))]
pub fn pick_folder(_hwnd: isize) -> Picked {
    Ok(None)
}
