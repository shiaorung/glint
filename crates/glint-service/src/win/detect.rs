//! The foreground window as a [`Window`]: which process and
//! executable, its version resource's name and company, whether it covers its
//! monitor or most of it, whether it is an overlay or the shell, and, for an app
//! nothing vouches for yet, the launcher among its parents, whether Windows' own
//! game list names it and how hard it renders. Reads only public window, process,
//! registry and performance-counter information; nothing is injected into the game
//! and no game process is opened for more than its image name.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use glint_core::games::{self, Foreground, Geometry, Process, Rect, tree_roots};
use glint_core::identity::{self, Version};
use glint_core::ipc::{AppWindow, Display};
use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_ITEMS, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
    RegGetValueW, RegOpenKeyExW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW,
    GetForegroundWindow, GetShellWindow, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, WS_CAPTION, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_THICKFRAME,
};
use windows::core::BOOL;
use windows::core::{HSTRING, PWSTR};

use crate::logic::gpu::render_load;
use crate::service::{MainDisplay, RunningApp, Window};
use crate::win::gpu::RenderLoad;

/// How long Windows' game list is trusted before it is read again, while an app
/// filling the screen is unproven (a game is added to it as it starts).
const LISTED_FOR: Duration = Duration::from_secs(5);

/// How long one reading of the GPU counters serves, and the shortest span one
/// covers: every window judged in the same tick shares it, the next tick takes a
/// new one, and no rate is taken over a few milliseconds.
const SAMPLE_FOR: Duration = Duration::from_millis(500);

/// Processes remembered at most: their launchers and GPU peaks are forgotten past
/// this, all at once (a pid's facts outlive the process only until then).
const REMEMBERED: usize = 256;

/// Remembers what does not change for an executable or a process, so each is read
/// once: names and companies by executable path; withheld executables' names by
/// process id; launchers and the peak 3D load by process id and executable, so a
/// reused id does not inherit another program's.
#[derive(Default)]
pub struct Detector {
    names: HashMap<String, String>,
    companies: HashMap<String, String>,
    exes: HashMap<u32, String>,
    launchers: HashMap<(u32, String), Option<String>>,
    peaks: HashMap<(u32, String), u8>,
    listed: Vec<String>,
    listed_at: Option<Instant>,
    render: Option<RenderLoad>,
    sampled: Option<(Instant, Vec<(String, f64)>)>,
}

impl Detector {
    /// The foreground window, or `None` when nothing is focused.
    pub fn foreground(&mut self) -> Option<Window> {
        // SAFETY: returns a handle or null; no ownership.
        let hwnd = unsafe { GetForegroundWindow() };
        let window = if hwnd.is_invalid() {
            None
        } else {
            self.describe(hwnd)
        };
        if !window
            .as_ref()
            .is_some_and(|w| games::wants_render_load(&w.facts))
        {
            // Nothing to measure: the counters are not kept open for nothing.
            self.render = None;
            self.sampled = None;
        }
        window
    }

    fn describe(&mut self, hwnd: HWND) -> Option<Window> {
        let pid = window_pid(hwnd);
        if pid == 0 {
            return None;
        }
        let path = process_path(pid).unwrap_or_default();
        let mut exe = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if exe.is_empty() {
            // A process whose path is withheld (some anti-cheats strip even the
            // limited query right) still has a name in the process list: the
            // person's lists and the known names can match it.
            if self.exes.len() > REMEMBERED {
                self.exes.clear();
            }
            exe = self
                .exes
                .entry(pid)
                .or_insert_with(|| {
                    processes()
                        .into_iter()
                        .find(|p| p.pid == pid)
                        .map(|p| p.exe)
                        .unwrap_or_default()
                })
                .clone();
        }
        let name = if path.is_empty() {
            exe.trim_end_matches(".exe").to_owned()
        } else {
            self.names
                .entry(path.clone())
                .or_insert_with(|| display_name(&path))
                .clone()
        };
        let company = if path.is_empty() {
            String::new()
        } else {
            self.companies
                .entry(path.clone())
                .or_insert_with(|| version_string(&path, "CompanyName").unwrap_or_default())
                .clone()
        };
        // SAFETY: plain queries on a window handle; a stale handle returns false.
        let visible = unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() };
        // SAFETY: as above; returns the nearest monitor for any window.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let geometry = geometry(hwnd, monitor);
        let covers = geometry.as_ref().is_some_and(games::covers_monitor);
        let mut facts = Foreground {
            exe,
            visible,
            covers_monitor: covers,
            shell: is_shell(hwnd),
            path,
            title: title(hwnd),
            company,
            large: geometry.as_ref().is_some_and(games::is_large),
            maximized: geometry.as_ref().is_some_and(|g| g.maximized),
            overlay: is_overlay(hwnd),
            exclusive: covers && exclusive_full_screen(),
            ..Foreground::default()
        };
        // The costlier facts only for an app that fills the screen, or most of it,
        // with nothing yet to say what it is.
        if games::wants_evidence(&facts) {
            let process = (pid, facts.exe.to_ascii_lowercase());
            facts.launcher = self.launcher(&process);
            facts.listed = self.listed(&facts.path);
            if games::wants_render_load(&facts) {
                facts.gpu = self.peak(&process);
            }
        }
        Some(Window {
            facts,
            name,
            pid,
            handle: hwnd.0 as isize,
            monitor: monitor.0 as isize,
        })
    }

    /// Every process's GPU engine loads, read at most once per [`SAMPLE_FOR`].
    /// Empty until the first reading that spans one: opening the counters only
    /// starts the rate.
    fn sample(&mut self) -> Option<&[(String, f64)]> {
        let fresh = self
            .sampled
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < SAMPLE_FOR);
        if !fresh {
            if let Some(reader) = &mut self.render {
                self.sampled = reader.sample().map(|v| (Instant::now(), v));
            } else {
                self.render = RenderLoad::open();
                self.sampled = self.render.is_some().then(|| (Instant::now(), Vec::new()));
            }
        }
        self.sampled.as_ref().map(|(_, v)| v.as_slice())
    }

    /// The window `handle`, described as [`Detector::foreground`] describes the
    /// one in front (for `glint doctor --games`).
    pub fn window(&mut self, handle: isize) -> Option<Window> {
        self.describe(HWND(handle as *mut std::ffi::c_void))
    }

    /// The game launcher among the parents of `process` (its id and executable),
    /// read once per process.
    fn launcher(&mut self, process: &(u32, String)) -> Option<String> {
        if self.launchers.len() > REMEMBERED {
            self.launchers.clear();
        }
        self.launchers
            .entry(process.clone())
            .or_insert_with(|| games::launcher_of(&processes(), process.0))
            .clone()
    }

    /// Whether Windows' game list names `path`, read again at most every
    /// [`LISTED_FOR`].
    fn listed(&mut self, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let stale = self.listed_at.is_none_or(|at| at.elapsed() >= LISTED_FOR);
        if stale {
            self.listed = windows_game_list();
            self.listed_at = Some(Instant::now());
        }
        games::is_listed(path, &self.listed)
    }

    /// The most `process` has loaded a 3D engine while unproven in front, in
    /// percent; `None` until two readings a tick apart have been taken. Once it
    /// renders like a game it stays one: the counters are not read for it again.
    fn peak(&mut self, process: &(u32, String)) -> Option<u8> {
        if let Some(&peak) = self.peaks.get(process)
            && peak >= games::RENDERING
        {
            return Some(peak);
        }
        let load = self
            .sample()
            .and_then(|instances| render_load(process.0, instances))
            .map(|v| v.round() as u8);
        if self.peaks.len() > REMEMBERED {
            self.peaks.clear();
        }
        match load {
            Some(load) => {
                let peak = self.peaks.entry(process.clone()).or_insert(0);
                *peak = (*peak).max(load);
                Some(*peak)
            }
            None => self.peaks.get(process).copied(),
        }
    }
}

/// The window's title, for the few games known by it.
fn title(hwnd: HWND) -> String {
    let mut text = [0u16; 256];
    // SAFETY: writes at most the buffer's length, returning the count written.
    let len = unsafe { GetWindowTextW(hwnd, &mut text) };
    String::from_utf16_lossy(&text[..usize::try_from(len).unwrap_or(0).min(text.len())])
}

/// Whether a window is an overlay drawn over others: click-through, or layered and
/// always on top. Games' windows are neither; overlays from clipping tools, GPU
/// software and scalers are.
fn is_overlay(hwnd: HWND) -> bool {
    // SAFETY: reads the window's extended style as raw bits; a stale handle gives 0.
    let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    let has = |bit: u32| ex & bit != 0;
    has(WS_EX_TRANSPARENT.0) || (has(WS_EX_LAYERED.0) && has(WS_EX_TOPMOST.0))
}

/// Whether a Direct3D app holds the display in exclusive full screen, as the shell
/// tells apps that ask before showing a notification.
fn exclusive_full_screen() -> bool {
    // SAFETY: a plain query with no arguments.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// The executables on Windows' own game list: the Game Bar records each game it
/// recognises (and each the user marks) under the user's `GameConfigStore`, with
/// its full path. Only read, never written.
pub fn windows_game_list() -> Vec<String> {
    const CHILDREN: &str = r"System\GameConfigStore\Children";
    subkeys(HKEY_CURRENT_USER, CHILDREN)
        .into_iter()
        .filter_map(|child| {
            let key = format!(r"{CHILDREN}\{child}");
            // Type 1 is a game; other entries are the Game Bar's own bookkeeping.
            (registry_dword(HKEY_CURRENT_USER, &key, "Type") == Some(1))
                .then(|| registry_text(HKEY_CURRENT_USER, &key, "MatchedExeFullPath"))
                .flatten()
        })
        .collect()
}

/// The names of a registry key's subkeys; none when it cannot be opened. Only read.
pub fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut key = HKEY::default();
    // SAFETY: opens a key for reading into `key`, closed below.
    let opened = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) };
    if opened.is_err() {
        return out;
    }
    // A bound, should the key keep answering with errors.
    for index in 0u32..8192 {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: writes at most `len` characters of the index'th subkey's name.
        let found = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if found == ERROR_NO_MORE_ITEMS {
            break;
        }
        // A name too long for the buffer is skipped.
        if found.is_ok() {
            out.push(String::from_utf16_lossy(
                &name[..(len as usize).min(name.len())],
            ));
        }
    }
    // SAFETY: closes the key opened above, once.
    let _ = unsafe { RegCloseKey(key) };
    out
}

/// A text value (`REG_SZ`, or `REG_EXPAND_SZ` expanded), trimmed; `None` when it is
/// missing or empty. Only read.
pub fn registry_text(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let read = |data: Option<*mut std::ffi::c_void>, size: &mut u32| {
        // SAFETY: terminated names; `data`, when given, holds `size` bytes, as the
        // call is told.
        unsafe { RegGetValueW(root, &key, &value, RRF_RT_REG_SZ, None, data, Some(size)) }
    };
    let mut size = 0u32;
    if read(None, &mut size).is_err() || size < 2 {
        return None;
    }
    let mut wide = vec![0u16; (size as usize).div_ceil(2)];
    if read(Some(wide.as_mut_ptr().cast()), &mut size).is_err() {
        return None;
    }
    wide.truncate((size as usize / 2).min(wide.len()));
    let text = String::from_utf16_lossy(&wide);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A `REG_DWORD` value, `None` when it is missing.
fn registry_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let mut out = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: reads one DWORD into `out`, whose size is passed.
    let read = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut out).cast()),
            Some(&mut size),
        )
    };
    read.is_ok().then_some(out)
}

/// Whether a captured window still exists and belongs to the same process.
pub fn is_alive(window: &Window) -> bool {
    let hwnd = HWND(window.handle as *mut std::ffi::c_void);
    // SAFETY: a plain query; a stale handle returns false.
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return false;
    }
    let owner = owner_pid(hwnd);
    if owner == window.pid {
        return true;
    }
    if class_of(hwnd) != FRAME {
        return false;
    }
    match frame_app(hwnd, owner) {
        Some(app) => app == window.pid,
        // A store app's window leaves its frame while the app is suspended
        // (minimized); the frame, still open, is still the app's.
        None => true,
    }
}

/// The class of a store app's frame window.
const FRAME: &str = "ApplicationFrameWindow";

/// The process behind a window. A store app's window is a frame that belongs to
/// `ApplicationFrameHost`, with the app's own window inside it: the app is what is
/// judged, recorded and heard, so its process is the one returned. 0 when the
/// window is gone.
fn window_pid(hwnd: HWND) -> u32 {
    let owner = owner_pid(hwnd);
    if owner == 0 || class_of(hwnd) != FRAME {
        return owner;
    }
    // A suspended app's window leaves the frame: the frame's own process.
    frame_app(hwnd, owner).unwrap_or(owner)
}

/// The process that created the window, 0 when it is gone.
fn owner_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: writes the owning process id; a stale handle leaves it 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// The app inside the store frame `hwnd`, owned by process `frame`: the first child
/// window another process owns. `None` while the app is suspended.
fn frame_app(hwnd: HWND, frame: u32) -> Option<u32> {
    unsafe extern "system" fn each(child: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the address of the `Vec` below, alive and not otherwise
        // borrowed while `EnumChildWindows` runs.
        let found = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
        found.push(child);
        true.into()
    }
    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes to `children`, which outlives the call.
    let _ = unsafe { EnumChildWindows(Some(hwnd), Some(each), LPARAM(&raw mut children as isize)) };
    children
        .into_iter()
        .map(owner_pid)
        .find(|&app| app != 0 && app != frame)
}

/// A window's class name, or empty.
fn class_of(hwnd: HWND) -> String {
    let mut class = [0u16; 64];
    // SAFETY: writes at most the buffer length.
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    String::from_utf16_lossy(&class[..usize::try_from(len).unwrap_or(0).min(class.len())])
}

/// A display's effective DPI (96 is 100 %), or 0 when Windows does not say.
fn dpi(handle: isize) -> u32 {
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: two u32 out-parameters; an unknown monitor fails and leaves them 0.
    let read = unsafe {
        GetDpiForMonitor(
            HMONITOR(handle as *mut std::ffi::c_void),
            MDT_EFFECTIVE_DPI,
            &mut x,
            &mut y,
        )
    };
    if read.is_ok() { x } else { 0 }
}

/// The displays connected now, each with its monitor handle, the main one first.
/// Sizes are physical pixels: the process is per-monitor DPI aware.
pub fn displays() -> Vec<(isize, Display)> {
    unsafe extern "system" fn each(
        monitor: HMONITOR,
        _dc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: `data` is the address of the `Vec` below, alive and not otherwise
        // borrowed while `EnumDisplayMonitors` runs.
        let found = unsafe { &mut *(data.0 as *mut Vec<isize>) };
        found.push(monitor.0 as isize);
        true.into()
    }
    let mut found: Vec<isize> = Vec::new();
    // SAFETY: the callback only pushes to `found`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize)) };
    let mut out: Vec<(isize, Display)> = found
        .into_iter()
        .filter_map(|handle| {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            // SAFETY: `info` is a MONITORINFOEXW with its size set, as the call requires.
            let ok = unsafe {
                GetMonitorInfoW(
                    HMONITOR(handle as *mut std::ffi::c_void),
                    &mut info.monitorInfo,
                )
                .as_bool()
            };
            if !ok {
                return None;
            }
            let end = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let r = info.monitorInfo.rcMonitor;
            Some((
                handle,
                Display {
                    name: String::from_utf16_lossy(&info.szDevice[..end]),
                    width: u32::try_from(r.right - r.left).unwrap_or(0),
                    height: u32::try_from(r.bottom - r.top).unwrap_or(0),
                    // MONITORINFOF_PRIMARY
                    primary: info.monitorInfo.dwFlags & 1 != 0,
                    dpi: dpi(handle),
                    overlay: false,
                },
            ))
        })
        .collect();
    out.sort_by(|a, b| {
        b.1.primary
            .cmp(&a.1.primary)
            .then_with(|| a.1.name.cmp(&b.1.name))
    });
    out
}

/// Every top-level window an app shows as its own: visible, titled, unowned, not a
/// tool window, not cloaked (a suspended store app's), not the shell's. With its
/// process's executable path.
fn app_windows() -> Vec<(HWND, String)> {
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the address of the `Vec` below, alive and not otherwise
        // borrowed while `EnumWindows` runs.
        let found = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
        found.push(hwnd);
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: the callback only pushes to `found`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    found
        .into_iter()
        .filter(|&hwnd| {
            // SAFETY: plain queries on a window handle; a stale one answers false or 0.
            let shown = unsafe {
                IsWindowVisible(hwnd).as_bool()
                    && GetWindowTextLengthW(hwnd) > 0
                    && GetWindow(hwnd, GW_OWNER).map_or(true, |o| o.is_invalid())
                    && (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0) == 0
            };
            let mut cloaked = 0u32;
            // SAFETY: DWMWA_CLOAKED writes a u32 of the size given.
            let cloaked = unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    (&raw mut cloaked).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
            }
            .is_ok()
                && cloaked != 0;
            shown && !cloaked && !is_shell(hwnd)
        })
        .filter_map(|hwnd| {
            let path = process_path(window_pid(hwnd))?;
            Some((hwnd, path))
        })
        .collect()
}

/// Has Windows give this process every rectangle in physical pixels, as judging whether a
/// window fills its display needs. Called once, before anything asks for one.
pub fn see_physical_pixels() {
    // SAFETY: a setting of this process, made before it has a window. It fails only where
    // it is made already.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Every window an app shows as its own, by handle: what `glint doctor --games`
/// judges.
pub fn open_windows() -> Vec<isize> {
    app_windows()
        .into_iter()
        .map(|(hwnd, _)| hwnd.0 as isize)
        .collect()
}

/// The apps with a window that can be captured, each once, by name. Never
/// Glint's own. Names are read from the executables once each, kept in `names`.
pub fn apps_with_windows(names: &mut HashMap<String, String>) -> Vec<AppWindow> {
    named(app_windows().into_iter().map(|(_, path)| path), names)
}

/// The apps the processes `pids` run, each once, by name. Never
/// Glint's own.
pub fn apps_of(pids: &[u32], names: &mut HashMap<String, String>) -> Vec<AppWindow> {
    named(pids.iter().filter_map(|pid| process_path(*pid)), names)
}

/// Each executable of `paths` once, with its product name, by name; never Glint's.
fn named(
    paths: impl Iterator<Item = String>,
    names: &mut HashMap<String, String>,
) -> Vec<AppWindow> {
    let mut out: Vec<AppWindow> = Vec::new();
    for path in paths {
        let exe = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ours = exe.to_ascii_lowercase().starts_with("glint");
        if exe.is_empty() || ours || out.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe)) {
            continue;
        }
        let name = name_of(path, names);
        out.push(AppWindow { exe, name });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// The display name of the executable at `path`, read from it once.
fn name_of(path: String, names: &mut HashMap<String, String>) -> String {
    if let Some(name) = names.get(&path) {
        return name.clone();
    }
    let name = display_name(&path);
    names.insert(path, name.clone());
    name
}

/// The largest window of the app `exe` (compared without case), if it shows one.
pub fn window_of(exe: &str) -> Option<isize> {
    app_windows()
        .into_iter()
        .filter(|(_, path)| {
            Path::new(path)
                .file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(exe))
        })
        .max_by_key(|(hwnd, _)| {
            let mut r = RECT::default();
            // SAFETY: writes the window's rectangle; a stale handle leaves it zero.
            let _ = unsafe { GetWindowRect(*hwnd, &mut r) };
            i64::from(r.right - r.left) * i64::from(r.bottom - r.top)
        })
        .map(|(hwnd, _)| hwnd.0 as isize)
}

/// The monitor handle of the display a source naming `name` shows (empty: the main
/// one), if it is connected.
pub fn monitor_named(name: &str) -> Option<isize> {
    let found = displays();
    let list: Vec<Display> = found.iter().map(|(_, d)| d.clone()).collect();
    let display = glint_core::ipc::display_named(&list, name)?;
    found
        .iter()
        .find(|(_, d)| d.name == display.name)
        .map(|(handle, _)| *handle)
}

/// The main display, if one is connected.
pub fn main_display() -> Option<MainDisplay> {
    let displays = displays();
    let (monitor, main) = displays.first()?;
    Some(MainDisplay {
        monitor: *monitor,
        size: (main.width, main.height),
        refresh: refresh_rate(*monitor),
    })
}

/// The refresh rate of the monitor `monitor`, in Hz, if Windows reports one.
pub fn refresh_rate(monitor: isize) -> Option<u32> {
    let monitor = HMONITOR(monitor as *mut std::ffi::c_void);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW with its size set, as the call requires.
    let ok = unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool() };
    if !ok {
        return None;
    }
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: the device name comes from GetMonitorInfoW; `mode` has its size set.
    let ok = unsafe {
        EnumDisplaySettingsW(
            windows::core::PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
        .as_bool()
    };
    (ok && mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency)
}

/// Where a window sits on its monitor, or `None` when Windows does not say.
fn geometry(hwnd: HWND, monitor: HMONITOR) -> Option<Geometry> {
    let mut rect = RECT::default();
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: both out structs are valid; the process is per-monitor DPI aware, so
    // both rectangles are in physical pixels.
    let ok = unsafe {
        GetWindowRect(hwnd, &mut rect).is_ok()
            && GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool()
    };
    if !ok {
        return None;
    }
    // SAFETY: plain queries on a window handle; the style is read as raw bits.
    let (maximized, style) = unsafe {
        (
            IsZoomed(hwnd).as_bool(),
            GetWindowLongW(hwnd, GWL_STYLE) as u32,
        )
    };
    let framed = style & WS_THICKFRAME.0 != 0 || style & WS_CAPTION.0 == WS_CAPTION.0;
    let m = info.monitorInfo.rcMonitor;
    Some(Geometry {
        window: Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
        monitor: Rect {
            left: m.left,
            top: m.top,
            right: m.right,
            bottom: m.bottom,
        },
        maximized,
        framed,
    })
}

fn is_shell(hwnd: HWND) -> bool {
    // SAFETY: returns the shell's desktop window or null.
    if unsafe { GetShellWindow() } == hwnd {
        return true;
    }
    matches!(
        class_of(hwnd).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// Every running process: id, parent and executable name.
pub fn processes() -> Vec<Process> {
    let mut out = Vec::new();
    // SAFETY: a process snapshot read entry by entry into a sized struct, then
    // closed.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot, &mut entry).is_ok();
        while ok {
            let len = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            out.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                exe: String::from_utf16_lossy(&entry.szExeFile[..len]),
            });
            ok = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

/// The running roots of each of `exes` (lowercase), with display names, each read from
/// its executable once and kept in `names`.
pub fn running_apps(exes: &[String], names: &mut HashMap<String, String>) -> Vec<RunningApp> {
    let list = processes();
    let mut out = Vec::new();
    for exe in exes {
        for pid in tree_roots(&list, exe) {
            let name = process_path(pid).map_or_else(
                || exe.trim_end_matches(".exe").to_owned(),
                |path| name_of(path, names),
            );
            out.push(RunningApp {
                exe: exe.clone(),
                pid,
                name,
            });
        }
    }
    out
}

fn process_path(pid: u32) -> Option<String> {
    // SAFETY: opens with the least access that reads an image name; closed below.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

/// The name of the executable at `path` from its version resource, never an
/// engine's: the name a new clip of it is filed under.
fn display_name(path: &str) -> String {
    let read = |key| version_string(path, key).unwrap_or_default();
    let version = Version {
        product: read("ProductName"),
        description: read("FileDescription"),
    };
    identity::filed_name(&version, path)
}

/// One of an executable's version strings (`ProductName`, `FileDescription`, ...), in its
/// first language; `None` when it has none.
pub fn version_string(path: &str, key: &str) -> Option<String> {
    let wide = HSTRING::from(path);
    // SAFETY: the buffer is sized by GetFileVersionInfoSizeW; VerQueryValueW returns
    // pointers into it, read while it lives.
    unsafe {
        let size = GetFileVersionInfoSizeW(&wide, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&wide, None, size, data.as_mut_ptr().cast()).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let translation = HSTRING::from(r"\VarFileInfo\Translation");
        if !VerQueryValueW(data.as_ptr().cast(), &translation, &mut ptr, &mut len).as_bool()
            || len < 4
        {
            return None;
        }
        let pair = std::slice::from_raw_parts(ptr.cast::<u16>(), 2);
        let query = HSTRING::from(format!(
            r"\StringFileInfo\{:04x}{:04x}\{key}",
            pair[0], pair[1]
        ));
        if !VerQueryValueW(data.as_ptr().cast(), &query, &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let text = std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize);
        let text = String::from_utf16_lossy(text);
        Some(text.trim_end_matches('\0').trim().to_owned())
    }
}
