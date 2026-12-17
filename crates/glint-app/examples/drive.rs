//! Dev tool (Windows): drives the open Glint window for a live check, with mouse
//! and key messages posted to that window only (the system cursor and other apps
//! are untouched). Targets come from the app's own layout code. Not shipped.
//!
//! Usage: `drive first-run | drag-camera | open-size | tabs <n> | close`
#![expect(clippy::too_many_lines, reason = "a manual tool read top to bottom")]
#![cfg_attr(windows, expect(clippy::print_stdout, reason = "a dev tool"))]
#![cfg_attr(
    windows,
    expect(unsafe_code, reason = "it posts messages to the window through Win32")
)]

#[cfg(windows)]
fn main() -> Result<(), String> {
    use std::time::Duration;

    use glint_app::app::{App, Tab};
    use glint_app::view::Layout;
    use glint_core::clock::Timestamp;
    use glint_core::ipc::{Request, Response};
    use glint_core::profiles::Profiles;
    use glint_core::tokens::Tokens;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetClientRect, PostMessageW, WM_CLOSE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
        WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    use windows::core::w;

    const MK_LBUTTON: usize = 1;

    let args: Vec<String> = std::env::args().skip(1).collect();
    // SAFETY: looks up a top-level window by its exact title.
    let hwnd =
        unsafe { FindWindowW(None, w!("Glint")) }.map_err(|e| format!("no Glint window: {e}"))?;
    let mut rect = RECT::default();
    // SAFETY: fills a plain struct for a live window.
    unsafe { GetClientRect(hwnd, &mut rect) }.map_err(|e| e.to_string())?;
    // SAFETY: reads the window's DPI.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let scale = f64::from(dpi) / 96.0;
    let size = (
        f64::from(rect.right - rect.left) / scale,
        f64::from(rect.bottom - rect.top) / scale,
    );
    println!(
        "window {}x{} px at {scale}x: {:.0}x{:.0} logical",
        rect.right, rect.bottom, size.0, size.1
    );

    // The app's state as it stands: the service's status and profiles.
    let call = |request: &Request| -> Result<Response, String> {
        let name = glint_service::win::pipe::name(None).map_err(|e| e.to_string())?;
        let mut stream = glint_service::win::pipe::connect(&name, Duration::from_secs(1))
            .map_err(|e| e.to_string())?;
        glint_core::ipc::call(&mut stream, request).map_err(|e| e.to_string())
    };
    let Response::Status(status) = call(&Request::Status { sources: true })? else {
        return Err("no status".into());
    };
    let Response::Profiles(profiles) = call(&Request::Profiles)? else {
        return Err("no profiles".into());
    };
    let game = status
        .encoder
        .as_ref()
        .map(|e| (e.width, e.height))
        .ok_or("nothing is captured")?;
    let tokens = Tokens::builtin();
    let mut app = App::new(Some(*status), Some(*profiles), false, Timestamp::ZERO);
    app.studio.game = game;
    let layout = Layout::new(&app, size, &tokens);

    let post = |msg: u32, wparam: usize, x: f64, y: f64| {
        let (px, py) = ((x * scale).round() as i32, (y * scale).round() as i32);
        let lparam = ((py as u32 & 0xFFFF) << 16 | (px as u32 & 0xFFFF)) as isize;
        // SAFETY: posts a message to a live window; no pointers are passed.
        let _ = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(lparam)) };
        std::thread::sleep(Duration::from_millis(16));
    };
    let click = |x: f64, y: f64| {
        post(WM_MOUSEMOVE, 0, x, y);
        post(WM_LBUTTONDOWN, MK_LBUTTON, x, y);
        post(WM_LBUTTONUP, 0, x, y);
        std::thread::sleep(Duration::from_millis(150));
    };
    let key = |vk: usize, scan: u32| {
        let down = (1 | (scan << 16)) as isize;
        let up = (1 | (scan << 16) | (1 << 30) | (1 << 31)) as isize;
        // SAFETY: posts key messages to a live window; no pointers are passed.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(vk), LPARAM(down));
            let _ = PostMessageW(Some(hwnd), WM_KEYUP, WPARAM(vk), LPARAM(up));
        }
        std::thread::sleep(Duration::from_millis(400));
    };
    let center = |r: glint_ui::scene::Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);

    match args.first().map(String::as_str) {
        Some("first-run") => {
            // Enter keeps the save hotkey, Enter again keeps the folder.
            key(0x0D, 0x1C);
            key(0x0D, 0x1C);
            println!("pressed Enter twice");
        }
        Some("drag-camera") => {
            let cam = app
                .studio
                .layers()
                .into_iter()
                .find(|l| l.kind == glint_core::scene::Kind::Webcam)
                .ok_or("no camera in the profile")?;
            let r = layout.to_screen(cam.dest);
            let from = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            // To the top-left corner, a little off the safe margin so it snaps.
            let margin = f64::from(glint_core::scene::SAFE_MARGIN) * layout.canvas.h;
            let to = (
                layout.canvas.x + margin + 3.0 + r.w / 2.0,
                layout.canvas.y + margin + 2.0 + r.h / 2.0,
            );
            println!(
                "camera at ({:.0}, {:.0}) -> ({:.0}, {:.0}) logical",
                from.0, from.1, to.0, to.1
            );
            post(WM_MOUSEMOVE, 0, from.0, from.1);
            post(WM_LBUTTONDOWN, MK_LBUTTON, from.0, from.1);
            for i in 1..=30 {
                let t = f64::from(i) / 30.0;
                post(
                    WM_MOUSEMOVE,
                    MK_LBUTTON,
                    from.0 + (to.0 - from.0) * t,
                    from.1 + (to.1 - from.1) * t,
                );
            }
            post(WM_LBUTTONUP, 0, to.0, to.1);
        }
        Some("drag-long") => {
            // Holds the camera and circles it for about five seconds, letting go
            // where it started: a long, steady animation for frame pacing.
            let cam = app
                .studio
                .layers()
                .into_iter()
                .find(|l| l.kind == glint_core::scene::Kind::Webcam)
                .ok_or("no camera in the profile")?;
            let r = layout.to_screen(cam.dest);
            let from = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            post(WM_MOUSEMOVE, 0, from.0, from.1);
            post(WM_LBUTTONDOWN, MK_LBUTTON, from.0, from.1);
            let steps = 300;
            for i in 1..=steps {
                let a = f64::from(i) / f64::from(steps) * std::f64::consts::TAU;
                let x = from.0 + 120.0 * a.sin();
                let y = from.1 + 60.0 * (1.0 - a.cos());
                post(WM_MOUSEMOVE, MK_LBUTTON, x, y);
            }
            post(WM_LBUTTONUP, 0, from.0, from.1);
            println!("circled the camera for {steps} moves");
        }
        Some("open-size") => {
            let r = layout
                .studio
                .field(glint_app::field::Field::OutputHeight)
                .ok_or("no size field")?;
            let (x, y) = (r.x + r.w - r.h / 2.0, r.y + r.h / 2.0);
            click(x, y);
            println!("opened the size field's menu at ({x:.0}, {y:.0})");
        }
        Some("tabs") => {
            let n: usize = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(6);
            for i in 0..n {
                let tab = Tab::ALL[(i + 1) % 3];
                let r = layout.chrome.tabs[(i + 1) % 3];
                let (x, y) = center(r);
                click(x, y);
                std::thread::sleep(Duration::from_millis(350));
                let _ = tab;
            }
            let (x, y) = center(layout.chrome.tabs[0]);
            click(x, y);
            println!("switched tabs {n} times, back to Studio");
        }
        Some("close") => {
            // SAFETY: asks a live window to close, as its close button does.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            println!("asked the window to close");
        }
        _ => {
            return Err(
                "usage: drive first-run | drag-camera | open-size | tabs <n> | close".into(),
            );
        }
    }
    let _: HWND = hwnd;
    let _ = Profiles::default();
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
