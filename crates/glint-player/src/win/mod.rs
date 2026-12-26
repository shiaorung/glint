//! Playback on Windows: Media Foundation decodes the video on the
//! GPU and a shared texture hands each frame to wgpu; the audio tracks decode to
//! float and mix into WASAPI. The engine follows the app's [`crate::Transport`]:
//! the app says where playback is, the engine shows and sounds that.
//!
//! - **Opening and closing** happen on threads of their own: the window never waits for
//!   a file, a device or a decoder.
//! - **Video** is decoded a few frames ahead on its own thread and dropped at every
//!   seek. Each frame drawn is the newest decoded at or before the position, one draw
//!   on: it is copied over meanwhile, and the window never waits for it.
//! - **Sound** plays at 1× only; it restarts at the position on every play or seek.
//!   While it plays, the picture is held back by the sound's own latency, so the
//!   two meet at the ear and the eye.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

mod audio;
mod bridge;
mod pictures;
mod video;

pub use audio::probe_pitch;

use std::path::Path;
use std::time::Duration;

use glint_ui::gpu::{Gpu, Renderer};

use bridge::Bridge;
use pictures::Pictures;

/// A position change this small is a frame advancing, not a seek, at up to 1x; faster,
/// a frame advances more of the clip.
const NOT_A_SEEK: Duration = Duration::from_millis(60);

/// Where in the clip the sound heard now is: `position` less what an output this
/// late still holds, at the speed it plays.
fn heard_at(position: Duration, latency: Duration, speed: f32) -> Duration {
    position.saturating_sub(latency.mul_f32(speed.max(0.0)))
}

/// An open clip.
pub struct Engine {
    pictures: Pictures,
    sound: audio::Sound,
    bridge: Option<Bridge>,
    key: u64,
    audible: bool,
    /// How fast the clip runs, as last told.
    speed: f32,
    /// Each track's gain as set, and how far a transition has faded them all.
    gains: Vec<f32>,
    fade: f32,
    shown: Option<Duration>,
    /// The media time of the frame last handed to wgpu since the last seek, and of the
    /// one on its way there.
    handed: Option<Duration>,
    coming: Option<Duration>,
}

/// An engine on its way out.
struct Closing {
    _engine: Engine,
}

// SAFETY: its D3D11, D3D12 and wgpu objects are free-threaded, and it is moved whole, only
// to be dropped.
unsafe impl Send for Closing {}

impl Engine {
    /// Opens `path` for playback on `gpu`'s adapter, without waiting for it; frames show
    /// as pictures with `key`. `gains` are the tracks' to start with.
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
        let luid = bridge::adapter_luid(gpu).ok_or("wgpu is not on Direct3D 12")?;
        tracing::info!(path = %path.display(), pictures = %pictures.display(), "player opens");
        Ok(Self {
            pictures: Pictures::open(pictures, luid, Some(gpu.device.clone())),
            sound: audio::Sound::open(path, gains.clone()),
            bridge: None,
            key,
            audible: false,
            speed: 1.0,
            gains,
            fade: 1.0,
            shown: None,
            handed: None,
            coming: None,
        })
    }

    /// Lets the clip go without waiting for its threads: its decoder ends after the
    /// picture it is reading, its sound once its device answers.
    pub fn close(self) {
        let closing = Closing { _engine: self };
        let _ = std::thread::Builder::new()
            .name("glint-close".into())
            .spawn(move || drop(closing));
    }

    /// Whether its pictures are open.
    pub fn ready(&self) -> bool {
        self.pictures.ready()
    }

    /// Playback is at `position`, playing or not, at `speed`, of which `tape` is
    /// played as tape (the pitch moving with it) and the rest with the pitch kept.
    pub fn sync(&mut self, position: Duration, playing: bool, speed: f32, tape: f32) {
        let (at, near) = (self.seen(position), NOT_A_SEEK.mul_f32(self.speed.max(1.0)));
        let moved = self.shown.is_none_or(|shown| at.abs_diff(shown) > near);
        if moved || !playing {
            self.pictures.seek(position);
            self.shown = Some(position);
            // One still on its way is from before.
            (self.handed, self.coming) = (None, None);
        }
        self.audible = playing && speed > 0.0;
        self.speed = if self.audible { speed } else { 1.0 };
        if self.audible {
            let tape = f64::from(if tape > 0.0 { tape } else { 1.0 });
            self.sound.play(position, tape, f64::from(speed) / tape);
        } else {
            self.sound.stop();
        }
    }

    /// Where the picture is with the app at `position`: held back to the sound heard,
    /// while there is some.
    fn seen(&self, position: Duration) -> Duration {
        if self.audible {
            heard_at(position, self.sound.latency(), self.speed)
        } else {
            position
        }
    }

    /// The media time of the frame last handed to wgpu since the last seek.
    pub fn handed(&self) -> Option<Duration> {
        self.handed
    }

    /// Keeps a seek moving while nothing asks for its pictures (see
    /// `Decoder::poll`).
    pub fn poll(&mut self, gpu: &Gpu) {
        self.arrive(gpu);
        if let Some((video, _)) = self.pictures.opened(None) {
            video.decoder.poll();
        }
    }

    /// Whether a picture is still on its way: the clip opens, it is sought, or it is
    /// copied over. The window draws on until it is not, as nothing else would ask for
    /// it when paused.
    pub fn settling(&self) -> bool {
        self.pictures.settling() || self.bridge.as_ref().is_some_and(|b| !b.free())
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
        self.arrive(gpu);
        if let Err(error) = self.take(gpu, position) {
            tracing::warn!(%error, "video frames cannot reach the window");
        }
        let bridge = self.bridge.as_ref()?;
        let (turn, texture) = bridge.shown()?;
        let key = self.key + turn as u64;
        renderer.show_texture(gpu, key, texture);
        Some((key, bridge.size.0, bridge.size.1))
    }

    /// The frame on its way over, if it came.
    fn arrive(&mut self, gpu: &Gpu) {
        match self.bridge.as_mut().map(|b| b.arrive(gpu)) {
            Some(Ok(true)) => self.handed = self.coming.take().or(self.handed),
            Some(Err(error)) => tracing::warn!(%error, "video frame"),
            Some(Ok(false)) | None => {}
        }
    }

    /// Sends the decoded frame for `position` on its way over, if there is a new one
    /// and the last has arrived.
    fn take(&mut self, gpu: &Gpu, position: Duration) -> windows::core::Result<()> {
        let at = self.seen(position);
        let Some((video, came)) = self.pictures.opened(Some(position)) else {
            return Ok(());
        };
        if came {
            self.shown = Some(position);
        }
        if let Some(bridge) = video.bridge.take() {
            self.key += 2;
            self.bridge = Some(bridge);
        }
        if self.bridge.as_ref().is_some_and(|b| !b.free()) {
            return Ok(());
        }
        let Some(frame) = video.decoder.take(at) else {
            return Ok(());
        };
        self.shown = Some(frame.time);
        let size = texture_size(&frame.texture);
        if self.bridge.as_ref().is_none_or(|b| b.size != size) {
            // Two textures, two keys.
            self.key += 2;
            self.bridge = Some(Bridge::new(
                &video.device,
                &video.context,
                &gpu.device,
                size,
            )?);
        }
        let Some(bridge) = self.bridge.as_mut() else {
            return Ok(());
        };
        bridge.push(&frame.texture, frame.index)?;
        self.coming = Some(frame.time);
        Ok(())
    }
}

fn texture_size(texture: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D) -> (u32, u32) {
    let mut desc = Default::default();
    // SAFETY: fills a plain description of our own texture.
    unsafe { texture.GetDesc(&mut desc) };
    (desc.Width, desc.Height)
}

#[cfg(test)]
mod tests {
    use super::heard_at;
    use std::time::Duration;

    /// The device is late by the clock; the clip runs at the speed it plays. Slowed
    /// to a quarter, 40 ms of the clock are 10 ms of the clip.
    #[test]
    fn the_picture_waits_for_the_sound_at_the_speed_it_plays() {
        let ms = Duration::from_millis;
        assert_eq!(heard_at(ms(2_000), ms(40), 1.0), ms(1_960));
        assert_eq!(heard_at(ms(2_000), ms(40), 0.25), ms(1_990));
        assert_eq!(heard_at(ms(2_000), ms(40), 4.0), ms(1_840));
        assert_eq!(heard_at(ms(20), ms(40), 1.0), ms(0));
    }
}
