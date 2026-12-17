//! Minimal AMF (AMD Advanced Media Framework) bindings: just what the encoder
//! calls. Translated from the MIT-licensed AMF SDK public headers (GPUOpen, AMF
//! 1.5.3): `core/{Factory,Context,Data,Buffer,Surface,Plane,Variant,Result}.h` and
//! `components/{Component,VideoEncoderVCE,VideoEncoderHEVC,VideoEncoderAV1}.h`.
//!
//! Every vtable is mirrored field by field in declaration order, with `usize`
//! placeholders for slots Glint never calls, so a slot's position comes from
//! the struct layout instead of a hand-counted index. AMF is compiled with MSVC; the
//! header notes that MSVC reverses overloaded virtuals, which only affects the
//! `GetPropertyInfo`/`GetPropertyInfoAt` pair in `AMFComponent` (placeholders here).
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]
#![expect(non_snake_case, dead_code, reason = "names mirror the AMF headers")]

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{s, w};

pub(crate) type AmfResult = i32;
pub(crate) const AMF_OK: AmfResult = 0;
pub(crate) const AMF_EOF: AmfResult = 23;
pub(crate) const AMF_REPEAT: AmfResult = 24;
pub(crate) const AMF_INPUT_FULL: AmfResult = 25;
pub(crate) const AMF_NEED_MORE_INPUT: AmfResult = 44;

pub(crate) const AMF_MEMORY_DX11: i32 = 3;
pub(crate) const AMF_DX11_1: i32 = 111;
pub(crate) const AMF_SURFACE_NV12: i32 = 1;
pub(crate) const AMF_SURFACE_BGRA: i32 = 3;

/// AMF 1.5.3, the header version this was written against.
pub(crate) const AMF_FULL_VERSION: u64 = (1 << 48) | (5 << 32) | (3 << 16);

/// AMFVariantStruct: a 4-byte type tag and an 8-aligned 16-byte union.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Variant {
    pub ty: i32,
    pub value: [u64; 2],
}

impl Variant {
    pub(crate) fn bool(v: bool) -> Self {
        Self {
            ty: 1,
            value: [u64::from(v), 0],
        }
    }
    pub(crate) fn int(v: i64) -> Self {
        Self {
            ty: 2,
            value: [v as u64, 0],
        }
    }
    /// AMFSize { width: i32, height: i32 }.
    pub(crate) fn size(w: i32, h: i32) -> Self {
        Self {
            ty: 5,
            value: [u64::from(w as u32) | (u64::from(h as u32) << 32), 0],
        }
    }
    /// AMFRate { num: u32, den: u32 }.
    pub(crate) fn rate(num: u32, den: u32) -> Self {
        Self {
            ty: 7,
            value: [u64::from(num) | (u64::from(den) << 32), 0],
        }
    }
    pub(crate) fn as_int(&self) -> Option<i64> {
        match self.ty {
            1 | 2 => Some(self.value[0] as i64),
            _ => None,
        }
    }
}

#[repr(C)]
pub(crate) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub(crate) const IID_AMF_BUFFER: Guid = Guid {
    data1: 0xb04b7248,
    data2: 0xb6f0,
    data3: 0x4321,
    data4: [0xb6, 0x91, 0xba, 0xa4, 0x74, 0x0f, 0x9f, 0xcb],
};

type Fn<A> = A;

#[repr(C)]
pub(crate) struct FactoryVtbl {
    pub CreateContext: Fn<unsafe extern "system" fn(*mut Factory, *mut *mut Context) -> AmfResult>,
    pub CreateComponent: Fn<
        unsafe extern "system" fn(
            *mut Factory,
            *mut Context,
            *const u16,
            *mut *mut Component,
        ) -> AmfResult,
    >,
    _rest: [usize; 5],
}
#[repr(C)]
pub(crate) struct Factory {
    pub vtbl: *const FactoryVtbl,
}

/// AMFInterface + AMFPropertyStorage head shared by every object.
#[repr(C)]
pub(crate) struct StorageHead<T> {
    pub Acquire: unsafe extern "system" fn(*mut T) -> i32,
    pub Release: unsafe extern "system" fn(*mut T) -> i32,
    pub QueryInterface:
        unsafe extern "system" fn(*mut T, *const Guid, *mut *mut c_void) -> AmfResult,
    pub SetProperty: unsafe extern "system" fn(*mut T, *const u16, Variant) -> AmfResult,
    pub GetProperty: unsafe extern "system" fn(*mut T, *const u16, *mut Variant) -> AmfResult,
    _storage: [usize; 8], // HasProperty .. RemoveObserver
}

#[repr(C)]
pub(crate) struct ContextVtbl {
    pub head: StorageHead<Context>,
    pub Terminate: unsafe extern "system" fn(*mut Context) -> AmfResult, // 13
    _dx9: [usize; 4],                                                    // 14..17
    pub InitDX11: unsafe extern "system" fn(*mut Context, *mut c_void, i32) -> AmfResult, // 18
    _to_alloc: [usize; 25],                                              // 19..43
    pub AllocSurface:
        unsafe extern "system" fn(*mut Context, i32, i32, i32, i32, *mut *mut Surface) -> AmfResult, // 44
    _to_ctx2: [usize; 10], // 45..54
}
#[repr(C)]
pub(crate) struct Context {
    pub vtbl: *const ContextVtbl,
}

#[repr(C)]
pub(crate) struct Context2Vtbl {
    pub base: ContextVtbl, // 0..54
    _to_dx12: [usize; 10], // 55..64
    pub InitDX12: unsafe extern "system" fn(*mut Context2, *mut c_void, i32) -> AmfResult, // 65
    pub GetDX12Device: unsafe extern "system" fn(*mut Context2, i32) -> *mut c_void, // 66
    _lock: [usize; 2],     // 67, 68
    pub CreateSurfaceFromDX12Native: unsafe extern "system" fn(
        *mut Context2,
        *mut c_void,
        *mut *mut Surface,
        *mut c_void,
    ) -> AmfResult, // 69
}
#[repr(C)]
pub(crate) struct Context2 {
    pub vtbl: *const Context2Vtbl,
}

#[repr(C)]
pub(crate) struct ComponentVtbl {
    pub head: StorageHead<Component>, // 0..12
    _ex: [usize; 4],                  // 13..16
    pub Init: unsafe extern "system" fn(*mut Component, i32, i32, i32) -> AmfResult, // 17
    _reinit: usize,                   // 18
    pub Terminate: unsafe extern "system" fn(*mut Component) -> AmfResult, // 19
    pub Drain: unsafe extern "system" fn(*mut Component) -> AmfResult, // 20
    _flush: usize,                    // 21
    pub SubmitInput: unsafe extern "system" fn(*mut Component, *mut Data) -> AmfResult, // 22
    pub QueryOutput: unsafe extern "system" fn(*mut Component, *mut *mut Data) -> AmfResult, // 23
}
#[repr(C)]
pub(crate) struct Component {
    pub vtbl: *const ComponentVtbl,
}

#[repr(C)]
pub(crate) struct DataVtbl<T> {
    pub head: StorageHead<T>, // 0..12
    _memtype: usize,          // 13
    pub Duplicate: unsafe extern "system" fn(*mut T, i32, *mut *mut Data) -> AmfResult, // 14
    pub Convert: unsafe extern "system" fn(*mut T, i32) -> AmfResult, // 15
    _interop_to_ispts: [usize; 3], // 16..18
    pub SetPts: unsafe extern "system" fn(*mut T, i64), // 19
    pub GetPts: unsafe extern "system" fn(*mut T) -> i64, // 20
    _duration: [usize; 2],    // 21, 22
}
#[repr(C)]
pub(crate) struct Data {
    pub vtbl: *const DataVtbl<Data>,
}

#[repr(C)]
pub(crate) struct BufferVtbl {
    pub data: DataVtbl<Buffer>,                                   // 0..22
    _set_size: usize,                                             // 23
    pub GetSize: unsafe extern "system" fn(*mut Buffer) -> usize, // 24
    pub GetNative: unsafe extern "system" fn(*mut Buffer) -> *mut c_void, // 25
}
#[repr(C)]
pub(crate) struct Buffer {
    pub vtbl: *const BufferVtbl,
}

#[repr(C)]
pub(crate) struct SurfaceVtbl {
    pub data: DataVtbl<Surface>, // 0..22
    _format: usize,              // 23
    pub GetPlanesCount: unsafe extern "system" fn(*mut Surface) -> usize, // 24
    pub GetPlaneAt: unsafe extern "system" fn(*mut Surface, usize) -> *mut Plane, // 25
}
#[repr(C)]
pub(crate) struct Surface {
    pub vtbl: *const SurfaceVtbl,
}

#[repr(C)]
pub(crate) struct PlaneVtbl {
    _iface: [usize; 3],                                                  // 0..2
    _ty: usize,                                                          // 3
    pub GetNative: unsafe extern "system" fn(*mut Plane) -> *mut c_void, // 4
    _px: usize,                                                          // 5
    _offsets: [usize; 2],                                                // 6, 7
    pub GetWidth: unsafe extern "system" fn(*mut Plane) -> i32,          // 8
    pub GetHeight: unsafe extern "system" fn(*mut Plane) -> i32,         // 9
    pub GetHPitch: unsafe extern "system" fn(*mut Plane) -> i32,         // 10
}
#[repr(C)]
pub(crate) struct Plane {
    pub vtbl: *const PlaneVtbl,
}

/// A NUL-terminated UTF-16 property name.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The loaded runtime and its factory. The DLL stays loaded for the process.
pub(crate) struct Runtime {
    pub factory: *mut Factory,
    pub version: u64,
    _module: HMODULE,
}

// SAFETY: AMFFactory has no thread affinity (the AMF samples create contexts and
// components from worker threads); the pointer is never written after loading, and
// the DLL is never unloaded.
unsafe impl Send for Runtime {}
// SAFETY: as above.
unsafe impl Sync for Runtime {}

static RUNTIME: std::sync::OnceLock<Result<Runtime, String>> = std::sync::OnceLock::new();

impl Runtime {
    /// The process-wide runtime, loaded on first use. `Err` on machines without an
    /// AMD driver.
    pub(crate) fn get() -> Result<&'static Runtime, String> {
        RUNTIME
            .get_or_init(Self::load)
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Loads `amfrt64.dll`, which ships with the AMD driver.
    fn load() -> Result<Self, String> {
        type InitFn = unsafe extern "C" fn(u64, *mut *mut Factory) -> AmfResult;
        type QueryFn = unsafe extern "C" fn(*mut u64) -> AmfResult;
        // SAFETY: LoadLibraryW with a static NUL-terminated name; the handle is kept
        // for the life of the process so function pointers stay valid.
        let module =
            unsafe { LoadLibraryW(w!("amfrt64.dll")) }.map_err(|e| format!("amfrt64.dll: {e}"))?;
        // SAFETY: names are static NUL-terminated ASCII; a null result is handled.
        let init = unsafe { GetProcAddress(module, s!("AMFInit")) }.ok_or("AMFInit missing")?;
        // SAFETY: as above.
        let query = unsafe { GetProcAddress(module, s!("AMFQueryVersion")) }
            .ok_or("AMFQueryVersion missing")?;
        // SAFETY: the exported symbols have exactly these signatures (Factory.h:105-106).
        let (init, query): (InitFn, QueryFn) = unsafe {
            (
                std::mem::transmute::<unsafe extern "system" fn() -> isize, InitFn>(init),
                std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryFn>(query),
            )
        };
        let mut version = 0u64;
        // SAFETY: `version` is a valid out pointer.
        check(unsafe { query(&mut version) }, "AMFQueryVersion")?;
        let mut factory = null_mut();
        // SAFETY: `factory` is a valid out pointer; the version is the header version.
        check(unsafe { init(AMF_FULL_VERSION, &mut factory) }, "AMFInit")?;
        Ok(Self {
            factory,
            version,
            _module: module,
        })
    }

    pub(crate) fn version_string(&self) -> String {
        let v = self.version;
        format!(
            "{}.{}.{}.{}",
            v >> 48,
            (v >> 32) & 0xffff,
            (v >> 16) & 0xffff,
            v & 0xffff
        )
    }
}

pub(crate) fn check(result: AmfResult, what: &str) -> Result<(), String> {
    if result == AMF_OK {
        Ok(())
    } else {
        Err(format!("{what} failed: AMF_RESULT {result}"))
    }
}
