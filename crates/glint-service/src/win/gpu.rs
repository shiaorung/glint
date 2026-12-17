//! Reads the `GPU Engine` utilization counters Task Manager shows: for the encoder's
//! load on the System tab, and for game detection, how hard the focused
//! app renders. Opened on the first reading and collected only when
//! asked (once a second while the HUD is on, or while an app filling the screen is
//! unproven); which engines count is decided in [`crate::logic::gpu`].
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::System::Performance::{
    PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::core::w;

use crate::logic::gpu::video_encode_load;

/// `PDH_MORE_DATA`: the buffer size was returned, call again.
const MORE_DATA: u32 = 0x8000_07D2;

/// The load on this process's video encoders, from an open engine query.
pub struct EncoderLoad {
    engines: Engines,
    pid: u32,
}

impl EncoderLoad {
    /// Opens the query and takes the first sample (rates need two).
    pub fn open() -> Option<Self> {
        Some(Self {
            engines: Engines::open()?,
            pid: std::process::id(),
        })
    }

    /// The busiest video encoder's load from this process since the last reading.
    pub fn read(&mut self) -> Option<f32> {
        video_encode_load(self.pid, &self.engines.read()?)
    }
}

/// Every process's engine loads, from an open engine query: how hard the apps
/// being judged render ([`crate::logic::gpu::render_load`] picks one out).
pub struct RenderLoad {
    engines: Engines,
}

impl RenderLoad {
    /// Opens the query and takes the first sample (rates need two).
    pub fn open() -> Option<Self> {
        Some(Self {
            engines: Engines::open()?,
        })
    }

    /// Every engine's utilization since the last reading, by instance name.
    pub fn sample(&mut self) -> Option<Vec<(String, f64)>> {
        self.engines.read()
    }
}

/// An open query on every GPU engine's utilization.
struct Engines {
    query: isize,
    counter: isize,
}

// SAFETY: the handles are plain PDH handles, used from one thread at a time (the
// thread that owns the reader: the control thread for the encoder's, the shell's
// window thread for detection's).
unsafe impl Send for Engines {}

impl Engines {
    /// Opens the query and takes the first sample (rates need two).
    fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: out-parameters for a new query and its counter; the query is closed
        // in Drop, or here if the counter cannot be added.
        unsafe {
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let path = w!("\\GPU Engine(*)\\Utilization Percentage");
            if PdhAddEnglishCounterW(query, path, 0, &mut counter) != 0 {
                let _ = PdhCloseQuery(query);
                return None;
            }
            let _ = PdhCollectQueryData(query);
        }
        Some(Self {
            query: query.0 as isize,
            counter: counter.0 as isize,
        })
    }

    /// Every engine's utilization since the last reading, by instance name.
    fn read(&mut self) -> Option<Vec<(String, f64)>> {
        let query = PDH_HQUERY(self.query as *mut _);
        let counter = PDH_HCOUNTER(self.counter as *mut _);
        let mut size = 0u32;
        let mut count = 0u32;
        // SAFETY: the first call asks for the size; the second fills a buffer of
        // that size, whose items point into the same buffer.
        unsafe {
            if PdhCollectQueryData(query) != 0 {
                return None;
            }
            let status =
                PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            if status != MORE_DATA || size == 0 {
                return None;
            }
            let items = (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
            let mut buffer = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); items];
            let status = PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(buffer.as_mut_ptr()),
            );
            if status != 0 {
                return None;
            }
            let instances: Vec<(String, f64)> = buffer
                .iter()
                .take(count as usize)
                .filter(|item| item.FmtValue.CStatus == PDH_CSTATUS_VALID_DATA)
                .map(|item| {
                    let name = item.szName.to_string().unwrap_or_default();
                    (name, item.FmtValue.Anonymous.doubleValue)
                })
                .collect();
            Some(instances)
        }
    }
}

impl Drop for Engines {
    fn drop(&mut self) {
        // SAFETY: closes the query opened in `open`, once; it frees the counter too.
        unsafe {
            let _ = PdhCloseQuery(PDH_HQUERY(self.query as *mut _));
        }
    }
}
