//! FFmpeg's decoders, loaded at run time from Glint's own folder: for video
//! Windows cannot decode itself (HEVC on a PC without the Store's extension, say).
//! Glint links none of FFmpeg's libraries: they load on first use, by full path
//! from the folder Glint runs from, and only the build this was written against
//! (see [`crate::ff_plan::MAJORS`]). Without them, video is Windows' alone, as
//! before.
//!
//! A file is read only from the disk, only as one of a few containers, and only
//! through a few video decoders ([`crate::ff_plan`]). Each picture is converted
//! to BGRA on the CPU and handed over as a texture on the caller's D3D11 device,
//! as Windows' reader hands its pictures.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::Duration;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HSTRING, PCSTR};

use crate::ff_plan::{
    CODECS, FORMATS, LIBRARIES, MAJORS, Majors, PROTOCOLS, full_range, hns_of, matrix, ticks_of,
};

/// Where fields sit in FFmpeg 8.1's structs, in bytes: read from its headers with
/// the C compiler's `offsetof`. They hold for the majors in [`MAJORS`], which are
/// checked before anything is read.
mod at {
    pub(super) const FORMAT_NB_STREAMS: usize = 44;
    pub(super) const FORMAT_STREAMS: usize = 48;
    pub(super) const FORMAT_DURATION: usize = 104;
    pub(super) const STREAM_CODECPAR: usize = 16;
    pub(super) const STREAM_TIME_BASE: usize = 32;
    pub(super) const PACKET_STREAM_INDEX: usize = 36;
    pub(super) const FRAME_DATA: usize = 0;
    pub(super) const FRAME_LINESIZE: usize = 64;
    pub(super) const FRAME_WIDTH: usize = 104;
    pub(super) const FRAME_HEIGHT: usize = 108;
    pub(super) const FRAME_FORMAT: usize = 116;
    pub(super) const FRAME_COLOR_RANGE: usize = 280;
    pub(super) const FRAME_COLORSPACE: usize = 292;
    pub(super) const FRAME_BEST_EFFORT_TIMESTAMP: usize = 304;
}

/// `AVMEDIA_TYPE_VIDEO`.
const VIDEO: c_int = 0;
/// `AVSEEK_FLAG_BACKWARD`: the keyframe at or before.
const BACKWARD: c_int = 1;
/// `AVERROR(EAGAIN)`.
const AGAIN: c_int = -11;
/// `AVERROR_EOF`.
const END: c_int = -541_478_725;
/// `AV_PIX_FMT_BGRA`.
const BGRA: c_int = 28;
/// `SWS_BILINEAR`.
const BILINEAR: c_int = 2;
/// `AV_LOG_QUIET`: FFmpeg prints nothing.
const QUIET: c_int = -8;
/// swscale's 1.0 for contrast and saturation (16.16 fixed point).
const ONE: c_int = 1 << 16;
/// `AV_TIME_BASE`: a file's duration is in microseconds.
const MICROSECONDS: (i32, i32) = (1, 1_000_000);

type Ptr = *mut c_void;

/// The functions used, from the four libraries, which stay loaded for the
/// process's life so the pointers stay valid.
struct Lib {
    av_version_info: unsafe extern "C" fn() -> *const c_char,
    av_log_set_level: unsafe extern "C" fn(c_int),
    av_dict_set: unsafe extern "C" fn(*mut Ptr, *const c_char, *const c_char, c_int) -> c_int,
    av_dict_free: unsafe extern "C" fn(*mut Ptr),
    av_frame_alloc: unsafe extern "C" fn() -> Ptr,
    av_frame_free: unsafe extern "C" fn(*mut Ptr),
    av_frame_unref: unsafe extern "C" fn(Ptr),
    avcodec_alloc_context3: unsafe extern "C" fn(*const c_void) -> Ptr,
    avcodec_parameters_to_context: unsafe extern "C" fn(Ptr, *const c_void) -> c_int,
    avcodec_open2: unsafe extern "C" fn(Ptr, *const c_void, *mut Ptr) -> c_int,
    avcodec_send_packet: unsafe extern "C" fn(Ptr, *const c_void) -> c_int,
    avcodec_receive_frame: unsafe extern "C" fn(Ptr, Ptr) -> c_int,
    avcodec_flush_buffers: unsafe extern "C" fn(Ptr),
    avcodec_free_context: unsafe extern "C" fn(*mut Ptr),
    av_packet_alloc: unsafe extern "C" fn() -> Ptr,
    av_packet_free: unsafe extern "C" fn(*mut Ptr),
    av_packet_unref: unsafe extern "C" fn(Ptr),
    avformat_open_input:
        unsafe extern "C" fn(*mut Ptr, *const c_char, *const c_void, *mut Ptr) -> c_int,
    avformat_find_stream_info: unsafe extern "C" fn(Ptr, *mut Ptr) -> c_int,
    av_find_best_stream:
        unsafe extern "C" fn(Ptr, c_int, c_int, c_int, *mut *const c_void, c_int) -> c_int,
    av_read_frame: unsafe extern "C" fn(Ptr, Ptr) -> c_int,
    av_seek_frame: unsafe extern "C" fn(Ptr, c_int, i64, c_int) -> c_int,
    avformat_close_input: unsafe extern "C" fn(*mut Ptr),
    sws_get_cached_context: unsafe extern "C" fn(
        Ptr,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        Ptr,
        Ptr,
        *const f64,
    ) -> Ptr,
    sws_scale: unsafe extern "C" fn(
        Ptr,
        *const *const u8,
        *const c_int,
        c_int,
        c_int,
        *const *mut u8,
        *const c_int,
    ) -> c_int,
    sws_free_context: unsafe extern "C" fn(Ptr),
    sws_set_colorspace_details: unsafe extern "C" fn(
        Ptr,
        *const c_int,
        c_int,
        *const c_int,
        c_int,
        c_int,
        c_int,
        c_int,
    ) -> c_int,
    sws_get_coefficients: unsafe extern "C" fn(c_int) -> *const c_int,
    _modules: Vec<HMODULE>,
}

// SAFETY: the struct holds function pointers and module handles, which any thread
// may use; FFmpeg's functions are called on objects one thread owns.
unsafe impl Send for Lib {}
// SAFETY: as above; nothing in it changes after loading.
unsafe impl Sync for Lib {}

static LIB: OnceLock<Result<Lib, String>> = OnceLock::new();

/// An export of `module` as the function type it is assigned to.
macro_rules! export {
    ($module:expr, $name:literal) => {{
        // SAFETY: the name is a NUL-terminated literal; a missing export is an
        // error, not a call.
        let address = unsafe { GetProcAddress($module, PCSTR(concat!($name, "\0").as_ptr())) }
            .ok_or(concat!("FFmpeg: ", $name, " is missing"))?;
        // SAFETY: the export has the signature the field it fills declares, as in
        // FFmpeg 8.1's headers; the libraries' majors were checked first.
        unsafe { as_function(address) }
    }};
}

/// What `GetProcAddress` gave as the function type `F`.
///
/// # Safety
///
/// `F` is a function pointer type matching the export's real signature.
unsafe fn as_function<F: Copy>(address: unsafe extern "system" fn() -> isize) -> F {
    debug_assert_eq!(size_of::<F>(), size_of::<usize>(), "a function pointer");
    // SAFETY: as the caller promises; both are one pointer wide.
    unsafe { std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, F>(&address) }
}

/// A library's version function.
type Version = unsafe extern "C" fn() -> c_uint;

impl Lib {
    /// The libraries, loaded on first use: `Err` where they are missing or are not
    /// the build this was written for.
    fn get() -> Result<&'static Lib, String> {
        LIB.get_or_init(Self::load).as_ref().map_err(Clone::clone)
    }

    fn load() -> Result<Self, String> {
        let dir = folder().ok_or("FFmpeg: no folder to load it from")?;
        let mut modules = Vec::new();
        for name in LIBRARIES {
            let path = HSTRING::from(dir.join(name).as_os_str());
            // SAFETY: a full path; the flags limit its own imports to its folder and
            // System32, never the working folder or PATH. The handle is kept for the
            // process's life.
            let module = unsafe {
                LoadLibraryExW(
                    &path,
                    None,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            }
            .map_err(|e| format!("FFmpeg: {name}: {e}"))?;
            modules.push(module);
        }
        let [avutil, avcodec, avformat, swscale] = modules[..] else {
            return Err("FFmpeg: a library is missing".into());
        };
        let versions: [Version; 4] = [
            export!(avcodec, "avcodec_version"),
            export!(avformat, "avformat_version"),
            export!(avutil, "avutil_version"),
            export!(swscale, "swscale_version"),
        ];
        // SAFETY: each takes nothing and returns its library's version.
        let [c, f, u, s] = versions.map(|v| unsafe { v() });
        let majors = Majors::of(c, f, u, s);
        if majors != MAJORS {
            return Err(format!(
                "FFmpeg: {majors:?} is not the build Glint was made for"
            ));
        }
        let lib = Self {
            av_version_info: export!(avutil, "av_version_info"),
            av_log_set_level: export!(avutil, "av_log_set_level"),
            av_dict_set: export!(avutil, "av_dict_set"),
            av_dict_free: export!(avutil, "av_dict_free"),
            av_frame_alloc: export!(avutil, "av_frame_alloc"),
            av_frame_free: export!(avutil, "av_frame_free"),
            av_frame_unref: export!(avutil, "av_frame_unref"),
            avcodec_alloc_context3: export!(avcodec, "avcodec_alloc_context3"),
            avcodec_parameters_to_context: export!(avcodec, "avcodec_parameters_to_context"),
            avcodec_open2: export!(avcodec, "avcodec_open2"),
            avcodec_send_packet: export!(avcodec, "avcodec_send_packet"),
            avcodec_receive_frame: export!(avcodec, "avcodec_receive_frame"),
            avcodec_flush_buffers: export!(avcodec, "avcodec_flush_buffers"),
            avcodec_free_context: export!(avcodec, "avcodec_free_context"),
            av_packet_alloc: export!(avcodec, "av_packet_alloc"),
            av_packet_free: export!(avcodec, "av_packet_free"),
            av_packet_unref: export!(avcodec, "av_packet_unref"),
            avformat_open_input: export!(avformat, "avformat_open_input"),
            avformat_find_stream_info: export!(avformat, "avformat_find_stream_info"),
            av_find_best_stream: export!(avformat, "av_find_best_stream"),
            av_read_frame: export!(avformat, "av_read_frame"),
            av_seek_frame: export!(avformat, "av_seek_frame"),
            avformat_close_input: export!(avformat, "avformat_close_input"),
            sws_get_cached_context: export!(swscale, "sws_getCachedContext"),
            sws_scale: export!(swscale, "sws_scale"),
            sws_free_context: export!(swscale, "sws_freeContext"),
            sws_set_colorspace_details: export!(swscale, "sws_setColorspaceDetails"),
            sws_get_coefficients: export!(swscale, "sws_getCoefficients"),
            _modules: modules,
        };
        // SAFETY: a plain setting; FFmpeg's own messages would go nowhere useful.
        unsafe { (lib.av_log_set_level)(QUIET) };
        Ok(lib)
    }
}

/// The folder the libraries are in: Glint's own, beside the program; or, for
/// development and tests, the folder `GLINT_FFMPEG` names.
fn folder() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("GLINT_FFMPEG") {
        return Some(PathBuf::from(dir));
    }
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// FFmpeg's version, as its build names it, once loaded: `Err` says why it is
/// not there.
pub fn version() -> Result<String, String> {
    let lib = Lib::get()?;
    // SAFETY: returns a static NUL-terminated string.
    let text = unsafe { CStr::from_ptr((lib.av_version_info)()) };
    Ok(text.to_string_lossy().into_owned())
}

/// Whether FFmpeg decodes first, before Windows is tried: for checking it on a
/// PC whose Windows decodes everything (`GLINT_DECODER=ffmpeg`).
pub fn first() -> bool {
    std::env::var_os("GLINT_DECODER").is_some_and(|v| v.eq_ignore_ascii_case("ffmpeg"))
}

/// A picture read: its media time and its BGRA texture.
pub struct Picture {
    /// Media time, 100 ns: below zero for one an edit list puts before the start.
    pub time: i64,
    /// The picture, BGRA, on the reader's device; its own, not shared.
    pub texture: ID3D11Texture2D,
}

/// A video file read by FFmpeg: its pictures in order from the last seek, each in
/// BGRA at the size shown (or the size asked for) on a D3D11 device.
pub struct Reader {
    lib: &'static Lib,
    format: Ptr,
    codec: Ptr,
    packet: Ptr,
    frame: Ptr,
    scaler: Ptr,
    stream: c_int,
    base: (i32, i32),
    duration: Option<Duration>,
    asked: Option<(u32, u32)>,
    device: ID3D11Device,
    pixels: Vec<u8>,
    /// What the scaler was last made for and told: the picture's size and pixel
    /// format, the size out, the matrix and whether the range is full. FFmpeg
    /// remakes the scaler when the first three change, maybe at the same address,
    /// and a new one must be told the colors again.
    colors: Option<Colors>,
    /// The file is read to its end and the decoder told so.
    drained: bool,
    /// On the way to the picture showing at this time (100 ns): what is decoded before
    /// it is not converted, which costs as much again as decoding it.
    going: Option<i64>,
    /// The frame decoded before `frame` on the way, which may be the one showing there;
    /// and what is left of the two to give.
    other: Ptr,
    left: Left,
}

/// What [`Reader::other`] holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Nothing to give.
    Nothing,
    /// The newest frame before the place gone to.
    Before,
    /// The frame at or past that place, decoded already: the next to give.
    Next,
}

/// See [`Reader::colors`].
type Colors = ((c_int, c_int), c_int, (c_int, c_int), i32, bool);

/// `options` as a new FFmpeg dictionary; the caller frees it.
fn dictionary(lib: &Lib, options: &[(&str, &str)]) -> Result<Ptr, String> {
    let mut dict: Ptr = null_mut();
    for (key, value) in options {
        let key = CString::new(*key).map_err(|e| e.to_string())?;
        let value = CString::new(*value).map_err(|e| e.to_string())?;
        // SAFETY: `dict` starts null and is grown by FFmpeg; both strings are copied.
        let set = unsafe { (lib.av_dict_set)(&mut dict, key.as_ptr(), value.as_ptr(), 0) };
        if set < 0 {
            // SAFETY: frees what was made so far.
            unsafe { (lib.av_dict_free)(&mut dict) };
            return Err(format!("FFmpeg: option {}: {set}", key.to_string_lossy()));
        }
    }
    Ok(dict)
}

/// The field of `T` at `offset` bytes into the struct at `base`.
///
/// # Safety
///
/// `base` points at a live struct of FFmpeg's checked majors with a `T` at
/// `offset`.
unsafe fn field<T: Copy>(base: *const c_void, offset: usize) -> T {
    // SAFETY: as the caller promises; unaligned reads need no alignment.
    unsafe { base.cast::<u8>().add(offset).cast::<T>().read_unaligned() }
}

impl Reader {
    /// Opens `path` for its pictures on `device`, each at `asked` (`None`: the
    /// size shown), from the start.
    pub fn open(
        path: &Path,
        device: &ID3D11Device,
        asked: Option<(u32, u32)>,
    ) -> Result<Self, String> {
        let lib = Lib::get()?;
        let text = path.to_str().ok_or("FFmpeg: a path it cannot be given")?;
        let url = CString::new(format!("file:{text}")).map_err(|e| e.to_string())?;
        let mut reader = Self {
            lib,
            format: null_mut(),
            codec: null_mut(),
            packet: null_mut(),
            frame: null_mut(),
            scaler: null_mut(),
            stream: -1,
            base: (0, 1),
            duration: None,
            asked,
            device: device.clone(),
            pixels: Vec::new(),
            colors: None,
            drained: false,
            going: None,
            other: null_mut(),
            left: Left::Nothing,
        };
        let mut options = dictionary(
            lib,
            &[
                ("protocol_whitelist", PROTOCOLS),
                ("format_whitelist", FORMATS),
                ("codec_whitelist", CODECS),
                // Times as the file stores them, as Windows reads them: its
                // reader does not apply an MP4's edit list either.
                ("ignore_editlist", "1"),
            ],
        )?;
        // SAFETY: `format` is null, so FFmpeg makes the context (and frees it if
        // opening fails); the URL and options outlive the call.
        let opened = unsafe {
            (lib.avformat_open_input)(&mut reader.format, url.as_ptr(), null(), &mut options)
        };
        // SAFETY: frees what the call left of the options.
        unsafe { (lib.av_dict_free)(&mut options) };
        if opened < 0 {
            return Err(format!("FFmpeg: open: {opened}"));
        }
        // SAFETY: an open context; no per-stream options.
        let found = unsafe { (lib.avformat_find_stream_info)(reader.format, null_mut()) };
        if found < 0 {
            return Err(format!("FFmpeg: stream info: {found}"));
        }
        let mut decoder: *const c_void = null();
        // SAFETY: an open context; `decoder` receives the stream's decoder.
        let stream =
            unsafe { (lib.av_find_best_stream)(reader.format, VIDEO, -1, -1, &mut decoder, 0) };
        if stream < 0 || decoder.is_null() {
            return Err(format!("FFmpeg: no video it can decode: {stream}"));
        }
        reader.stream = stream;
        // SAFETY: the context is open and its streams' array holds `nb_streams`
        // entries, `stream` among them; the fields are at their checked offsets.
        let (parameters, base, duration) = unsafe {
            let count: c_uint = field(reader.format, at::FORMAT_NB_STREAMS);
            let streams: *const Ptr = field(reader.format, at::FORMAT_STREAMS);
            let index = usize::try_from(stream).map_err(|e| e.to_string())?;
            if index >= count as usize {
                return Err("FFmpeg: a stream past the last".into());
            }
            let s = *streams.add(index);
            let parameters: *const c_void = field(s, at::STREAM_CODECPAR);
            // An AVRational: the numerator, then the denominator.
            let num: c_int = field(s, at::STREAM_TIME_BASE);
            let den: c_int = field(s, at::STREAM_TIME_BASE + 4);
            let duration: i64 = field(reader.format, at::FORMAT_DURATION);
            (parameters, (num, den), duration)
        };
        reader.base = base;
        reader.duration = hns_of(duration, MICROSECONDS)
            .and_then(|hns| u64::try_from(hns).ok())
            .filter(|&hns| hns > 0)
            .map(|hns| Duration::from_nanos(hns.saturating_mul(100)));
        // SAFETY: `decoder` is the stream's decoder, from FFmpeg.
        reader.codec = unsafe { (lib.avcodec_alloc_context3)(decoder) };
        if reader.codec.is_null() {
            return Err("FFmpeg: no decoder context".into());
        }
        // SAFETY: a fresh context and the stream's own parameters.
        let copied = unsafe { (lib.avcodec_parameters_to_context)(reader.codec, parameters) };
        if copied < 0 {
            return Err(format!("FFmpeg: parameters: {copied}"));
        }
        let mut options = dictionary(lib, &[("threads", "auto"), ("codec_whitelist", CODECS)])?;
        // SAFETY: the context was made for this decoder; the options outlive the call.
        let ready = unsafe { (lib.avcodec_open2)(reader.codec, decoder, &mut options) };
        // SAFETY: frees what the call left of the options.
        unsafe { (lib.av_dict_free)(&mut options) };
        if ready < 0 {
            return Err(format!("FFmpeg: decoder: {ready}"));
        }
        // SAFETY: plain allocations, freed on drop.
        unsafe {
            reader.packet = (lib.av_packet_alloc)();
            reader.frame = (lib.av_frame_alloc)();
            reader.other = (lib.av_frame_alloc)();
        }
        if reader.packet.is_null() || reader.frame.is_null() || reader.other.is_null() {
            return Err("FFmpeg: out of memory".into());
        }
        Ok(reader)
    }

    /// How long the file plays, where it says.
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Starts over from the keyframe at or before `to` (100 ns).
    pub fn seek(&mut self, to: i64) -> Result<(), String> {
        let ticks = ticks_of(to, self.base);
        // SAFETY: an open context and decoder; the stream is the video's.
        let sought = unsafe { (self.lib.av_seek_frame)(self.format, self.stream, ticks, BACKWARD) };
        // SAFETY: drops what the decoder holds from before the seek.
        unsafe { (self.lib.avcodec_flush_buffers)(self.codec) };
        self.drained = false;
        (self.going, self.left) = (None, Left::Nothing);
        if sought < 0 {
            return Err(format!("FFmpeg: seek: {sought}"));
        }
        Ok(())
    }

    /// As [`Reader::seek`], for the picture showing at `to` (100 ns) and those after:
    /// the ones before it are decoded and passed over.
    pub fn go_to(&mut self, to: i64) -> Result<(), String> {
        self.seek(to)?;
        self.going = Some(to);
        Ok(())
    }

    /// The next picture: `None` at the end of the file.
    pub fn read(&mut self) -> Result<Option<Picture>, String> {
        while self.next_frame()? {
            let picture = self.picture();
            // SAFETY: the frame's buffers are given back; the frame is reused.
            unsafe { (self.lib.av_frame_unref)(self.frame) };
            // Without a time to show it at, the next.
            if let Some(picture) = picture? {
                return Ok(Some(picture));
            }
        }
        Ok(None)
    }

    /// The next frame to give, into `self.frame`; false at the end of the file. On the
    /// way to a place, that is the newest frame before it, unless one lies on it.
    fn next_frame(&mut self) -> Result<bool, String> {
        if self.left == Left::Next {
            self.left = Left::Nothing;
            std::mem::swap(&mut self.frame, &mut self.other);
            return Ok(true);
        }
        while self.decode()? {
            let Some(to) = self.going else {
                return Ok(true);
            };
            // SAFETY: a frame the decoder just filled; the field is at its checked
            // offset.
            let stamp: i64 = unsafe { field(self.frame, at::FRAME_BEST_EFFORT_TIMESTAMP) };
            match hns_of(stamp, self.base) {
                None => {} // no time to show it at
                Some(time) if time < to => {
                    std::mem::swap(&mut self.frame, &mut self.other);
                    self.left = Left::Before;
                }
                Some(time) => {
                    self.going = None;
                    if self.left == Left::Before && time > to {
                        std::mem::swap(&mut self.frame, &mut self.other);
                        self.left = Left::Next;
                    } else {
                        self.left = Left::Nothing;
                    }
                    return Ok(true);
                }
            }
        }
        // The file ends before the place gone to: its last frame shows there.
        self.going = None;
        let last = self.left == Left::Before;
        self.left = Left::Nothing;
        if last {
            std::mem::swap(&mut self.frame, &mut self.other);
        }
        Ok(last)
    }

    /// Decodes the next frame into `self.frame`; false at the end of the file.
    fn decode(&mut self) -> Result<bool, String> {
        let lib = self.lib;
        loop {
            // SAFETY: an open decoder and an allocated frame, which it empties first.
            let got = unsafe { (lib.avcodec_receive_frame)(self.codec, self.frame) };
            if got == 0 {
                return Ok(true);
            }
            if got == END || (got == AGAIN && self.drained) {
                return Ok(false);
            }
            if got != AGAIN {
                return Err(format!("FFmpeg: decode: {got}"));
            }
            // SAFETY: an open context and an allocated, empty packet.
            let read = unsafe { (lib.av_read_frame)(self.format, self.packet) };
            if read < 0 {
                if read != END {
                    tracing::warn!(error = read, "FFmpeg: reading stopped early");
                }
                self.drained = true;
                // SAFETY: a null packet tells the decoder the stream ended.
                unsafe { (lib.avcodec_send_packet)(self.codec, null()) };
                continue;
            }
            // SAFETY: a packet FFmpeg just filled; its field is at its checked offset.
            let index: c_int = unsafe { field(self.packet, at::PACKET_STREAM_INDEX) };
            if index == self.stream {
                // SAFETY: an open decoder and a filled packet, which it references.
                let sent = unsafe { (lib.avcodec_send_packet)(self.codec, self.packet) };
                if sent < 0 {
                    // A damaged packet is skipped, as a player would.
                    tracing::debug!(error = sent, "FFmpeg: a packet refused");
                }
            }
            // SAFETY: the packet is emptied for the next read.
            unsafe { (lib.av_packet_unref)(self.packet) };
        }
    }

    /// The decoded frame as a picture: `None` for one without a time.
    fn picture(&mut self) -> Result<Option<Picture>, String> {
        let lib = self.lib;
        // SAFETY: a frame the decoder just filled; its fields are at their checked
        // offsets.
        let (width, height, format, data, lines, range, space, stamp) = unsafe {
            let width: c_int = field(self.frame, at::FRAME_WIDTH);
            let height: c_int = field(self.frame, at::FRAME_HEIGHT);
            let format: c_int = field(self.frame, at::FRAME_FORMAT);
            let data: [*const u8; 8] = field(self.frame, at::FRAME_DATA);
            let lines: [c_int; 8] = field(self.frame, at::FRAME_LINESIZE);
            let range: c_int = field(self.frame, at::FRAME_COLOR_RANGE);
            let space: c_int = field(self.frame, at::FRAME_COLORSPACE);
            let stamp: i64 = field(self.frame, at::FRAME_BEST_EFFORT_TIMESTAMP);
            (width, height, format, data, lines, range, space, stamp)
        };
        let Some(time) = hns_of(stamp, self.base) else {
            return Ok(None);
        };
        let (w, h) = (
            u32::try_from(width).map_err(|e| e.to_string())?,
            u32::try_from(height).map_err(|e| e.to_string())?,
        );
        if w == 0 || h == 0 {
            return Ok(None);
        }
        let (ow, oh) = self.asked.unwrap_or((w, h));
        let (out_w, out_h) = (
            c_int::try_from(ow).map_err(|e| e.to_string())?,
            c_int::try_from(oh).map_err(|e| e.to_string())?,
        );
        // SAFETY: the cached context is reused while nothing changes, else freed
        // and remade by FFmpeg; no filters or parameters.
        self.scaler = unsafe {
            (lib.sws_get_cached_context)(
                self.scaler,
                width,
                height,
                format,
                out_w,
                out_h,
                BGRA,
                BILINEAR,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if self.scaler.is_null() {
            return Err(format!("FFmpeg: no way from pixel format {format} to BGRA"));
        }
        let colors = (
            (width, height),
            format,
            (out_w, out_h),
            matrix(space, h),
            full_range(range),
        );
        if self.colors != Some(colors) {
            // SAFETY: the coefficient tables are FFmpeg's static ones; RGB out is
            // full range; brightness 0, contrast and saturation 1.
            unsafe {
                let table = (lib.sws_get_coefficients)(colors.3);
                (lib.sws_set_colorspace_details)(
                    self.scaler,
                    table,
                    c_int::from(colors.4),
                    table,
                    1,
                    0,
                    ONE,
                    ONE,
                );
            }
            self.colors = Some(colors);
        }
        let stride = ow as usize * 4;
        self.pixels.resize(stride * oh as usize, 0);
        let out = [self.pixels.as_mut_ptr(), null_mut(), null_mut(), null_mut()];
        let out_lines = [c_int::try_from(stride).map_err(|e| e.to_string())?, 0, 0, 0];
        // SAFETY: the source planes and strides are the frame's own, `height` rows
        // tall; the destination holds `oh` rows of `stride` bytes.
        let rows = unsafe {
            (lib.sws_scale)(
                self.scaler,
                data.as_ptr(),
                lines.as_ptr(),
                0,
                height,
                out.as_ptr(),
                out_lines.as_ptr(),
            )
        };
        if rows != out_h {
            return Err(format!("FFmpeg: converted {rows} of {out_h} rows"));
        }
        let texture = self.texture((ow, oh))?;
        Ok(Some(Picture { time, texture }))
    }

    /// The converted pixels as a texture of `size`, its own.
    fn texture(&self, size: (u32, u32)) -> Result<ID3D11Texture2D, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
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
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: self.pixels.as_ptr().cast(),
            SysMemPitch: size.0 * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: the description is complete and the pixels hold `size.1` rows of
        // `size.0 * 4` bytes, alive for the call.
        unsafe {
            self.device
                .CreateTexture2D(&desc, Some(&init), Some(&mut texture))
        }
        .map_err(|e| format!("FFmpeg: texture: {e}"))?;
        texture.ok_or_else(|| "FFmpeg: no texture made".into())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let lib = self.lib;
        // SAFETY: each is freed once, by the function that matches how it was made;
        // FFmpeg's free functions take null and set the pointer null.
        unsafe {
            (lib.sws_free_context)(self.scaler);
            (lib.av_frame_free)(&mut self.frame);
            (lib.av_frame_free)(&mut self.other);
            (lib.av_packet_free)(&mut self.packet);
            (lib.avcodec_free_context)(&mut self.codec);
            (lib.avformat_close_input)(&mut self.format);
        }
    }
}
