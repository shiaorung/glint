//! Playback on Windows: Media Foundation decodes the video on the
//! GPU and a shared texture hands each frame to wgpu; the audio tracks decode to
//! float and mix into WASAPI. The engine follows the app's [`crate::Transport`]:
//! the app says where playback is, the engine shows and sounds that.
//!
//! - **Video** is decoded a few frames ahead on its own thread and dropped at every
//!   seek. Each frame drawn is the newest decoded at or before the position.
//! - **Sound** plays at 1× only; it restarts at the position on every play or seek.
//!   While it plays, the picture is held back by the sound's own latency, so the
//!   two meet at the ear and the eye.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

mod audio;
mod bridge;
mod video;

pub use audio::probe_pitch;

use std::path::Path;
use std::time::Duration;

use glint_ui::gpu::{Gpu, Renderer};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};

use bridge::Bridge;
use video::Decoder;

/// A position change this small is a frame advancing, not a seek.
const NOT_A_SEEK: Duration = Duration::from_millis(60);

/// An open clip.
pub struct Engine {
    // Field order is drop order: the threads end before Media Foundation does.
    video: Decoder,
    sound: audio::Sound,
    bridge: Option<Bridge>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    key: u64,
    audible: bool,
    /// Each track's gain as set, and how far a transition has faded them all.
    gains: Vec<f32>,
    fade: f32,
    shown: Option<Duration>,
    /// The media time of the frame last handed to wgpu since the last seek.
    handed: Option<Duration>,
    _mf: MediaFoundation,
}

/// Media Foundation, started for as long as an engine lives.
struct MediaFoundation;

impl MediaFoundation {
    fn start() -> Result<Self, String> {
        // SAFETY: reference-counted process-wide start, balanced in Drop.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| e.to_string())?;
        Ok(Self)
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        // SAFETY: balances the MFStartup above, after the engine's threads ended.
        let _ = unsafe { MFShutdown() };
    }
}

impl Engine {
    /// Opens `path` for playback on `gpu`'s adapter; frames show as pictures with
    /// `key`. `gains` are the tracks' to start with.
    pub fn open(path: &Path, gpu: &Gpu, key: u64, gains: Vec<f32>) -> Result<Self, String> {
        Self::open_with_pictures(path, path, gpu, key, gains)
    }

    /// Like [`Engine::open`], with the pictures from `pictures` (a clip's webcam
    /// file) and the sound from `path`. Both are only read.
    pub fn open_with_pictures(
        path: &Path,
        pictures: &Path,
        gpu: &Gpu,
        key: u64,
        gains: Vec<f32>,
    ) -> Result<Self, String> {
        let mf = MediaFoundation::start()?;
        let luid = bridge::adapter_luid(gpu).ok_or("wgpu is not on Direct3D 12")?;
        let (device, context) = video::device_on(luid).map_err(|e| e.to_string())?;
        let video = Decoder::open(pictures, &device)?;
        let sound = audio::Sound::open(path, gains.clone());
        tracing::info!(path = %path.display(), pictures = %pictures.display(), "player open");
        Ok(Self {
            video,
            sound,
            bridge: None,
            device,
            context,
            key,
            audible: false,
            gains,
            fade: 1.0,
            shown: None,
            handed: None,
            _mf: mf,
        })
    }

    /// Playback is at `position`, playing or not, at `speed`, of which `tape` is
    /// played as tape (the pitch moving with it) and the rest with the pitch kept.
    pub fn sync(&mut self, position: Duration, playing: bool, speed: f32, tape: f32) {
        let moved = self
            .shown
            .is_none_or(|shown| position.abs_diff(shown) > NOT_A_SEEK);
        if moved || !playing {
            self.video.seek(position);
            self.shown = Some(position);
            self.handed = None;
        }
        self.audible = playing && speed > 0.0;
        if self.audible {
            let tape = f64::from(if tape > 0.0 { tape } else { 1.0 });
            self.sound.play(position, tape, f64::from(speed) / tape);
        } else {
            self.sound.stop();
        }
    }

    /// The media time of the frame last handed to wgpu since the last seek.
    pub fn handed(&self) -> Option<Duration> {
        self.handed
    }

    /// Each track's gain, in file order.
    pub fn gains(&mut self, gains: Vec<f32>) {
        self.gains = gains;
        self.send_gains();
    }

    /// Every track's gain scaled by `fade`, 0 to 1: a dip or a dissolve fading
    /// this decoder's sound.
    pub fn fade(&mut self, fade: f32) {
        let fade = fade.clamp(0.0, 1.0);
        if fade != self.fade {
            self.fade = fade;
            self.send_gains();
        }
    }

    fn send_gains(&self) {
        self.sound
            .gains(self.gains.iter().map(|g| g * self.fade).collect());
    }

    /// Still and silent, the picture left where it is.
    pub fn pause(&mut self) {
        self.audible = false;
        self.sound.stop();
    }

    /// Hands the frame for `position` to `renderer` when a new one is decoded, and
    /// keeps the one shown handed on every call: the renderer releases a picture it
    /// has not drawn for a while (another tab), and a paused clip decodes nothing new
    /// to hand again, so coming back would find an empty frame. Returns
    /// its key and size once there is one to show.
    pub fn frame(
        &mut self,
        gpu: &Gpu,
        renderer: &mut Renderer,
        position: Duration,
    ) -> Option<(u64, u32, u32)> {
        let at = if self.audible {
            position.saturating_sub(self.sound.latency())
        } else {
            position
        };
        if let Some(frame) = self.video.take(at) {
            self.shown = Some(frame.time);
            let size = texture_size(&frame.texture);
            if self.bridge.as_ref().is_none_or(|b| b.size != size) {
                match Bridge::new(&self.device, &self.context, gpu, size.0, size.1) {
                    Ok(bridge) => self.bridge = Some(bridge),
                    Err(error) => {
                        tracing::warn!(%error, "video frames cannot reach the window");
                        return None;
                    }
                }
                self.key += 1;
            }
            if let Some(bridge) = self.bridge.as_mut() {
                if let Err(error) = bridge.push(&self.context, &frame.texture, frame.index, gpu) {
                    tracing::warn!(%error, "video frame");
                    return None;
                }
                self.handed = Some(frame.time);
            }
        }
        let bridge = self.bridge.as_ref()?;
        renderer.show_texture(gpu, self.key, &bridge.texture);
        Some((self.key, bridge.size.0, bridge.size.1))
    }
}

fn texture_size(texture: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D) -> (u32, u32) {
    let mut desc = Default::default();
    // SAFETY: fills a plain description of our own texture.
    unsafe { texture.GetDesc(&mut desc) };
    (desc.Width, desc.Height)
}
