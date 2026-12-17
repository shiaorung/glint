//! Windows Graphics Capture: a window or a monitor into D3D11 textures on the
//! shared device. No injection, no hooks; the capture border is turned off where
//! Windows allows it.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glint_core::clock::Clock;
use glint_core::media::Bgra;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::Interface;

use crate::{CaptureError, CaptureSource, Frame};

/// Copies kept, so the encoder can still read one while the next is written.
const COPIES: usize = 2;

/// What to capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// One window.
    Window(isize),
    /// One monitor.
    Monitor(isize),
}

/// Whether this Windows supports Graphics Capture at all.
pub fn is_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

fn fail(what: &str, e: &windows::core::Error) -> CaptureError {
    CaptureError::Failed(format!("{what}: {e}"))
}

/// A running capture session.
pub struct Wgc {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    /// Kept alive so its `Closed` event can still fire.
    _item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    copies: Vec<(ID3D11Texture2D, u32, u32)>,
    next: usize,
    closed: Arc<AtomicBool>,
    clock: Arc<dyn Clock>,
    describe: String,
}

// SAFETY: the frame pool is free-threaded and every other member is a COM object
// without thread affinity on a multithread-protected device. The pipeline thread is
// the only user.
unsafe impl Send for Wgc {}

impl Wgc {
    /// Starts capturing `target` onto `device` (from [`crate::d3d::create_device`]).
    pub fn start(
        device: &ID3D11Device,
        target: Target,
        cursor: bool,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, CaptureError> {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| fail("capture interop", &e))?;
        let item: GraphicsCaptureItem = match target {
            // SAFETY: the handle is checked by the API; an invalid one returns an error.
            Target::Window(hwnd) => unsafe {
                interop.CreateForWindow(HWND(hwnd as *mut std::ffi::c_void))
            },
            // SAFETY: as above.
            Target::Monitor(monitor) => unsafe {
                interop.CreateForMonitor(HMONITOR(monitor as *mut std::ffi::c_void))
            },
        }
        .map_err(|e| fail("capture item", &e))?;
        let describe = item
            .DisplayName()
            .map(|n| n.to_string())
            .unwrap_or_default();

        let dxgi: IDXGIDevice = device.cast().map_err(|e| fail("DXGI device", &e))?;
        // SAFETY: wraps a valid DXGI device for WinRT.
        let winrt_device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|d| d.cast())
            .map_err(|e| fail("WinRT device", &e))?;
        let pool_size = item.Size().map_err(|e| fail("item size", &e))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            pool_size,
        )
        .map_err(|e| fail("frame pool", &e))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|e| fail("capture session", &e))?;
        // Both are newer APIs; older Windows keeps the defaults.
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(cursor);

        let closed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&closed);
        item.Closed(&TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        }))
        .map_err(|e| fail("closed handler", &e))?;
        session.StartCapture().map_err(|e| fail("start", &e))?;
        // SAFETY: returns the immediate context with a new reference.
        let context = unsafe { device.GetImmediateContext() }.map_err(|e| fail("context", &e))?;
        tracing::info!(target = %describe, width = pool_size.Width, height = pool_size.Height, "capture started");
        Ok(Self {
            device: device.clone(),
            context,
            winrt_device,
            _item: item,
            pool,
            session,
            pool_size,
            copies: Vec::new(),
            next: 0,
            closed,
            clock,
            describe,
        })
    }

    /// The capture item's size now, in pixels.
    pub fn size(&self) -> (u32, u32) {
        (
            u32::try_from(self.pool_size.Width).unwrap_or(0),
            u32::try_from(self.pool_size.Height).unwrap_or(0),
        )
    }

    fn copy_target(&mut self, width: u32, height: u32) -> Result<ID3D11Texture2D, CaptureError> {
        if self.copies.len() < COPIES
            || self.copies[self.next].1 != width
            || self.copies[self.next].2 != height
        {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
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
            let mut texture = None;
            // SAFETY: desc describes a plain BGRA texture; out parameter valid.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }
                .map_err(|e| fail("copy texture", &e))?;
            let texture = texture.ok_or_else(|| CaptureError::Failed("no texture".into()))?;
            if self.copies.len() < COPIES {
                self.copies.push((texture, width, height));
                self.next = self.copies.len() - 1;
            } else {
                self.copies[self.next] = (texture, width, height);
            }
        }
        Ok(self.copies[self.next].0.clone())
    }
}

impl CaptureSource for Wgc {
    type Image = ID3D11Texture2D;

    fn describe(&self) -> String {
        self.describe.clone()
    }

    fn latest(&mut self) -> Result<Option<Frame<ID3D11Texture2D>>, CaptureError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(CaptureError::Closed);
        }
        // Drain to the newest frame; older ones go back to the pool unread.
        let mut newest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        let Some(frame) = newest else {
            return Ok(None);
        };
        let content = frame.ContentSize().map_err(|e| fail("content size", &e))?;
        let surface = frame.Surface().map_err(|e| fail("frame surface", &e))?;
        let access: IDirect3DDxgiInterfaceAccess =
            surface.cast().map_err(|e| fail("surface access", &e))?;
        // SAFETY: a capture surface is a D3D11 texture on our device.
        let texture: ID3D11Texture2D =
            unsafe { access.GetInterface() }.map_err(|e| fail("frame texture", &e))?;
        let width = u32::try_from(content.Width.min(self.pool_size.Width)).unwrap_or(0);
        let height = u32::try_from(content.Height.min(self.pool_size.Height)).unwrap_or(0);
        if content.Width != self.pool_size.Width || content.Height != self.pool_size.Height {
            // The window changed size: new frames come at the new size from now on.
            // Capture carries on; the line keeps a flapping window visible in the log.
            tracing::info!(
                target = %self.describe,
                width = content.Width,
                height = content.Height,
                "capture resized"
            );
            self.pool_size = content;
            self.pool
                .Recreate(
                    &self.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    2,
                    content,
                )
                .map_err(|e| fail("recreate pool", &e))?;
        }
        if width == 0 || height == 0 {
            return Ok(None);
        }
        let copy = self.copy_target(width, height)?;
        let region = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: width,
            bottom: height,
            back: 1,
        };
        // SAFETY: both textures are BGRA on the same device and the box lies inside
        // both. The pool texture stays valid until `frame` closes below.
        unsafe {
            self.context
                .CopySubresourceRegion(&copy, 0, 0, 0, 0, &texture, 0, Some(&region));
        }
        let _ = frame.Close();
        self.next = (self.next + 1) % COPIES;
        Ok(Some(Frame {
            image: copy,
            time: self.clock.now(),
            width,
            height,
        }))
    }

    /// The frame shrunk on the GPU: copied into a mipmapped texture, mips
    /// generated, and the smallest level still at least [`THUMBNAIL`] read back.
    fn thumbnail(&mut self, image: &ID3D11Texture2D) -> Option<Bgra> {
        crate::d3d::thumbnail(&self.device, &self.context, image)
    }
}

impl Drop for Wgc {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
