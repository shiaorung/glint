//! The one D3D11 device capture and encode share, so frames never leave the GPU.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;

use crate::CaptureError;

/// A hardware D3D11 device with BGRA and video support, protected for use from the
/// capture callbacks and the encoder's threads.
pub fn create_device() -> Result<ID3D11Device, CaptureError> {
    let fail = |what: &str, e: windows::core::Error| CaptureError::Graphics(format!("{what}: {e}"));
    let mut device = None;
    // SAFETY: out parameter receives the device; feature levels outlive the call.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    }
    .map_err(|e| fail("D3D11CreateDevice", e))?;
    let device: ID3D11Device = device
        .ok_or_else(|| CaptureError::Graphics("D3D11CreateDevice returned nothing".into()))?;
    let multithread: ID3D11Multithread = device.cast().map_err(|e| fail("multithread", e))?;
    // SAFETY: turns on the device's internal lock; the return value is the old state.
    let _ = unsafe { multithread.SetMultithreadProtected(true) };
    Ok(device)
}

/// The adapter's name, like `AMD Radeon RX 9070 XT`.
pub fn adapter_name(device: &ID3D11Device) -> String {
    let describe = || -> windows::core::Result<String> {
        let dxgi: IDXGIDevice = device.cast()?;
        // SAFETY: returns the adapter with a new reference.
        let adapter = unsafe { dxgi.GetAdapter() }?;
        // SAFETY: fills a plain struct.
        let desc = unsafe { adapter.GetDesc() }?;
        let len = desc.Description.iter().position(|c| *c == 0).unwrap_or(128);
        Ok(String::from_utf16_lossy(&desc.Description[..len]))
    };
    describe().unwrap_or_default()
}

/// Asks for a CPU copy of `image` (BGRA, on `device`) at least [`crate::THUMBNAIL`] in
/// size: the largest mip level that is, read back through a staging texture. The card
/// makes it after what it is already busy with, a game's frame perhaps, so it is
/// collected later rather than waited for. `None` when a step fails.
pub fn thumbnail(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    image: &ID3D11Texture2D,
) -> Option<crate::Reading> {
    use crate::THUMBNAIL;
    use glint_core::media::Bgra;
    use std::task::Poll;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
        D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
        D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: fills a plain struct.
    unsafe { image.GetDesc(&mut desc) };
    let (w, h) = (desc.Width, desc.Height);
    let mut level = 0u32;
    while (w >> (level + 1)) >= THUMBNAIL.0 && (h >> (level + 1)) >= THUMBNAIL.1 {
        level += 1;
    }
    let (tw, th) = ((w >> level).max(1), (h >> level).max(1));
    let texture = |levels, usage, bind, cpu, misc| D3D11_TEXTURE2D_DESC {
        Width: if levels == 1 { tw } else { w },
        Height: if levels == 1 { th } else { h },
        MipLevels: levels,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: misc,
    };
    // SAFETY: textures are described above and created on our device; the copies are
    // queued on its own context.
    let staging = unsafe {
        let mut mipped = None;
        device
            .CreateTexture2D(
                &texture(
                    level + 1,
                    D3D11_USAGE_DEFAULT,
                    (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    0,
                    D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                ),
                None,
                Some(&mut mipped),
            )
            .ok()?;
        let mipped = mipped?;
        let mut view = None;
        device
            .CreateShaderResourceView(&mipped, None, Some(&mut view))
            .ok()?;
        let mut staging = None;
        device
            .CreateTexture2D(
                &texture(1, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0),
                None,
                Some(&mut staging),
            )
            .ok()?;
        let staging = staging?;
        context.CopySubresourceRegion(&mipped, 0, 0, 0, 0, image, 0, None);
        context.GenerateMips(&view?);
        context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &mipped, level, None);
        // Sent off now: the pictures after it would otherwise wait with it.
        context.Flush();
        staging
    };
    let context = context.clone();
    Some(Box::new(move || {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the staging texture is read within its rows (`RowPitch` apart)
        // while mapped, and unmapped before return. The map never waits.
        unsafe {
            let flags = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
            match context.Map(&staging, 0, D3D11_MAP_READ, flags, Some(&mut mapped)) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Poll::Pending,
                Err(_) => return Poll::Ready(None),
            }
            let mut data = Vec::with_capacity((tw * th * 4) as usize);
            for y in 0..th as usize {
                let row = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                data.extend_from_slice(std::slice::from_raw_parts(row, tw as usize * 4));
            }
            context.Unmap(&staging, 0);
            Poll::Ready(Some(Bgra {
                width: tw,
                height: th,
                data: std::sync::Arc::from(data),
            }))
        }
    }))
}
