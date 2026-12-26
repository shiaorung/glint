//! A window past the edge of every display but for one pixel at the desktop's corner
//! (Windows draws nothing of one wholly past it), drawn on all the time through a swap
//! chain and resized now and then, as a game's is: something to capture that nobody
//! notices, takes no focus and has no place in the taskbar. Each picture carries its
//! number in bars from top to bottom, so what is recorded of it can be told.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use glint_core::media::Bgra;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext1, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics, MSG,
    PM_REMOVE, PeekMessageW, RegisterClassExW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::{Interface, w};

/// All of one shape, so a picture always fills the frame.
const SIZES: [(i32, i32); 5] = [
    (1600, 900),
    (1280, 720),
    (1601, 901),
    (960, 540),
    (2560, 1440),
];
/// The bars a number is written in, a bit each.
const BARS: u64 = 16;

/// Another size every so many pictures: twenty seconds or so.
const RESIZED: u64 = 4096;

/// The number of the newest picture shown.
pub(crate) static SHOWN: AtomicU64 = AtomicU64::new(0);

/// `n`'s bars, lit or not. One picture's differ from the next one's in one bar, so two
/// pictures mixed read as one of them.
fn lit(n: u64) -> impl Iterator<Item = bool> {
    let n = n % (1 << BARS);
    let gray = n ^ (n >> 1);
    (0..BARS).map(move |bar| gray >> bar & 1 == 1)
}

/// The number `picture` carries, less any whole turns of the count.
pub(crate) fn number(picture: &Bgra) -> u64 {
    let (w, h) = (u64::from(picture.width), u64::from(picture.height));
    let mut gray = 0;
    for bar in 0..BARS {
        let x = (2 * bar + 1) * w / (2 * BARS);
        let at = ((h / 2 * w + x) * 4) as usize;
        let sum: u32 = picture.data[at..at + 3].iter().map(|c| u32::from(*c)).sum();
        gray |= u64::from(sum > 3 * 128) << bar;
    }
    (0..BARS).fold(0, |n, shift| n ^ (gray >> shift))
}

/// How many pictures `newer` is after `older`; less than none is a large number.
pub(crate) fn after(older: u64, newer: u64) -> u64 {
    newer.wrapping_sub(older) % (1 << BARS)
}

/// Whether the window may be blank around picture `n`: before its first one, and as it
/// takes another size.
pub(crate) fn blank(n: u64) -> bool {
    (n + 20) % RESIZED < 60
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: the message as Windows gave it.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Shows the window until `stop`, telling its handle through `made`.
pub(crate) fn run(made: &Sender<isize>, stop: &AtomicBool) {
    // SAFETY: a class and a window of this thread's own, made, shown and destroyed here.
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            lpszClassName: w!("GlintSoak"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let right = GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let bottom = GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("GlintSoak"),
            w!("soak"),
            WS_POPUP | WS_VISIBLE,
            right - 1,
            bottom - 1,
            SIZES[0].0,
            SIZES[0].1,
            None,
            None,
            None,
            None,
        ) else {
            return;
        };
        let shown = show(hwnd, made, stop);
        let _ = DestroyWindow(hwnd);
        if let Err(error) = shown {
            tracing::error!(%error, "the window to record stopped");
        }
    }
}

fn show(hwnd: HWND, made: &Sender<isize>, stop: &AtomicBool) -> Result<(), String> {
    let said = |e: windows::core::Error| e.to_string();
    let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
    // SAFETY: a swap chain on this thread's own window and device; its buffers are let
    // go before it is resized, and the bars lie within the picture.
    unsafe {
        let context: ID3D11DeviceContext1 = device
            .GetImmediateContext()
            .and_then(|c| c.cast())
            .map_err(said)?;
        let dxgi: IDXGIDevice = device.cast().map_err(said)?;
        let factory: IDXGIFactory2 = dxgi
            .GetAdapter()
            .and_then(|a| a.GetParent())
            .map_err(said)?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 3,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let chain = factory
            .CreateSwapChainForHwnd(&device, hwnd, &desc, None, None)
            .map_err(said)?;
        let _ = made.send(hwnd.0 as isize);
        let mut size = SIZES[0];
        for n in 1u64.. {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            if n.is_multiple_of(RESIZED) {
                size = SIZES[(n / RESIZED) as usize % SIZES.len()];
                let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER;
                let _ = SetWindowPos(hwnd, None, 0, 0, size.0, size.1, flags);
                context.ClearState();
                chain
                    .ResizeBuffers(0, 0, 0, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
                    .map_err(said)?;
            }
            let back: ID3D11Texture2D = chain.GetBuffer(0).map_err(said)?;
            let mut view: Option<ID3D11RenderTargetView> = None;
            device
                .CreateRenderTargetView(&back, None, Some(&mut view))
                .map_err(said)?;
            let Some(view) = view else {
                return Err("no view".into());
            };
            context.ClearRenderTargetView(&view, &[0.1, 0.1, 0.1, 1.0]);
            let bars = BARS as i32;
            for (bar, lit) in (0..bars).zip(lit(n)) {
                let area = RECT {
                    left: bar * size.0 / bars,
                    top: 0,
                    right: (bar + 1) * size.0 / bars,
                    bottom: size.1,
                };
                let shade = if lit { 0.9 } else { 0.1 };
                context.ClearView(&view, &[shade, shade, shade, 1.0], Some(&[area]));
            }
            chain.Present(0, DXGI_PRESENT(0)).ok().map_err(said)?;
            SHOWN.store(n, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(())
}
