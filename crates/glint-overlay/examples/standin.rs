//! Dev tool (Windows): a stand-in game that checks the
//! overlay never takes focus or clicks. Not shipped.
//!
//! `standin <seconds> [click]` covers the primary monitor with one flat grey, a
//! colour the overlay never uses, so a capture of it shows the overlay or nothing.
//! Every 50 ms it looks for Glint's overlay window, and while it is visible:
//! - is the stand-in still the foreground window?
//! - does `WindowFromPoint` on a 5 × 5 grid over the overlay ever find the overlay?
//!
//! With `click`, the first time the overlay shows it clicks the middle of it once
//! (then puts the cursor back) and checks the click reached the stand-in.
//!
//! With `interact=<s>`, the first time the overlay shows after `s` seconds it holds
//! Ctrl+Alt (set `interact = "Ctrl+Alt"` in the config) for `HOLD`, checks the
//! overlay became hit-testable, clicks the chip in its corner, and watches the
//! overlay stay while held and leave after. With `hud` as well, the HUD
//! row is in the corner: the chip is one row further in, and a click on the HUD
//! while held checks whether it still reaches the stand-in. Prints a report on exit.

#![allow(
    clippy::print_stdout,
    unsafe_code,
    reason = "a dev tool reporting to its terminal, over a handful of Win32 calls"
)]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    imp::main()
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod imp {
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::CreateSolidBrush;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput,
        VIRTUAL_KEY, VK_CONTROL, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GA_ROOT, GetAncestor,
        GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect, IsWindowVisible,
        KillTimer, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassExW, SM_CXSCREEN,
        SM_CYSCREEN, SW_SHOW, SetCursorPos, SetForegroundWindow, SetTimer, ShowWindow,
        TranslateMessage, WM_DESTROY, WM_LBUTTONDOWN, WNDCLASSEXW, WS_EX_APPWINDOW, WS_POPUP,
        WaitMessage,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_TRANSPARENT,
    };
    use windows::core::w;

    static CLICKS: AtomicU32 = AtomicU32::new(0);

    /// How long `interact` holds the keys: longer than an event's stay (2.5 s).
    const HOLD: Duration = Duration::from_secs(6);

    /// What `interact` saw.
    #[derive(Default)]
    struct Interact {
        /// When the keys went down.
        down: Option<Instant>,
        /// When they came up.
        up: Option<Instant>,
        /// The overlay lost `WS_EX_TRANSPARENT` while they were held.
        took_clicks: Option<bool>,
        /// The chip point hit-tested to the overlay while held.
        hit_chip: Option<bool>,
        /// Button-downs the stand-in got from the click on the chip, and whether it
        /// kept the foreground.
        clicked: Option<(u32, bool)>,
        /// Button-downs the stand-in got from a click on the HUD while held.
        hud_clicked: Option<u32>,
        /// Samples with the overlay visible while held, of all samples while held.
        visible_held: (u32, u32),
        /// The overlay was transparent to clicks again after release.
        transparent_after: Option<bool>,
        /// First sample after release with the overlay hidden.
        hidden_after: Option<Duration>,
    }

    fn keys(up: bool) {
        let key = |vk: VIRTUAL_KEY| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    ..Default::default()
                },
            },
        };
        let inputs = [key(VK_CONTROL), key(VK_MENU)];
        // SAFETY: two plain keyboard inputs.
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    }

    fn pump(for_: Duration) {
        let mut msg = MSG::default();
        let until = Instant::now() + for_;
        while Instant::now() < until {
            // SAFETY: this thread's own message queue.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn transparent(overlay: HWND) -> bool {
        // SAFETY: reads another window's style; no pointers.
        let style = unsafe { GetWindowLongPtrW(overlay, GWL_EXSTYLE) };
        style & WS_EX_TRANSPARENT.0 as isize != 0
    }

    fn click_at(x: i32, y: i32) {
        let press = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        // SAFETY: moves the cursor and sends one click.
        unsafe {
            let _ = SetCursorPos(x, y);
            let inputs = [press(MOUSEEVENTF_LEFTDOWN), press(MOUSEEVENTF_LEFTUP)];
            SendInput(&inputs, size_of::<INPUT>() as i32);
        }
    }

    /// One step of `interact`, each sample: hold, click, watch, release.
    fn interact(me: HWND, state: &mut Interact, hud: bool) {
        // SAFETY: read-only window queries and this tool's own input.
        unsafe {
            let Ok(overlay) = FindWindowW(w!("GlintOverlay"), None) else {
                return;
            };
            let visible = IsWindowVisible(overlay).as_bool();
            match (state.down, state.up) {
                (None, _) if visible => {
                    keys(false);
                    state.down = Some(Instant::now());
                    pump(Duration::from_millis(300));
                    state.took_clicks = Some(!transparent(overlay));
                    let mut r = RECT::default();
                    let _ = GetWindowRect(overlay, &mut r);
                    // Physical px per stage px: the stage is 400 wide.
                    let k = f64::from(r.right - r.left) / 400.0;
                    // The newest chip sits in the corner, right-aligned, past the HUD's
                    // row (40 px and an 8 px gap) when it is on.
                    let past_hud = if hud { (48.0 * k) as i32 } else { 0 };
                    let p = POINT {
                        x: r.right - (24.0 * k) as i32,
                        y: r.bottom - past_hud - (20.0 * k) as i32,
                    };
                    let hit = WindowFromPoint(p);
                    state.hit_chip = Some(hit == overlay || GetAncestor(hit, GA_ROOT) == overlay);
                    let mut was = POINT::default();
                    let _ = GetCursorPos(&mut was);
                    let before = CLICKS.load(Ordering::SeqCst);
                    click_at(p.x, p.y);
                    pump(Duration::from_millis(200));
                    let got = CLICKS.load(Ordering::SeqCst) - before;
                    state.clicked = Some((got, GetForegroundWindow() == me));
                    if hud {
                        // The HUD's right end, in the very corner row.
                        let before = CLICKS.load(Ordering::SeqCst);
                        click_at(r.right - (30.0 * k) as i32, r.bottom - (20.0 * k) as i32);
                        pump(Duration::from_millis(200));
                        state.hud_clicked = Some(CLICKS.load(Ordering::SeqCst) - before);
                    }
                    let _ = SetCursorPos(was.x, was.y);
                }
                (Some(down), None) => {
                    state.visible_held.1 += 1;
                    if visible {
                        state.visible_held.0 += 1;
                    }
                    if down.elapsed() >= HOLD {
                        keys(true);
                        state.up = Some(Instant::now());
                        pump(Duration::from_millis(200));
                        state.transparent_after = Some(transparent(overlay));
                    }
                }
                (Some(_), Some(up)) if !visible && state.hidden_after.is_none() => {
                    state.hidden_after = Some(up.elapsed());
                }
                _ => {}
            }
        }
    }

    extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_LBUTTONDOWN => {
                CLICKS.fetch_add(1, Ordering::SeqCst);
                LRESULT(0)
            }
            WM_DESTROY => {
                // SAFETY: ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            // SAFETY: forwarding the unmodified message.
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    #[derive(Default)]
    struct Report {
        samples: u32,
        overlay_visible: u32,
        foreground_lost: u32,
        hit_overlay: u32,
        points: u32,
        rect: Option<RECT>,
        clicked: Option<(u32, bool)>,
        lost_to: Vec<String>,
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the stand-in's whole run, start to report"
    )]
    pub(super) fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let seconds: f64 = args.first().and_then(|s| s.parse().ok()).unwrap_or(20.0);
        let click = args.iter().any(|a| a == "click");
        let interact_after = args
            .iter()
            .find_map(|a| a.strip_prefix("interact="))
            .and_then(|s| s.parse::<f64>().ok())
            .map(Duration::from_secs_f64);
        let interacting = interact_after.is_some();
        let hud = args.iter().any(|a| a == "hud");
        let mut held = Interact::default();
        // SAFETY: plain Win32 window setup on this thread; every pointer outlives
        // its call.
        let hwnd = unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return ExitCode::from(1);
            };
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                hbrBackground: CreateSolidBrush(COLORREF(0x0080_8080)),
                lpszClassName: w!("GlintStandIn"),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_APPWINDOW,
                w!("GlintStandIn"),
                w!("Glint stand-in"),
                WS_POPUP,
                0,
                0,
                w,
                h,
                None,
                None,
                Some(instance.into()),
                None,
            ) else {
                return ExitCode::from(1);
            };
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetTimer(Some(hwnd), 1, 50, None);
            hwnd
        };
        let started = Instant::now();
        let mut report = Report::default();
        let mut msg = MSG::default();
        while started.elapsed() < Duration::from_secs_f64(seconds) {
            // SAFETY: this thread's own message loop.
            unsafe {
                let _ = WaitMessage();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            sample(
                hwnd,
                &mut report,
                click && started.elapsed() > Duration::from_secs(2),
            );
            if interact_after.is_some_and(|after| started.elapsed() > after) {
                interact(hwnd, &mut held, hud);
            }
        }
        // Never leave the keys down.
        if held.down.is_some() && held.up.is_none() {
            keys(true);
        }
        // SAFETY: our own timer.
        let _ = unsafe { KillTimer(Some(hwnd), 1) };
        println!(
            "samples {}, overlay visible in {}, foreground lost in {}",
            report.samples, report.overlay_visible, report.foreground_lost
        );
        println!(
            "grid points over the visible overlay: {}, of which hit the overlay: {}",
            report.points, report.hit_overlay
        );
        for who in &report.lost_to {
            println!("foreground was: {who}");
        }
        if let Some(r) = report.rect {
            println!(
                "overlay rect x {}..{}, y {}..{}",
                r.left, r.right, r.top, r.bottom
            );
        }
        match report.clicked {
            Some((n, fg)) => println!(
                "click at the overlay's middle: stand-in got {n} button-down, foreground kept: {fg}"
            ),
            None if click => println!("click: overlay never showed"),
            None => {}
        }
        if interacting {
            println!(
                "interact: took clicks while held {:?}, chip point hit the overlay {:?}",
                held.took_clicks, held.hit_chip
            );
            if let Some((n, fg)) = held.clicked {
                println!(
                    "interact: click on the corner chip: stand-in got {n} button-down, foreground kept: {fg}"
                );
            }
            if let Some(n) = held.hud_clicked {
                println!("interact: click on the HUD while held: stand-in got {n} button-down");
            }
            println!(
                "interact: overlay visible in {} of {} samples while held {:.1} s",
                held.visible_held.0,
                held.visible_held.1,
                HOLD.as_secs_f64()
            );
            println!(
                "interact: transparent again after release {:?}, hidden {:?} after release",
                held.transparent_after, held.hidden_after
            );
        }
        ExitCode::SUCCESS
    }

    fn sample(me: HWND, report: &mut Report, click: bool) {
        // SAFETY: read-only window queries; `rect` and points are plain structs.
        unsafe {
            report.samples += 1;
            let Ok(overlay) = FindWindowW(w!("GlintOverlay"), None) else {
                return;
            };
            if !IsWindowVisible(overlay).as_bool() {
                return;
            }
            report.overlay_visible += 1;
            let fg = GetForegroundWindow();
            if fg != me {
                report.foreground_lost += 1;
                let mut class = [0u16; 64];
                let n = GetClassNameW(fg, &mut class);
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                report.lost_to.push(format!(
                    "{:?} class {} pid {pid}",
                    fg.0,
                    String::from_utf16_lossy(&class[..usize::try_from(n).unwrap_or(0)])
                ));
            }
            let mut r = RECT::default();
            if GetWindowRect(overlay, &mut r).is_err() {
                return;
            }
            report.rect = Some(r);
            for i in 0..5 {
                for j in 0..5 {
                    let p = POINT {
                        x: r.left + (r.right - r.left) * (2 * i + 1) / 10,
                        y: r.top + (r.bottom - r.top) * (2 * j + 1) / 10,
                    };
                    report.points += 1;
                    let hit = WindowFromPoint(p);
                    if hit == overlay || GetAncestor(hit, GA_ROOT) == overlay {
                        report.hit_overlay += 1;
                    }
                }
            }
            if click && report.clicked.is_none() {
                let mut was = POINT::default();
                let _ = GetCursorPos(&mut was);
                let before = CLICKS.load(Ordering::SeqCst);
                let _ = SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                let press = |flags| INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: flags,
                            ..Default::default()
                        },
                    },
                };
                let inputs = [press(MOUSEEVENTF_LEFTDOWN), press(MOUSEEVENTF_LEFTUP)];
                SendInput(&inputs, size_of::<INPUT>() as i32);
                // Let the click arrive before reading the count.
                let mut msg = MSG::default();
                let until = Instant::now() + Duration::from_millis(200);
                while Instant::now() < until {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                let _ = SetCursorPos(was.x, was.y);
                let got = CLICKS.load(Ordering::SeqCst) - before;
                report.clicked = Some((got, GetForegroundWindow() == me));
            }
        }
    }

    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetWindowThreadProcessId, WindowFromPoint,
    };
}
