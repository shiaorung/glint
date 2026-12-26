//! The tray icon: the Glint mark drawn at the system's small-icon size. State
//! shows through color, not text: the accent while armed, the taskbar's text color
//! while waiting, dimmed while paused.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use glint_core::tokens::{Color, Theme, Tokens};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetSystemMetrics, HICON, ICONINFO, SM_CXSMICON,
};
use windows::core::w;

use crate::service::TrayState;

/// Whether the taskbar uses the light theme.
pub fn light_taskbar() -> bool {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: reads one DWORD into `value`; a missing value leaves it 0 (dark).
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && value == 1
}

/// The icon's RGBA color and opacity for a state.
fn look(tokens: &Tokens, state: TrayState, light: bool) -> (Color, f32) {
    let theme = if light { Theme::Light } else { Theme::Dark };
    let text = tokens.palette(theme).text_primary;
    match state {
        TrayState::Armed => (tokens.accent(theme), 1.0),
        TrayState::Idle => (text, 1.0),
        TrayState::Paused => (text, tokens.motion.catch.fail_dim as f32),
    }
}

/// Premultiplied RGBA pixels of the mark, `size` pixels square.
pub fn pixels(tokens: &Tokens, state: TrayState, light: bool, size: u32) -> Vec<u8> {
    let (color, alpha) = look(tokens, state, light);
    let Some(mut pixmap) = tiny_skia::Pixmap::new(size, size) else {
        return Vec::new();
    };
    if let Some(path) = glint_ui::identity::path(0.0, 0.0, size as f32) {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(color.r, color.g, color.b, (alpha * 255.0).round() as u8);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    pixmap.take()
}

/// The icon for `state` on a `light` taskbar or a dark one, sized for the tray at the
/// current DPI. The caller destroys it.
pub fn create(tokens: &Tokens, state: TrayState, light: bool) -> Option<HICON> {
    // SAFETY: a plain metric query.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
    let rgba = pixels(tokens, state, light, size);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the DIB is size x size x 4 bytes, written within bounds; both bitmaps
    // are deleted after CreateIconIndirect copies them.
    unsafe {
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dst = std::slice::from_raw_parts_mut(bits.cast::<u8>(), rgba.len());
        for (d, s) in dst.chunks_mut(4).zip(rgba.chunks(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::pixels;
    use crate::service::TrayState;
    use glint_core::tokens::Tokens;

    #[test]
    fn states_differ_in_color_or_opacity() {
        let tokens = Tokens::builtin();
        let armed = pixels(&tokens, TrayState::Armed, false, 32);
        let idle = pixels(&tokens, TrayState::Idle, false, 32);
        let paused = pixels(&tokens, TrayState::Paused, false, 32);
        assert_eq!(armed.len(), 32 * 32 * 4);
        assert!(armed.chunks(4).any(|p| p[3] > 0), "the mark is drawn");
        assert_ne!(armed, idle);
        assert_ne!(idle, paused);
    }
}
