//! A decoded D3D11 frame handed to wgpu (D3D12) without leaving the GPU, and without
//! either side waiting for the other where it is seen. Two shared textures take turns:
//! the window draws one while the decoder's device copies the next frame into the other,
//! and changes over once a shared fence says that copy is done. The decoder may be a
//! second behind its work after a seek; only the picture is late then, never the window.
//! The textures are sRGB, like every picture the renderer samples, so a frame reads the
//! same as its thumbnail.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use glint_ui::gpu::Gpu;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, LUID};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_FENCE_FLAG_SHARED, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11Device5, ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence, ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D12::{
    ID3D12CommandQueue, ID3D12Device, ID3D12Fence, ID3D12Resource,
};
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

/// Whose turn each of the two textures is. Pure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Turns {
    /// The one the window draws.
    shown: Option<usize>,
    /// The one being copied into, and the fence's value once that is done.
    filling: Option<(usize, u64)>,
    /// The value of the newest copy.
    copies: u64,
}

impl Turns {
    /// The texture for the next copy, and the value that ends it; `None` while the last
    /// copy is still on its way.
    fn fill(&mut self) -> Option<(usize, u64)> {
        if self.filling.is_some() {
            return None;
        }
        self.copies += 1;
        let turn = (self.shown.map_or(0, |s| 1 - s), self.copies);
        self.filling = Some(turn);
        Some(turn)
    }

    /// The fence has reached `done`: whether the one being filled is shown from now on.
    fn show(&mut self, done: u64) -> bool {
        let Some((texture, _)) = self.filling.filter(|(_, value)| done >= *value) else {
            return false;
        };
        self.filling = None;
        self.shown = Some(texture);
        true
    }
}

/// The two textures and their fences, on both sides.
struct Handover {
    textures: [ID3D11Texture2D; 2],
    context: ID3D11DeviceContext4,
    /// The decoder's device has copied so many frames.
    copied: (ID3D11Fence, ID3D12Fence),
    /// The window's queue is done with the texture it let go of so many times ago.
    let_go: (ID3D11Fence, ID3D12Fence),
    /// How many it has let go of.
    gone: u64,
    turns: Turns,
}

/// The two textures and fences for a `w` × `h` picture.
pub(crate) struct Bridge {
    handover: Handover,
    /// The textures, for wgpu.
    textures: [wgpu::Texture; 2],
    /// Their size, px.
    pub size: (u32, u32),
}

fn empty() -> windows::core::Error {
    windows::core::Error::empty()
}

/// Opens what `handle` shares on `device`, and closes the handle.
///
/// # Safety
/// `handle` is an NT handle to a shared object, used nowhere else.
unsafe fn open_shared<T: Interface>(
    device: &ID3D12Device,
    handle: HANDLE,
) -> windows::core::Result<T> {
    let mut opened: Option<T> = None;
    // SAFETY: as the caller promises; the out parameter receives the object.
    let result = unsafe { device.OpenSharedHandle(handle, &mut opened) };
    // SAFETY: the handle is ours and no longer needed, opened or not.
    let _ = unsafe { CloseHandle(handle) };
    result?;
    opened.ok_or_else(empty)
}

/// A fence at 0 that both devices see.
fn shared_fence(
    from: &ID3D11Device5,
    to: &ID3D12Device,
) -> windows::core::Result<(ID3D11Fence, ID3D12Fence)> {
    let mut fence: Option<ID3D11Fence> = None;
    // SAFETY: a shared fence starting at 0; the handle is opened once and closed.
    unsafe {
        from.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence)?;
        let fence = fence.ok_or_else(empty)?;
        let handle = fence.CreateSharedHandle(None, GENERIC_ALL.0, None)?;
        Ok((fence, open_shared(to, handle)?))
    }
}

/// A `w` × `h` texture on `from`, and the same one on `to`.
fn shared_texture(
    from: &ID3D11Device,
    to: &ID3D12Device,
    (w, h): (u32, u32),
) -> windows::core::Result<(ID3D11Texture2D, ID3D12Resource)> {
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
        MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
    };
    let mut shared = None;
    // SAFETY: desc is a valid shareable BGRA texture description; the handle is opened
    // once and closed.
    unsafe {
        from.CreateTexture2D(&desc, None, Some(&mut shared))?;
        let shared: ID3D11Texture2D = shared.ok_or_else(empty)?;
        let resource: IDXGIResource1 = shared.cast()?;
        let access = DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0;
        let handle = resource.CreateSharedHandle(None, access, None)?;
        Ok((shared, open_shared(to, handle)?))
    }
}

impl Handover {
    /// Two `size` textures from `device` (whose context is `context`) to `to`, and the
    /// same two there.
    fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        to: &ID3D12Device,
        size: (u32, u32),
    ) -> windows::core::Result<(Self, [ID3D12Resource; 2])> {
        let (a, a12) = shared_texture(device, to, size)?;
        let (b, b12) = shared_texture(device, to, size)?;
        let fences: ID3D11Device5 = device.cast()?;
        let handover = Self {
            textures: [a, b],
            context: context.cast()?,
            copied: shared_fence(&fences, to)?,
            let_go: shared_fence(&fences, to)?,
            gone: 0,
            turns: Turns::default(),
        };
        Ok((handover, [a12, b12]))
    }

    /// Whether the next frame can be taken: the last one's copy is done.
    fn free(&self) -> bool {
        self.turns.filling.is_none()
    }

    /// Copies `frame` into the texture not shown, once the window's queue has drawn the
    /// last picture that read it. Nothing waits on the window's side.
    fn push(&mut self, frame: &ID3D11Texture2D, subresource: u32) -> windows::core::Result<()> {
        let Some((texture, value)) = self.turns.fill() else {
            return Ok(());
        };
        let copied = self.copy(frame, subresource, (texture, value));
        if copied.is_err() {
            // It will not come: the next frame may.
            self.turns.filling = None;
        }
        copied
    }

    fn copy(
        &self,
        frame: &ID3D11Texture2D,
        subresource: u32,
        (texture, value): (usize, u64),
    ) -> windows::core::Result<()> {
        // SAFETY: same size and format family (B8G8R8A8); the fences order the copy
        // after the last read of the texture and before the next.
        unsafe {
            self.context.Wait(&self.let_go.0, self.gone)?;
            self.context.CopySubresourceRegion(
                &self.textures[texture],
                0,
                0,
                0,
                0,
                frame,
                subresource,
                None,
            );
            self.context.Signal(&self.copied.0, value)?;
            self.context.Flush();
        }
        Ok(())
    }

    /// Shows the frame copied last once its copy is done; true when it changed over.
    /// `queue` is the window's, with everything that drew the other one submitted.
    fn arrive(&mut self, queue: &ID3D12CommandQueue) -> windows::core::Result<bool> {
        // SAFETY: a plain read of our own fence.
        let done = unsafe { self.copied.1.GetCompletedValue() };
        if !self.turns.show(done) {
            return Ok(false);
        }
        self.gone += 1;
        // SAFETY: our own fence, signaled only here, each value once and rising.
        unsafe { queue.Signal(&self.let_go.1, self.gone) }?;
        Ok(true)
    }
}

/// `resource`, a `w` × `h` texture of [`shared_texture`], as wgpu's.
fn wrapped(window: &wgpu::Device, resource: ID3D12Resource, (w, h): (u32, u32)) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    // SAFETY: the resource is a w × h B8G8R8A8 sRGB 2D texture, one mip, one sample.
    unsafe {
        let hal_texture = wgpu::hal::dx12::Device::texture_from_raw(
            resource,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::TextureDimension::D2,
            size,
            1,
            1,
        );
        window.create_texture_from_hal::<wgpu::hal::api::Dx12>(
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
    }
}

impl Bridge {
    /// Two `size` textures on `device`, opened on the window's. This takes milliseconds,
    /// tens where the graphics card is busy: not on the window's thread.
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        window: &wgpu::Device,
        size: (u32, u32),
    ) -> windows::core::Result<Self> {
        // SAFETY: wgpu runs on DX12; the raw device is used within this call.
        let (handover, [a, b]) = unsafe {
            let hal = window.as_hal::<wgpu::hal::api::Dx12>().ok_or_else(empty)?;
            Handover::new(device, context, hal.raw_device(), size)?
        };
        Ok(Self {
            handover,
            textures: [wrapped(window, a, size), wrapped(window, b, size)],
            size,
        })
    }

    /// Whether the next frame can be taken: the last one's copy is done.
    pub(crate) fn free(&self) -> bool {
        self.handover.free()
    }

    /// Starts handing a decoded frame over; [`Bridge::arrive`] says when it is there.
    pub(crate) fn push(
        &mut self,
        frame: &ID3D11Texture2D,
        subresource: u32,
    ) -> windows::core::Result<()> {
        self.handover.push(frame, subresource)
    }

    /// Whether the frame pushed last came since: it is the one shown from now on.
    /// Called before a frame is drawn, with the frames before it submitted.
    pub(crate) fn arrive(&mut self, gpu: &Gpu) -> windows::core::Result<bool> {
        // SAFETY: wgpu runs on DX12; the raw queue is used within this call.
        unsafe {
            let queue = gpu
                .queue
                .as_hal::<wgpu::hal::api::Dx12>()
                .ok_or_else(empty)?;
            self.handover.arrive(queue.as_raw())
        }
    }

    /// The texture to draw and which of the two it is; `None` before the first came.
    pub(crate) fn shown(&self) -> Option<(usize, &wgpu::Texture)> {
        let shown = self.handover.turns.shown?;
        Some((shown, &self.textures[shown]))
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1};

    use super::*;
    use crate::win::video::{device_on, software};

    /// A picture shows only once its copy is done, the one before stays until then, and
    /// a new one waits its turn instead of replacing it: a copy always slower than the
    /// next frame would else never show.
    #[test]
    fn a_picture_shows_once_its_copy_is_done() {
        let mut turns = Turns::default();
        assert!(!turns.show(0), "nothing on its way");
        assert_eq!(turns.fill(), Some((0, 1)));
        assert!(!turns.show(0));
        assert_eq!((turns.shown, turns.fill()), (None, None));
        assert!(turns.show(1));
        assert_eq!(turns.shown, Some(0));
        assert_eq!(turns.fill(), Some((1, 2)), "never the one shown");
        assert!(
            !turns.show(1),
            "the first one's value says nothing of the second"
        );
        assert_eq!(turns.shown, Some(0));
        assert!(turns.show(2));
        assert_eq!((turns.shown, turns.fill()), (Some(1), Some((0, 3))));
    }

    /// The window's side: a D3D12 device on the same adapter, its queue, and a buffer
    /// to read a texture back through.
    struct Window {
        device: ID3D12Device,
        queue: ID3D12CommandQueue,
        done: ID3D12Fence,
        waited: u64,
    }

    impl Window {
        fn on(luid: LUID) -> Self {
            // SAFETY: plain enumeration and creation with out parameters.
            unsafe {
                let factory: IDXGIFactory1 = CreateDXGIFactory1().expect("DXGI");
                let adapter: IDXGIAdapter1 = (0..)
                    .map_while(|i| factory.EnumAdapters1(i).ok())
                    .find(|a| {
                        let id = a.GetDesc1().expect("a description").AdapterLuid;
                        (id.LowPart, id.HighPart) == (luid.LowPart, luid.HighPart)
                    })
                    .expect("the adapter");
                let mut device: Option<ID3D12Device> = None;
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device).expect("D3D12");
                let device = device.expect("a device");
                let queue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())
                    .expect("a queue");
                let done = device
                    .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                    .expect("a fence");
                Self {
                    device,
                    queue,
                    done,
                    waited: 0,
                }
            }
        }

        /// Whether the queue gets through what it was given within `limit`.
        fn idle(&mut self, limit: Duration) -> bool {
            self.waited += 1;
            // SAFETY: our own fence and queue.
            unsafe { self.queue.Signal(&self.done, self.waited) }.expect("signaled");
            until(limit, || {
                // SAFETY: a plain read of our own fence.
                let done = unsafe { self.done.GetCompletedValue() };
                done >= self.waited
            })
        }

        /// The first pixel of `texture`, 64 px wide, drawn from as the window does.
        fn pixel(&mut self, texture: &ID3D12Resource) -> [u8; 4] {
            const ROW: u32 = 256; // 64 px of 4 bytes, a readback row's alignment
            // SAFETY: a readback buffer of 64 rows of `ROW` bytes takes the 64 × 64
            // texture; it is mapped only after the copy is done; the borrowed resources
            // outlive the list.
            unsafe {
                let mut buffer: Option<ID3D12Resource> = None;
                self.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_READBACK,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                            Width: u64::from(ROW) * 64,
                            Height: 1,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: DXGI_FORMAT_UNKNOWN,
                            SampleDesc: DXGI_SAMPLE_DESC {
                                Count: 1,
                                Quality: 0,
                            },
                            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut buffer,
                    )
                    .expect("a buffer");
                let buffer = buffer.expect("a buffer");
                let commands: ID3D12CommandAllocator = self
                    .device
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                    .expect("an allocator");
                let list: ID3D12GraphicsCommandList = self
                    .device
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &commands, None)
                    .expect("a list");
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&buffer),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
                                Width: 64,
                                Height: 64,
                                Depth: 1,
                                RowPitch: ROW,
                            },
                        },
                    },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        SubresourceIndex: 0,
                    },
                };
                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
                list.Close().expect("closed");
                self.queue
                    .ExecuteCommandLists(&[Some(list.cast().expect("a list"))]);
                assert!(self.idle(Duration::from_secs(10)), "read back");
                let mut data = std::ptr::null_mut();
                buffer.Map(0, None, Some(&mut data)).expect("mapped");
                let pixel = data.cast::<[u8; 4]>().read();
                buffer.Unmap(0, None);
                pixel
            }
        }
    }

    fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + limit;
        while !done() {
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        true
    }

    /// A 64 × 64 frame of `shade`, as the decoder gives them.
    fn frame(device: &ID3D11Device, shade: u8) -> ID3D11Texture2D {
        let pixels = [shade; 64 * 64 * 4];
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 64,
            Height: 64,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: 64 * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: the pixels are 64 rows of 64 px and outlive the call.
        unsafe { device.CreateTexture2D(&desc, Some(&raw const data), Some(&mut texture)) }
            .expect("a frame");
        texture.expect("a frame")
    }

    /// Forty frames, on Windows' software adapter: each comes over whole, the one before
    /// is untouched while it does, and the two never disagree over whose turn it is.
    #[test]
    fn each_frame_comes_over_whole_while_the_last_is_drawn() {
        let luid = software();
        let (device, context) = device_on(luid).expect("a device");
        let mut window = Window::on(luid);
        let (mut handover, textures) =
            Handover::new(&device, &context, &window.device, (64, 64)).expect("textures");
        for n in 1..=40u8 {
            let picture = frame(&device, n);
            assert!(handover.free());
            handover.push(&picture, 0).expect("pushed");
            if n > 1 {
                let shown = handover.turns.shown.expect("the one before");
                assert_eq!(window.pixel(&textures[shown]), [n - 1; 4]);
            }
            let came = until(Duration::from_secs(10), || {
                handover.arrive(&window.queue).expect("asked")
            });
            assert!(came, "frame {n}");
            let shown = handover.turns.shown.expect("shown");
            assert_eq!(window.pixel(&textures[shown]), [n; 4]);
        }
    }

    /// A decoder far behind its work (here, held at a gate) holds up its own picture
    /// only: the window's queue goes on, and the picture comes when it is done.
    #[test]
    fn a_decoder_that_is_behind_does_not_hold_the_window() {
        let luid = software();
        let (device, context) = device_on(luid).expect("a device");
        let mut window = Window::on(luid);
        let (mut handover, textures) =
            Handover::new(&device, &context, &window.device, (64, 64)).expect("textures");
        let fences: ID3D11Device5 = device.cast().expect("fences");
        let gate = shared_fence(&fences, &window.device).expect("a gate");
        // SAFETY: the decoder's own context, held at a fence of this test's.
        unsafe { handover.context.Wait(&gate.0, 1) }.expect("held");
        handover.push(&frame(&device, 9), 0).expect("pushed");
        assert!(!handover.arrive(&window.queue).expect("asked"));
        assert!(window.idle(Duration::from_secs(5)), "the window waits");
        assert!(!handover.arrive(&window.queue).expect("asked"));
        assert_eq!(handover.turns.shown, None);
        // SAFETY: opens the gate.
        unsafe { gate.1.Signal(1) }.expect("opened");
        let came = until(Duration::from_secs(10), || {
            handover.arrive(&window.queue).expect("asked")
        });
        assert!(came);
        assert_eq!(window.pixel(&textures[0]), [9; 4]);
    }
}
