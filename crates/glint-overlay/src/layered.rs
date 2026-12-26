//! A layered window: a topmost popup out of the taskbar whose
//! picture is a 32-bit DIB the CPU draws into, handed to DWM with per-pixel alpha.
//! The overlay's window and the tray's menu are both one.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "the layered window is Win32 calls")]

use std::ffi::c_void;

use glint_core::tokens::{Theme, Tokens};
use glint_ui::scene::Scene;
use glint_ui::sheet::raster::draw_items_with_text;
use glint_ui::text::Fonts;
use tiny_skia::{Pixmap, Transform};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_TOPMOST, IDC_ARROW, LoadCursorW, RegisterClassExW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_EX_STYLE, WNDCLASSEXW, WNDPROC, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::PCWSTR;

/// A layered window and its picture.
pub(crate) struct Layered {
    pub(crate) hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    /// Its corner on the desktop, physical px: where the next picture goes.
    pub(crate) x: i32,
    pub(crate) y: i32,
    /// Its size, physical px: the picture's.
    pub(crate) w: i32,
    pub(crate) h: i32,
}

impl Layered {
    /// A hidden window of `class`, answered by `proc`, with `extra` styles beside
    /// the layered, topmost and tool-window ones, `w` by `h` at `(x, y)`.
    pub(crate) fn new(
        class: PCWSTR,
        proc: WNDPROC,
        extra: WINDOW_EX_STYLE,
        [x, y, w, h]: [i32; 4],
    ) -> windows::core::Result<Self> {
        // SAFETY: null module name returns this executable's handle.
        let instance = unsafe { GetModuleHandleW(None) }?;
        // SAFETY: a shared system cursor; never destroyed.
        let arrow = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc,
            hCursor: arrow,
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        // SAFETY: `wc` is fully initialised; re-registering is harmless.
        unsafe { RegisterClassExW(&wc) };
        // SAFETY: class registered above; no parent.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | extra,
                class,
                PCWSTR::null(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }?;
        // SAFETY: a memory DC compatible with the screen; released in Drop.
        let dc = unsafe { CreateCompatibleDC(None) };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: `info` describes a w x h 32-bit top-down DIB; `bits` receives its memory.
        let made = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) };
        let bitmap = made.inspect_err(|_| {
            // SAFETY: both were made just above and nothing else holds them.
            unsafe {
                let _ = DeleteDC(dc);
                let _ = DestroyWindow(hwnd);
            }
        })?;
        // SAFETY: both handles are valid; the previous object is restored in Drop.
        let previous = unsafe { SelectObject(dc, bitmap.into()) };
        Ok(Self {
            hwnd,
            dc,
            bitmap,
            previous,
            bits: bits.cast(),
            x,
            y,
            w,
            h,
        })
    }

    /// Kept out of every capture, Glint's own included: its clips never show it.
    pub(crate) fn exclude_from_capture(&self) {
        // SAFETY: hwnd is owned by this object.
        let _ = unsafe { SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE) };
    }

    /// `scene` drawn at `scale` physical px per logical px, in the night's colors,
    /// into the window.
    pub(crate) fn render(
        &mut self,
        scene: &Scene,
        tokens: &Tokens,
        scale: f64,
        fonts: &mut Fonts,
    ) -> windows::core::Result<()> {
        let Some(mut pixmap) = Pixmap::new(self.w.max(1) as u32, self.h.max(1) as u32) else {
            return Ok(());
        };
        draw_items_with_text(
            &mut pixmap,
            scene,
            tokens,
            Theme::Dark,
            Transform::from_scale(scale as f32, scale as f32),
            fonts,
        );
        self.draw(pixmap.data())
    }

    /// Premultiplied RGBA (`w * h * 4`) into the window.
    fn draw(&mut self, rgba: &[u8]) -> windows::core::Result<()> {
        let n = (self.w * self.h * 4) as usize;
        // SAFETY: `bits` points at the DIB's w * h * 4 bytes, alive while `bitmap` is.
        let dst = unsafe { std::slice::from_raw_parts_mut(self.bits, n) };
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(rgba.as_chunks::<4>().0)
        {
            // DIBs are BGRA; tiny-skia is premultiplied RGBA, as UpdateLayeredWindow wants.
            *d = [s[2], s[1], s[0], s[3]];
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let pos = POINT {
            x: self.x,
            y: self.y,
        };
        let size = SIZE {
            cx: self.w,
            cy: self.h,
        };
        let src = POINT { x: 0, y: 0 };
        // SAFETY: the screen DC is released right after; every pointer outlives the call.
        unsafe {
            let screen = GetDC(None);
            let result = UpdateLayeredWindow(
                self.hwnd,
                Some(screen),
                Some(&pos),
                Some(&size),
                Some(self.dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, screen);
            result
        }
    }

    /// Shown without taking the focus.
    pub(crate) fn show(&self) {
        // SAFETY: hwnd owned by this object; shown without activation.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// In front of every other window that is always on top, where it is and without
    /// taking the focus.
    pub(crate) fn raise(&self) {
        // SAFETY: hwnd owned by this object; only its place in front changes.
        let _ = unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };
    }

    pub(crate) fn hide(&self) {
        // SAFETY: hwnd owned by this object.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for Layered {
    fn drop(&mut self) {
        // SAFETY: undo creation in reverse; every handle is owned by this object.
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
