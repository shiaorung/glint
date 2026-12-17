//! WASAPI capture, shared mode, in the master format (48 kHz stereo float,
//! converted by Windows): a process and everything it started (process loopback,
//! Windows 10 2004+), or an input device such as a microphone.
//!
//! Each packet carries the performance-counter time Windows recorded for its first
//! frame; it is moved onto the service clock by measuring its age when read, so no
//! clock but the service's ever leaves this module.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use glint_core::audio::{CHANNELS, RATE};
use glint_core::clock::{Clock, Timestamp};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, S_OK, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    ActivateAudioInterfaceAsync, AudioSessionStateExpired, DEVICE_STATE_ACTIVE,
    IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
    IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
    IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, eCapture, eConsole, eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HSTRING, Interface, Ref, implement};

use crate::{AudioError, AudioSource, Block};

/// Device buffer asked for: room for a few periods, so a busy system loses nothing.
const BUFFER_100NS: i64 = 1_000_000; // 100 ms

/// One capture stream.
pub struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: HANDLE,
    clock: Arc<dyn Clock>,
    qpc_frequency: i64,
    name: String,
}

// SAFETY: the COM objects are created on the MTA of the thread that builds the
// capture, which is also the only thread that uses them (the track's thread).
unsafe impl Send for Capture {}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: stops the stream and closes the event this struct created, once.
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.event);
        }
    }
}

fn fail(what: &str, e: &windows::core::Error) -> AudioError {
    if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
        AudioError::Closed
    } else {
        AudioError::Failed(format!("{what}: {e}"))
    }
}

/// The master format, as WASAPI wants it described.
fn master_format() -> WAVEFORMATEX {
    let channels = CHANNELS as u16;
    let block = channels * 4;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: channels,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * u32::from(block),
        nBlockAlign: block,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

impl Capture {
    /// Captures process `pid` and every process it started.
    pub fn process_tree(pid: u32, clock: Arc<dyn Clock>) -> Result<Self, AudioError> {
        init_com();
        let client = activate_process_loopback(pid)?;
        Self::start(
            client,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            clock,
            format!("process {pid} and its children"),
        )
    }

    /// Captures the input device `id`, or the Windows default input when empty.
    pub fn input(id: &str, clock: Arc<dyn Clock>) -> Result<Self, AudioError> {
        init_com();
        // SAFETY: standard MMDevice activation on this thread's MTA; every out value
        // is owned by the returned interfaces.
        let (client, name) = unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| fail("device list", &e))?;
            let device = if id.trim().is_empty() {
                devices.GetDefaultAudioEndpoint(eCapture, eConsole)
            } else {
                devices.GetDevice(&HSTRING::from(id))
            }
            .map_err(|e| fail("input device", &e))?;
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
                .map(|value| value.to_string())
                .unwrap_or_default();
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| fail("activate", &e))?;
            (client, name)
        };
        let name = if name.is_empty() {
            "microphone".into()
        } else {
            name
        };
        Self::start(client, 0, clock, name)
    }

    fn start(
        client: IAudioClient,
        extra: u32,
        clock: Arc<dyn Clock>,
        name: String,
    ) -> Result<Self, AudioError> {
        let format = master_format();
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
            | extra;
        // SAFETY: the format struct outlives Initialize; the event is owned by the
        // returned Capture and closed in Drop; the frequency is a plain query.
        unsafe {
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    BUFFER_100NS,
                    0,
                    &format,
                    None,
                )
                .map_err(|e| fail("initialize", &e))?;
            let event = CreateEventW(None, false, false, None).map_err(|e| fail("event", &e))?;
            client
                .SetEventHandle(event)
                .map_err(|e| fail("event handle", &e))?;
            let capture: IAudioCaptureClient = client
                .GetService()
                .map_err(|e| fail("capture client", &e))?;
            client.Start().map_err(|e| fail("start", &e))?;
            let mut qpc_frequency = 0i64;
            let _ = QueryPerformanceFrequency(&mut qpc_frequency);
            Ok(Self {
                client,
                capture,
                event,
                clock,
                qpc_frequency: qpc_frequency.max(1),
                name,
            })
        }
    }

    /// The performance counter now, in 100 ns units (the unit WASAPI stamps in).
    fn qpc_now(&self) -> i64 {
        let mut counter = 0i64;
        // SAFETY: a plain query into a local.
        let _ = unsafe { QueryPerformanceCounter(&mut counter) };
        i64::try_from(i128::from(counter) * 10_000_000 / i128::from(self.qpc_frequency))
            .unwrap_or(i64::MAX)
    }
}

impl AudioSource for Capture {
    fn describe(&self) -> String {
        self.name.clone()
    }

    fn read(&mut self, wait: Duration) -> Result<Vec<Block>, AudioError> {
        let ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: waits on the event this struct owns.
        let signalled = unsafe { WaitForSingleObject(self.event, ms) } == WAIT_OBJECT_0;
        if !signalled && !wait.is_zero() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        loop {
            // SAFETY: GetBuffer hands out a pointer valid until ReleaseBuffer, read
            // within that window for exactly `frames` frames of the master format.
            let block = unsafe {
                let available = self
                    .capture
                    .GetNextPacketSize()
                    .map_err(|e| fail("packet size", &e))?;
                if available == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let (mut frames, mut flags, mut qpc) = (0u32, 0u32, 0u64);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))
                    .map_err(|e| fail("read", &e))?;
                // Age of the first frame, measured against the service clock now.
                let now = self.clock.now();
                let qpc_now = self.qpc_now();
                let samples = frames as usize * CHANNELS;
                let pcm = if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    vec![0.0; samples]
                } else {
                    std::slice::from_raw_parts(data.cast::<f32>(), samples).to_vec()
                };
                let _ = self.capture.ReleaseBuffer(frames);
                let age_100ns = if qpc == 0 {
                    // No stamp: the packet just completed, so its first frame is one
                    // packet old.
                    i64::from(frames) * 10_000_000 / i64::from(RATE)
                } else {
                    (qpc_now - i64::try_from(qpc).unwrap_or(qpc_now)).max(0)
                };
                let age = Duration::from_nanos(u64::try_from(age_100ns).unwrap_or(0) * 100);
                Block {
                    time: Timestamp::from_nanos(
                        now.as_nanos()
                            .saturating_sub(u64::try_from(age.as_nanos()).unwrap_or(0)),
                    ),
                    samples: pcm,
                }
            };
            out.push(block);
        }
        Ok(out)
    }
}

/// The processes with sound open on any active output device, each once: apps that
/// can be recorded on a track of their own. Never the system sounds. A
/// session counts while it is open, playing or not, so an app in a call is listed
/// in a quiet moment too.
pub fn sounding() -> Vec<u32> {
    init_com();
    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: standard MMDevice and session enumeration on this thread's MTA; every
    // interface is owned and released when dropped.
    unsafe {
        let Ok(devices) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return pids;
        };
        let Ok(outputs) = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return pids;
        };
        for i in 0..outputs.GetCount().unwrap_or(0) {
            let Ok(manager) = outputs
                .Item(i)
                .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
            else {
                continue;
            };
            let Ok(sessions) = manager.GetSessionEnumerator() else {
                continue;
            };
            for j in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(session) = sessions
                    .GetSession(j)
                    .and_then(|s| s.cast::<IAudioSessionControl2>())
                else {
                    continue;
                };
                // S_OK means it is the system sounds.
                if session.IsSystemSoundsSession() == S_OK {
                    continue;
                }
                if session
                    .GetState()
                    .is_ok_and(|s| s == AudioSessionStateExpired)
                {
                    continue;
                }
                match session.GetProcessId() {
                    Ok(pid) if pid != 0 && !pids.contains(&pid) => pids.push(pid),
                    _ => {}
                }
            }
        }
    }
    pids
}

fn init_com() {
    // SAFETY: joins this thread to the MTA; already joined is fine.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

/// Hears when an asynchronous activation finishes.
#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(
        &self,
        _operation: Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// An audio client for process loopback on `pid`'s tree.
fn activate_process_loopback(pid: u32) -> Result<IAudioClient, AudioError> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // Never dropped: PROPVARIANT clears itself on drop, which frees a blob's data,
    // and this blob points at `params` on the stack.
    let variant = ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB {
                        cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                        pBlobData: (&raw mut params).cast(),
                    },
                },
            }),
        },
    });
    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Activated(tx).into();
    // SAFETY: `params` and `variant` outlive the call and the wait for completion
    // below. The variant only points at `params`, owns nothing and is never dropped
    // (see above), so nothing frees stack memory. The result is checked before use.
    unsafe {
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&raw const *variant),
            &handler,
        )
        .map_err(|e| fail("process loopback", &e))?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| AudioError::Failed("process loopback did not activate".into()))?;
        let mut result = windows::core::HRESULT(0);
        let mut unknown = None;
        operation
            .GetActivateResult(&mut result, &mut unknown)
            .map_err(|e| fail("activation result", &e))?;
        result.ok().map_err(|e| fail("process loopback", &e))?;
        unknown
            .ok_or_else(|| AudioError::Failed("process loopback gave no client".into()))?
            .cast()
            .map_err(|e| fail("audio client", &e))
    }
}
