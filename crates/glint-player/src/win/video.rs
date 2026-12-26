//! Hardware video decode: the device the clip is decoded on, and
//! the decoder, which glint-encode keeps for the player and the service alike.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
use windows::core::Interface;

pub(crate) use glint_encode::mf_video::Decoder;

/// The feature levels a clip plays at, as the recorder's device has them: cards of 11_0
/// record and export, and nothing here needs more.
const LEVELS: [D3D_FEATURE_LEVEL; 2] = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];

/// What a device is made with, the first that works: one without a video engine (a
/// virtual PC's, or Windows' own software one) still shows what the processor decodes.
const FLAGS: [D3D11_CREATE_DEVICE_FLAG; 2] = [
    D3D11_CREATE_DEVICE_FLAG(
        D3D11_CREATE_DEVICE_BGRA_SUPPORT.0 | D3D11_CREATE_DEVICE_VIDEO_SUPPORT.0,
    ),
    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
];

/// A D3D11 device and its context on the adapter with `luid`.
pub(crate) fn device_on(luid: LUID) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    // SAFETY: plain DXGI enumeration and device creation with out parameters.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut i = 0;
        let adapter = loop {
            let adapter = factory.EnumAdapters1(i)?;
            let desc = adapter.GetDesc1()?;
            if desc.AdapterLuid.LowPart == luid.LowPart
                && desc.AdapterLuid.HighPart == luid.HighPart
            {
                break adapter;
            }
            i += 1;
        };
        let adapter: IDXGIAdapter = adapter.cast()?;
        let mut device = None;
        let mut context = None;
        let mut create = |flags| {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                Some(&LEVELS),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        create(FLAGS[0]).or_else(|_| create(FLAGS[1]))?;
        let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
        let context: ID3D11DeviceContext = context.ok_or_else(windows::core::Error::empty)?;
        // The decoder thread and the render thread both use it.
        let multithread: ID3D11Multithread = device.cast()?;
        let _ = multithread.SetMultithreadProtected(true);
        Ok((device, context))
    }
}

/// Windows' software adapter (WARP), for tests: no graphics card is used.
#[cfg(test)]
pub(crate) fn software() -> LUID {
    use windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_FLAG_SOFTWARE;
    // SAFETY: plain DXGI enumeration, which makes no device.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().expect("DXGI");
        (0..)
            .map_while(|i| factory.EnumAdapters1(i).ok())
            .map(|a| a.GetDesc1().expect("a description"))
            .find(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0)
            .expect("WARP")
            .AdapterLuid
    }
}

#[cfg(test)]
mod tests {
    use super::{LEVELS, device_on, software};
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;

    /// An adapter with no video engine still gets a device: the clip is decoded on the
    /// processor and shown.
    #[test]
    fn a_clip_plays_on_an_adapter_without_a_video_engine() {
        device_on(software()).expect("a device");
        assert!(LEVELS.contains(&D3D_FEATURE_LEVEL_11_0));
    }
}
