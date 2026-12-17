//! Dev tool (Windows): one square export through AMD's encoder, the case that failed
//! at its first frame. Not shipped.
//!
//! `square <folder>` makes a 2 s, 1920 by 1080, 60 fps clip on the processor
//! (`clip.mp4`), then exports its 1:1 crop at 1080 by 1080 on the GPU
//! (`square.mp4`): Media Foundation decodes, and AMF encodes NV12 that Glint
//! converts. Offscreen, about a second of GPU. It checks the file's size and frame
//! count.

#![allow(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match square::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            println!("error: {error}");
            std::process::ExitCode::from(1)
        }
    }
}

#[cfg(not(windows))]
fn main() {
    println!("the square export check runs on Windows");
}

#[cfg(windows)]
mod square {
    use std::fs::File;
    use std::io::BufWriter;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use glint_core::clock::Timestamp;
    use glint_core::config::EncoderChoice;
    use glint_core::edits::{Aspect, CropKey, EditList};
    use glint_core::media::{Bgra, Codec, Color, RateControl};
    use glint_core::ring::{Limits, RingBuffer};
    use glint_editor::win::WinBackend;
    use glint_editor::{Source, export, plan};
    use glint_encode::software::SoftwareH264;
    use glint_encode::{Encoder, Settings};
    use glint_mux::mp4::index;

    const SIZE: (u32, u32) = (1920, 1080);
    const FPS: u32 = 60;
    const FRAMES: u64 = 120;

    /// A grey frame with a white bar at `n`'s place, so frames differ.
    fn frame(n: u64) -> Bgra {
        let (w, h) = (SIZE.0 as usize, SIZE.1 as usize);
        let mut data = vec![96u8; w * h * 4];
        let left = (n as usize * 16) % (w - 64);
        for row in data.chunks_mut(w * 4) {
            row[left * 4..(left + 64) * 4].fill(255);
        }
        Bgra {
            width: SIZE.0,
            height: SIZE.1,
            data: Arc::from(data),
        }
    }

    /// The clip, encoded on the processor by Glint's own H.264 encoder.
    fn make_clip(path: &Path) -> Result<(), String> {
        let mut encoder = SoftwareH264::new(Settings {
            codec: Codec::H264,
            rate_control: RateControl::Cqp,
            bitrate: 0,
            peak: 0,
            depth: None,
            color: Color::default(),
            qp: 0,
            fps: FPS,
            gop_frames: FPS,
            width: SIZE.0,
            height: SIZE.1,
        })
        .map_err(|e| e.to_string())?;
        let mut ring = RingBuffer::new(Limits {
            max_age: Duration::from_secs(60),
            max_bytes: usize::MAX,
        });
        ring.begin(encoder.stream());
        let frame_ns = 1_000_000_000 / u64::from(FPS);
        for n in 0..FRAMES {
            let time = Timestamp::from_nanos(n * frame_ns);
            encoder
                .encode(&frame(n), time, n % u64::from(FPS) == 0)
                .map_err(|e| e.to_string())?;
            while let Some(packet) = encoder.receive().map_err(|e| e.to_string())? {
                ring.push(packet);
            }
        }
        for packet in encoder.flush().map_err(|e| e.to_string())? {
            ring.push(packet);
        }
        let snapshot = ring.snapshot(Duration::from_secs(60)).ok_or("no packets")?;
        let file = File::create(path).map_err(|e| e.to_string())?;
        let (_, file) = glint_mux::write_clip(&snapshot, &[], file).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())
    }

    pub(super) fn run() -> Result<(), String> {
        let folder = PathBuf::from(std::env::args().nth(1).ok_or("usage: square <folder>")?);
        let clip = folder.join("clip.mp4");
        make_clip(&clip)?;
        let file =
            index(&mut File::open(&clip).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let duration_us = FRAMES * 1_000_000 / u64::from(FPS);
        let mut edits = EditList::new("clip.mp4", duration_us, 0);
        edits.set_crop(Some(CropKey::framed(Aspect::Square, SIZE, 1.0, (0.5, 0.5))));
        let plan = plan(&file, &file.audio, &edits).map_err(|e| e.to_string())?;
        let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
        // What AMF is fed at the settings of an export that failed (2026-12-11):
        // NV12 means the export below goes through Glint's conversion.
        let amf = glint_encode::amf::AmfEncoder::new(
            &device,
            Settings {
                codec: Codec::H264,
                rate_control: RateControl::Cbr,
                bitrate: 4_969_000,
                peak: 4_969_000,
                depth: None,
                color: Color::default(),
                qp: 0,
                fps: FPS,
                gop_frames: FPS,
                width: 1080,
                height: 1080,
            },
        )
        .map_err(|e| e.to_string())?;
        println!("{} fed {:?}", amf.backend(), amf.input());
        drop(amf);
        let mut backend = WinBackend::new(device, &clip, file.clone(), 0)
            .map_err(|e| e.to_string())?
            .choosing(EncoderChoice::Amd);
        let out = folder.join("square.mp4");
        let target = BufWriter::new(File::create(&out).map_err(|e| e.to_string())?);
        let started = Instant::now();
        let (done, written) = export(
            &plan,
            Source {
                video: &file,
                video_data: File::open(&clip).map_err(|e| e.to_string())?,
                audio: &file.audio,
                audio_data: File::open(&clip).map_err(|e| e.to_string())?,
            },
            &mut backend,
            target,
            &mut |_| true,
        )
        .map_err(|e| e.to_string())?;
        written
            .into_inner()
            .map_err(|e| e.to_string())?
            .sync_all()
            .map_err(|e| e.to_string())?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let back =
            index(&mut File::open(&out).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let (w, h) = (back.track.width, back.track.height);
        println!(
            "square.mp4: {w}x{h}, {} frames, {} re-encoded, {ms:.0} ms",
            back.samples.len(),
            done.encoded
        );
        if (w, h) != (1080, 1080) || back.samples.len() as u64 != FRAMES {
            return Err("not 120 frames at 1080 by 1080".into());
        }
        println!("ok");
        Ok(())
    }
}
