//! A decoded D3D11 frame handed to wgpu (D3D12) without leaving the GPU:
//! copy into a shared texture, signal a shared fence, make wgpu's queue wait on it.
//! The shared texture is sRGB, like every picture the renderer samples, so a frame
//! reads the same as its thumbnail.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use glint_ui::gpu::Gpu;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, LUID};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_FENCE_FLAG_SHARED, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence, ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIResource1,
};
use windows::core::Interface;

/// The adapter wgpu draws with, so the decoder can run on the same one.
pub(crate) fn adapter_luid(gpu: &Gpu) -> Option<LUID> {
    // SAFETY: wgpu runs on DX12 (Gpu::instance); the hal device outlives this call.
    unsafe {
        let hal = gpu.device.as_hal::<wgpu::hal::api::Dx12>()?;
        Some(hal.raw_device().GetAdapterLuid())
    }
}

/// The shared texture and its fences.
pub(crate) struct Bridge {
    shared: ID3D11Texture2D,
    fence11: ID3D11Fence,
    fence12: ID3D12Fence,
    context4: ID3D11DeviceContext4,
    value: u64,
    /// The frame, for wgpu.
    pub texture: wgpu::Texture,
    /// Its size, px.
    pub size: (u32, u32),
}

fn empty() -> windows::core::Error {
    windows::core::Error::empty()
}

impl Bridge {
    /// A `w` × `h` shared texture on `device`, opened on `gpu`.
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        gpu: &Gpu,
        w: u32,
        h: u32,
    ) -> windows::core::Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        let mut shared = None;
        // SAFETY: desc is a valid shareable BGRA texture description.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut shared)) }?;
        let shared: ID3D11Texture2D = shared.ok_or_else(empty)?;
        let resource: IDXGIResource1 = shared.cast()?;
        // SAFETY: an NT handle, closed below once D3D12 has opened it.
        let texture_handle = unsafe {
            resource.CreateSharedHandle(
                None,
                DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                None,
            )
        }?;
        let device5: ID3D11Device5 = device.cast()?;
        let mut fence11: Option<ID3D11Fence> = None;
        // SAFETY: a shared fence starting at 0.
        unsafe { device5.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence11) }?;
        let fence11 = fence11.ok_or_else(empty)?;
        // SAFETY: an NT handle, closed below once D3D12 has opened it.
        let fence_handle = unsafe { fence11.CreateSharedHandle(None, GENERIC_ALL.0, None) }?;
        // SAFETY: wgpu runs on DX12; both handles are closed once opened.
        let (resource12, fence12) = unsafe {
            let hal = gpu
                .device
                .as_hal::<wgpu::hal::api::Dx12>()
                .ok_or_else(empty)?;
            let raw = hal.raw_device();
            let mut res: Option<ID3D12Resource> = None;
            let opened_texture = raw.OpenSharedHandle(texture_handle, &mut res);
            let mut fence: Option<ID3D12Fence> = None;
            let opened_fence = raw.OpenSharedHandle(fence_handle, &mut fence);
            let _ = CloseHandle(texture_handle);
            let _ = CloseHandle(fence_handle);
            opened_texture?;
            opened_fence?;
            (res.ok_or_else(empty)?, fence.ok_or_else(empty)?)
        };
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        // SAFETY: the resource is a w × h B8G8R8A8 sRGB 2D texture, one mip, one sample.
        let texture = unsafe {
            let hal_texture = wgpu::hal::dx12::Device::texture_from_raw(
                resource12,
                wgpu::TextureFormat::Bgra8UnormSrgb,
                wgpu::TextureDimension::D2,
                size,
                1,
                1,
            );
            gpu.device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
                hal_texture,
                &wgpu::TextureDescriptor {
                    label: Some("video frame"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                // D3D11 writes it, so not UNINITIALIZED (wgpu would clear it). A
                // shared resource opens in COMMON, which promotes on first use.
                wgpu::TextureUses::RESOURCE,
            )
        };
        Ok(Self {
            shared,
            fence11,
            fence12,
            context4: context.cast()?,
            value: 0,
            texture,
            size: (w, h),
        })
    }

    /// Copies a decoded frame into the shared texture, and makes wgpu's queue wait
    /// for the copy before anything it submits next reads the texture.
    pub(crate) fn push(
        &mut self,
        context: &ID3D11DeviceContext,
        frame: &ID3D11Texture2D,
        subresource: u32,
        gpu: &Gpu,
    ) -> windows::core::Result<()> {
        self.value += 1;
        // SAFETY: same size and format family (B8G8R8A8); the fence orders the copy
        // before any read on wgpu's queue.
        unsafe {
            context.CopySubresourceRegion(&self.shared, 0, 0, 0, 0, frame, subresource, None);
            self.context4.Signal(&self.fence11, self.value)?;
            context.Flush();
            let queue = gpu
                .queue
                .as_hal::<wgpu::hal::api::Dx12>()
                .ok_or_else(empty)?;
            queue.as_raw().Wait(&self.fence12, self.value)?;
        }
        Ok(())
    }
}
