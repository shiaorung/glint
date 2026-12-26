//! AMD AMF hardware encoder: BGRA D3D11 textures in, H.264 or HEVC
//! Annex B or AV1 OBU packets out. Glint converts each picture to NV12 in the
//! stream's color on the GPU first ([`nv12`]); on a device that cannot
//! draw NV12, AMF is fed BGRA and converts it itself.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

mod ffi;
pub(crate) mod nv12;

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Arc;

use glint_core::clock::Timestamp;
use glint_core::media::{Packet, StreamInfo};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::core::Interface;

use crate::amf_plan::{Input, Plan, Value, When, plan};
use crate::gpu::Probe;
use crate::mf_plan::Stall;
use crate::{EncodeError, Encoder, Settings};
use ffi::*;

/// A short encode through AMF itself, as [`crate::gpu::probe`] does through
/// whichever encoder Glint would pick, with what AMF was fed.
pub fn probe(
    device: &ID3D11Device,
    settings: Settings,
    frames: u32,
) -> Result<(Probe, Input), EncodeError> {
    let texture = crate::upload::gradient(device, settings.width, settings.height)?;
    let mut encoder = AmfEncoder::new(device, settings)?;
    let probe = crate::gpu::measure(&mut encoder, &texture, settings, frames)?;
    Ok((probe, encoder.input()))
}

/// The AMF runtime version, or why it is unavailable (no AMD driver).
pub fn runtime_version() -> Result<String, String> {
    Runtime::get().map(Runtime::version_string)
}

/// An AMF encode session on a caller's D3D11 device.
pub struct AmfEncoder {
    settings: Settings,
    runtime: &'static Runtime,
    context: *mut Context,
    component: *mut Component,
    immediate: ID3D11DeviceContext,
    output_type: Vec<u16>,
    pending: VecDeque<Packet>,
    /// Glint's NV12 conversion, or `None` where AMF is fed BGRA.
    nv12: Option<nv12::Nv12>,
    stall: Stall,
}

// SAFETY: the AMF context and component are used from one thread at a time (the
// pipeline thread owns the encoder); AMF objects have no thread affinity, and the
// D3D11 device is multithread-protected by its creator.
unsafe impl Send for AmfEncoder {}

fn set(component: *mut Component, name: &str, value: Variant) -> Result<(), String> {
    let wname = wide(name);
    // SAFETY: `component` is live; `wname` is NUL-terminated and outlives the call.
    let r = unsafe { ((*(*component).vtbl).head.SetProperty)(component, wname.as_ptr(), value) };
    check(r, name)
}

/// Releases an AMF object through its vtable's `Release` slot.
///
/// # Safety
/// `obj` must be null or a live AMF object whose vtable starts with the AMFInterface head.
unsafe fn release<T>(obj: *mut T) {
    if !obj.is_null() {
        let head = obj as *mut *const StorageHead<T>;
        // SAFETY: guaranteed by the caller.
        unsafe { ((**head).Release)(obj) };
    }
}

impl AmfEncoder {
    /// Opens an encoder on `device`, which must be multithread-protected and must be
    /// the device the input textures live on. An encoder that refuses part of the
    /// settings (a preset, look-ahead, QVBR, a color, NV12 input) is opened as Glint
    /// always opened it, BGRA in, so clipping never stops for a setting;
    /// its settings say which.
    pub fn new(device: &ID3D11Device, settings: Settings) -> Result<Self, EncodeError> {
        match Self::open(device, settings, true) {
            Err(error) => {
                tracing::warn!(
                    %error,
                    ?settings,
                    "AMF refused part of the encoder settings; opening it as always"
                );
                Self::open(device, settings.plain(), false)
            }
            opened => opened,
        }
    }

    /// What it is fed: NV12 Glint converts, or BGRA AMF converts.
    pub fn input(&self) -> Input {
        if self.nv12.is_some() {
            Input::Nv12
        } else {
            Input::Bgra
        }
    }

    /// Opens an encoder with exactly `settings`, or says why AMF refused them: what
    /// [`AmfEncoder::new`] tries first. For checks (`examples/amf_depth`).
    pub fn exact(device: &ID3D11Device, settings: Settings) -> Result<Self, EncodeError> {
        Self::open(device, settings, true)
    }

    /// Opens it with `settings`, fed NV12 Glint converts where `convert` and the
    /// device can draw it, else BGRA.
    fn open(device: &ID3D11Device, settings: Settings, convert: bool) -> Result<Self, EncodeError> {
        let backend = |e: String| EncodeError::Backend(e);
        let runtime = Runtime::get().map_err(EncodeError::Unsupported)?;
        let factory = runtime.factory;
        let mut context: *mut Context = null_mut();
        // SAFETY: the factory lives for the process; the out pointer is valid.
        let r = unsafe { ((*(*factory).vtbl).CreateContext)(factory, &mut context) };
        check(r, "CreateContext").map_err(backend)?;
        let mut encoder = Self {
            settings,
            runtime,
            context,
            component: null_mut(),
            // SAFETY: returns the device's immediate context with a new reference.
            immediate: unsafe { device.GetImmediateContext() }
                .map_err(|e| EncodeError::Backend(e.to_string()))?,
            output_type: Vec::new(),
            pending: VecDeque::new(),
            nv12: None,
            stall: Stall::default(),
        };
        // SAFETY: the context is live; the device pointer is valid while `device` is
        // borrowed, and AMF takes its own reference.
        let r = unsafe { ((*(*context).vtbl).InitDX11)(context, device.as_raw(), AMF_DX11_1) };
        check(r, "InitDX11").map_err(backend)?;

        let (w, h) = (settings.width, settings.height);
        encoder.nv12 = match convert.then(|| nv12::Nv12::new(device, (w, h), settings.color)) {
            Some(Ok(converter)) => Some(converter),
            Some(Err(error)) => {
                tracing::warn!(%error, "AMF fed BGRA: Glint cannot convert to NV12 here");
                None
            }
            None => None,
        };
        let input = encoder.input();
        let plan = plan(&settings, input);
        let id = wide(plan.component);
        let mut component: *mut Component = null_mut();
        // SAFETY: factory and context live; id NUL-terminated; out pointer valid.
        let r = unsafe {
            ((*(*factory).vtbl).CreateComponent)(factory, context, id.as_ptr(), &mut component)
        };
        check(r, plan.component).map_err(EncodeError::Unsupported)?;
        encoder.component = component;
        encoder.output_type = wide(plan.output_type);
        encoder.configure(&plan, true).map_err(backend)?;
        let (w, h) = (w as i32, h as i32);
        let format = match input {
            Input::Nv12 => AMF_SURFACE_NV12,
            Input::Bgra => AMF_SURFACE_BGRA,
        };
        // SAFETY: the component is live and configured.
        let r = unsafe { ((*(*component).vtbl).Init)(component, format, w, h) };
        check(r, "Init").map_err(EncodeError::Unsupported)?;
        // Init reapplies the usage's defaults to dynamic properties, so set
        // them again; static ones refuse after Init, which is fine.
        let _ = encoder.configure(&plan, false);
        tracing::info!(
            codec = settings.codec.name(),
            width = settings.width,
            height = settings.height,
            fps = settings.fps,
            bitrate = settings.bitrate,
            peak = settings.peak,
            rate_control = ?settings.rate_control,
            depth = ?settings.depth,
            color = ?settings.color,
            input = ?input,
            "AMF {} encoder open",
            runtime.version_string()
        );
        Ok(encoder)
    }

    /// Sets the plan's properties: all of them before the encoder starts, where a
    /// refusal fails the open; only the dynamic ones after, where it does not.
    fn configure(&self, plan: &Plan, before_init: bool) -> Result<(), String> {
        for p in &plan.properties {
            if !before_init && matches!(p.when, When::Before | When::Try) {
                continue;
            }
            let value = match p.value {
                Value::Int(v) => Variant::int(v),
                Value::Bool(v) => Variant::bool(v),
                Value::Size(w, h) => Variant::size(w as i32, h as i32),
                Value::Rate(num, den) => Variant::rate(num, den),
            };
            let r = set(self.component, p.name, value);
            if let (When::TryAlways, Err(error)) = (p.when, &r) {
                tracing::warn!(%error, before_init, "AMF refused {}", p.name);
            }
            if before_init && !matches!(p.when, When::Try | When::TryAlways) {
                r?;
            }
        }
        Ok(())
    }

    fn submit(&mut self, surface: *mut Surface) -> Result<(), EncodeError> {
        // A driver that stops taking frames fails the encode, so the recording
        // can stop and start again, instead of holding its thread for good.
        loop {
            // SAFETY: the component and surface are live; AMF adds its own reference.
            let r = unsafe {
                ((*(*self.component).vtbl).SubmitInput)(self.component, surface.cast::<Data>())
            };
            let room = r != AMF_INPUT_FULL;
            let stalled = self.stall.heard(room, std::time::Instant::now(), WAIT);
            match r {
                AMF_OK | AMF_NEED_MORE_INPUT => return Ok(()),
                AMF_INPUT_FULL if stalled => {
                    return Err(EncodeError::Backend(format!(
                        "SubmitInput: no room for a frame in {WAIT:?}"
                    )));
                }
                AMF_INPUT_FULL => {
                    // Make room by collecting finished output, then try again.
                    if self.query()? != Poll::Packet {
                        std::thread::sleep(std::time::Duration::from_micros(200));
                    }
                }
                r => return Err(EncodeError::Backend(format!("SubmitInput: AMF_RESULT {r}"))),
            }
        }
    }

    /// Moves one finished packet, if there is one, into `pending`.
    fn query(&mut self) -> Result<Poll, EncodeError> {
        let mut data: *mut Data = null_mut();
        // SAFETY: the component is live; the out pointer is valid.
        let r = unsafe { ((*(*self.component).vtbl).QueryOutput)(self.component, &mut data) };
        if data.is_null() {
            return match r {
                AMF_EOF => Ok(Poll::Drained),
                AMF_OK | AMF_REPEAT | AMF_NEED_MORE_INPUT => Ok(Poll::Empty),
                r => Err(EncodeError::Backend(format!("QueryOutput: AMF_RESULT {r}"))),
            };
        }
        // SAFETY: `data` is a live AMFData returned by QueryOutput; we own one reference.
        let pts = unsafe { ((*(*data).vtbl).GetPts)(data) };
        let mut kind = Variant::default();
        // SAFETY: data live; name NUL-terminated; out pointer valid.
        let has_kind = unsafe {
            ((*(*data).vtbl).head.GetProperty)(data, self.output_type.as_ptr(), &mut kind)
        } == AMF_OK;
        let mut buffer: *mut c_void = null_mut();
        // SAFETY: data live; the IID is AMFBuffer's.
        let is_buffer =
            unsafe { ((*(*data).vtbl).head.QueryInterface)(data, &IID_AMF_BUFFER, &mut buffer) }
                == AMF_OK;
        let mut bytes = Vec::new();
        if is_buffer {
            let buffer = buffer.cast::<Buffer>();
            // SAFETY: GetNative and GetSize describe one host allocation owned by
            // `buffer`, alive until the release below.
            unsafe {
                let size = ((*(*buffer).vtbl).GetSize)(buffer);
                let ptr = ((*(*buffer).vtbl).GetNative)(buffer).cast::<u8>();
                bytes.extend_from_slice(std::slice::from_raw_parts(ptr, size));
                release(buffer);
            }
        }
        // SAFETY: we own the reference QueryOutput returned.
        unsafe { release(data) };
        if bytes.is_empty() {
            return Ok(Poll::Packet);
        }
        // Output type 0 is IDR (H.264, HEVC) or KEY (AV1) in every codec's enum.
        let keyframe = has_kind && kind.as_int() == Some(0);
        self.pending.push_back(Packet {
            time: Timestamp::from_nanos(u64::try_from(pts).unwrap_or(0).saturating_mul(100)),
            keyframe,
            data: Arc::from(bytes),
        });
        Ok(Poll::Packet)
    }
}

/// The longest the encoder may keep Glint waiting: for room for a frame, or for
/// the frames it holds at the end.
const WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What one output query found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Poll {
    /// A packet (now in `pending`).
    Packet,
    /// Nothing yet.
    Empty,
    /// Drained: nothing more will come.
    Drained,
}

impl Encoder for AmfEncoder {
    type Image = ID3D11Texture2D;

    fn stream(&self) -> StreamInfo {
        self.settings.stream()
    }

    fn backend(&self) -> String {
        format!("AMF {}", self.runtime.version_string())
    }

    fn settings(&self) -> Settings {
        self.settings
    }

    fn on_the_card(&self) -> bool {
        true
    }

    fn encode(
        &mut self,
        image: &ID3D11Texture2D,
        time: Timestamp,
        keyframe: bool,
    ) -> Result<(), EncodeError> {
        let (w, h) = (self.settings.width, self.settings.height);
        let mut desc = Default::default();
        // SAFETY: fills a plain struct.
        unsafe { image.GetDesc(&mut desc) };
        if desc.Width < w || desc.Height < h {
            return Err(EncodeError::Size {
                got: (desc.Width, desc.Height),
                want: (w, h),
            });
        }
        // Glint's NV12 where it converts, the picture itself where AMF does.
        let (source, format) = match self.nv12.as_mut() {
            Some(converter) => (
                converter
                    .convert(image)
                    .map_err(EncodeError::Backend)?
                    .clone(),
                AMF_SURFACE_NV12,
            ),
            None => (image.clone(), AMF_SURFACE_BGRA),
        };
        let mut surface: *mut Surface = null_mut();
        // SAFETY: the context is live; the out pointer is valid. AMF pools surfaces.
        let r = unsafe {
            ((*(*self.context).vtbl).AllocSurface)(
                self.context,
                AMF_MEMORY_DX11,
                format,
                w as i32,
                h as i32,
                &mut surface,
            )
        };
        check(r, "AllocSurface").map_err(EncodeError::Backend)?;
        let result = (|| {
            // SAFETY: a DX11 surface has one plane whose native pointer is its
            // ID3D11Texture2D, alive while `surface` is. `from_raw_borrowed` takes no
            // reference. The copy is ordered on the immediate context before AMF reads.
            unsafe {
                let plane = ((*(*surface).vtbl).GetPlaneAt)(surface, 0);
                let native = ((*(*plane).vtbl).GetNative)(plane);
                let target = ID3D11Texture2D::from_raw_borrowed(&native)
                    .ok_or_else(|| EncodeError::Backend("surface has no texture".into()))?;
                let region = D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: w,
                    bottom: h,
                    back: 1,
                };
                self.immediate
                    .CopySubresourceRegion(target, 0, 0, 0, 0, &source, 0, Some(&region));
                ((*(*surface).vtbl).data.SetPts)(surface, (time.as_nanos() / 100) as i64);
            }
            if keyframe {
                let n = crate::amf_plan::names(self.settings.codec);
                let (name, value) = n.force_key;
                let mut props = vec![(name, Variant::int(value))];
                props.extend(n.force_headers.iter().map(|h| (*h, Variant::bool(true))));
                for (name, value) in props {
                    let wname = wide(name);
                    // SAFETY: surface live; name NUL-terminated and outliving the call.
                    let r = unsafe {
                        ((*(*surface).vtbl).data.head.SetProperty)(surface, wname.as_ptr(), value)
                    };
                    check(r, name).map_err(EncodeError::Backend)?;
                }
            }
            self.submit(surface)
        })();
        // SAFETY: release our reference; the encoder holds its own while it reads.
        unsafe { release(surface) };
        result?;
        while self.query()? == Poll::Packet {}
        Ok(())
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        if self.pending.is_empty() {
            self.query()?;
        }
        Ok(self.pending.pop_front())
    }

    /// Finishes the stream. The encoder takes no more frames afterwards.
    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        // SAFETY: the component is live; Drain finishes queued frames.
        let _ = unsafe { ((*(*self.component).vtbl).Drain)(self.component) };
        let deadline = self.stall.flushed_by(std::time::Instant::now(), WAIT);
        loop {
            match self.query()? {
                Poll::Packet => {}
                Poll::Drained => break,
                Poll::Empty if std::time::Instant::now() > deadline => break,
                Poll::Empty => std::thread::sleep(std::time::Duration::from_micros(500)),
            }
        }
        Ok(self.pending.drain(..).collect())
    }
}

impl Drop for AmfEncoder {
    fn drop(&mut self) {
        // SAFETY: shut down in reverse order of creation; each pointer is live or null.
        unsafe {
            if !self.component.is_null() {
                ((*(*self.component).vtbl).Terminate)(self.component);
                release(self.component);
            }
            ((*(*self.context).vtbl).Terminate)(self.context);
            release(self.context);
        }
    }
}
