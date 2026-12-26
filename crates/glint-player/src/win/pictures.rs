//! A clip's pictures, opened on a thread of their own: a device, the file and its first
//! picture take 60 to 300 ms, and seconds where FFmpeg's libraries load first or the
//! disk sleeps. The window goes on meanwhile. Where it is told to be before they are
//! there, they go to when they come.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Weak};
use std::time::Duration;

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};

use super::bridge::Bridge;
use super::video::{Decoder, device_on};

/// The decoder and the device it decodes on.
pub(crate) struct Opened {
    // Field order is drop order: the decoder's thread ends before its device goes.
    pub(crate) decoder: Decoder,
    pub(crate) device: ID3D11Device,
    pub(crate) context: ID3D11DeviceContext,
    /// Their way to the window, until it is taken.
    pub(crate) bridge: Option<Bridge>,
}

// SAFETY: D3D11 objects are free-threaded and the device is multithread-protected; it is
// handed whole from the thread that made it to the window's.
unsafe impl Send for Opened {}

enum State {
    /// On its way; and the place last asked for.
    Opening(Receiver<Result<Box<Opened>, String>>, Duration),
    Ready(Box<Opened>),
    /// They do not play. The clip's sound may.
    Failed,
}

/// A clip's pictures, opening or open.
pub(crate) struct Pictures {
    state: State,
    /// Gone with these: what still opens stops where it can.
    _wanted: Arc<()>,
}

impl Pictures {
    /// Starts opening `path` on the adapter with `luid`, and a way for its pictures to
    /// the `window`, where one is given.
    pub(crate) fn open(path: &Path, luid: LUID, window: Option<wgpu::Device>) -> Self {
        let (tx, rx) = mpsc::channel();
        let wanted = Arc::new(());
        let still = Arc::downgrade(&wanted);
        let path = path.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("glint-open".into())
            .spawn(move || {
                // Closed meanwhile: the answer, and all it holds, goes here.
                let _ = tx.send(open(&path, luid, window.as_ref(), &still).map(Box::new));
            });
        let state = match spawned {
            Ok(_) => State::Opening(rx, Duration::ZERO),
            Err(error) => {
                tracing::warn!(%error, "the clip's pictures cannot open");
                State::Failed
            }
        };
        Self {
            state,
            _wanted: wanted,
        }
    }

    /// The decoder, once it is there. As it comes it is sent to `now`, or to the place
    /// last asked for where nothing is shown now. True beside it when it just came.
    pub(crate) fn opened(&mut self, now: Option<Duration>) -> Option<(&mut Opened, bool)> {
        let mut came = false;
        if let State::Opening(rx, asked) = &self.state {
            let to = now.unwrap_or(*asked);
            match rx.try_recv() {
                Ok(Ok(mut opened)) => {
                    opened.decoder.seek(to);
                    self.state = State::Ready(opened);
                    came = true;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "the clip cannot play; its picture stays");
                    self.state = State::Failed;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.state = State::Failed,
            }
        }
        match &mut self.state {
            State::Ready(opened) => Some((opened, came)),
            State::Opening(..) | State::Failed => None,
        }
    }

    /// Goes to `to`, at once or as they come.
    pub(crate) fn seek(&mut self, to: Duration) {
        match &mut self.state {
            State::Opening(_, asked) => *asked = to,
            State::Ready(opened) => opened.decoder.seek(to),
            State::Failed => {}
        }
    }

    /// Whether they are there.
    pub(crate) fn ready(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    /// Whether a picture is on its way that only asking again would show.
    pub(crate) fn settling(&self) -> bool {
        match &self.state {
            State::Opening(..) => true,
            State::Ready(opened) => opened.decoder.settling(),
            State::Failed => false,
        }
    }
}

fn open(
    path: &Path,
    luid: LUID,
    window: Option<&wgpu::Device>,
    wanted: &Weak<()>,
) -> Result<Opened, String> {
    let (device, context) = device_on(luid).map_err(|e| e.to_string())?;
    if wanted.strong_count() == 0 {
        return Err("closed before it opened".into());
    }
    let decoder = Decoder::open(path, &device)?;
    // Without one the window makes its own as the first picture comes.
    let bridge = window
        .filter(|_| wanted.strong_count() > 0)
        .and_then(|w| Bridge::new(&device, &context, w, decoder.size()).ok());
    Ok(Opened {
        decoder,
        device,
        context,
        bridge,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use glint_core::media::Color;
    use glint_editor::soft::{Synthetic, synthetic_clip};

    use super::*;
    use crate::win::video::software;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// A four-second clip, a keyframe a second.
    fn clip(name: &str) -> PathBuf {
        clip_of(name, 240)
    }

    /// A clip of so many frames, 60 a second, a keyframe a second.
    fn clip_of(name: &str, frames: u32) -> PathBuf {
        let path = std::env::temp_dir().join(format!("glint-{name}-{}.mp4", std::process::id()));
        let bytes = synthetic_clip(Synthetic {
            frames,
            fps: 60,
            gop: 60,
            size: (256, 144),
            tracks: 0,
            color: Color::default(),
        });
        std::fs::write(&path, bytes).expect("written");
        path
    }

    /// Draws until nothing is on its way: the times of the pictures taken at `at`.
    fn drawn(pictures: &mut Pictures, at: Duration) -> Vec<Duration> {
        let until = Instant::now() + Duration::from_secs(20);
        let mut taken = Vec::new();
        while pictures.settling() {
            if let Some((opened, _)) = pictures.opened(Some(at))
                && let Some(frame) = opened.decoder.take(at)
            {
                taken.push(frame.time);
            }
            assert!(Instant::now() < until, "still on its way; {taken:?}");
            std::thread::sleep(MS(1));
        }
        taken
    }

    /// The last picture of [`drawn`].
    fn settled(pictures: &mut Pictures, at: Duration) -> Option<Duration> {
        drawn(pictures, at).pop()
    }

    /// The timeline clicked while a clip opens: it comes up where it was clicked last,
    /// shown or waiting unseen (a dissolve's second decoder), and at no other place
    /// before.
    #[test]
    fn pictures_come_up_at_the_place_last_asked_for() {
        let path = clip("place");
        let near = |a: Option<Duration>, b: Duration| a.is_some_and(|a| a.abs_diff(b) < MS(17));
        let mut shown = Pictures::open(&path, software(), None);
        shown.seek(MS(1_000));
        shown.seek(MS(3_000));
        assert!(shown.settling() && !shown.ready());
        let all = drawn(&mut shown, MS(3_000));
        assert!(!all.is_empty());
        assert!(all.iter().all(|t| near(Some(*t), MS(3_000))), "{all:?}");
        // Unseen: only polled, until its place is taken.
        let mut unseen = Pictures::open(&path, software(), None);
        unseen.seek(MS(1_000));
        unseen.seek(MS(2_000));
        let until = Instant::now() + Duration::from_secs(20);
        while unseen.settling() && Instant::now() < until {
            if let Some((opened, _)) = unseen.opened(None) {
                opened.decoder.poll();
            }
            std::thread::sleep(MS(1));
        }
        let (opened, _) = unseen.opened(None).expect("open");
        let first = opened.decoder.take(MS(2_000)).map(|f| f.time);
        assert!(near(first, MS(2_000)), "{first:?}");
        drop((shown, unseen));
        let _ = std::fs::remove_file(&path);
    }

    /// Sent to its very end or past it, from its middle or having just played out, a
    /// clip shows its last picture, however its length comes out in milliseconds.
    #[test]
    fn a_clip_sent_to_its_end_shows_its_last_picture() {
        for frames in [152, 151, 150, 121] {
            let path = clip_of("end", frames);
            let mut pictures = Pictures::open(&path, software(), None);
            settled(&mut pictures, MS(0));
            let last = Duration::from_secs(1) * (frames - 1) / 60;
            let length = Duration::from_secs(1) * frames / 60;
            for to in [
                length,
                MS(length.as_millis() as u64),
                length + MS(1),
                MS(60_000),
            ] {
                for played_out in [false, true] {
                    let from = if played_out { last } else { MS(500) };
                    pictures.seek(from);
                    settled(&mut pictures, from);
                    if played_out && let Some((opened, _)) = pictures.opened(None) {
                        // Reads on past the last picture.
                        let _ = opened.decoder.take(length);
                        std::thread::sleep(MS(60));
                    }
                    pictures.seek(to);
                    let shown = settled(&mut pictures, to);
                    assert!(
                        shown.is_some_and(|t| t.abs_diff(last) < MS(1)),
                        "{frames} frames, sent to {to:?} ({played_out}): {shown:?}, not {last:?}"
                    );
                }
            }
            drop(pictures);
            let _ = std::fs::remove_file(&path);
        }
    }

    /// Clips opened and closed one after another, faster than any of them opens: the
    /// last one's pictures come, and one that cannot play ends without any.
    #[test]
    fn of_clips_opened_in_a_row_the_last_comes() {
        let path = clip("row");
        let luid = software();
        let mut pictures = Pictures::open(&path, luid, None);
        for _ in 0..5 {
            pictures = Pictures::open(&path, luid, None);
        }
        pictures.seek(MS(1_500));
        let last = settled(&mut pictures, MS(1_500));
        assert!(last.is_some_and(|t| t.abs_diff(MS(1_500)) < MS(17)));
        pictures = Pictures::open(&path.with_extension("gone"), luid, None);
        assert_eq!(settled(&mut pictures, MS(0)), None);
        assert!(!pictures.ready() && pictures.opened(None).is_none());
        drop(pictures);
        let _ = std::fs::remove_file(&path);
    }
}
