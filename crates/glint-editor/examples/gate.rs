//! Dev tool (Windows): exports from a real clip on the GPU
//! and checks each export against the clip. Not shipped.
//!
//! `gate <clip.mp4> <out folder>` reads the clip only (opened read-only) and writes
//! four exports into the folder:
//! - `a-keyframes.mp4`: a cut on keyframes. Every video and audio sample must equal
//!   the clip's byte for byte, nothing re-encoded; timed.
//! - `b-mid-gop.mp4`: a cut between keyframes. Only the frames up to the next
//!   keyframe are re-encoded (all of an AV1 clip's); each exported frame must look
//!   most like the clip's frame it should be (PSNR against it and its neighbours).
//! - `c-tall.mp4`: a 9:16 crop. Re-encoded whole; it must decode frame for frame at
//!   the crop's size, each frame matching the clip's frame cropped.
//! - `d-mix.mp4`: two pieces with a gap and the first track at half volume. The
//!   sound must line up with the clip's to the sample (best lag 0), be silent in
//!   the gap, and be half as loud.
//!
//! - `f-blends.mp4`: a piece at 1.5x, a half-second dissolve into a second piece,
//!   a quarter-second fade to black at the end and a title over the first second.
//!   Each exported frame must look most like the picture the
//!   plan says it should be: its sample's, mixed and titled on the CPU from the
//!   clip's own pictures. It must beat its neighbours' samples, the same frame
//!   unmixed, and the same frame untitled. That needs a clip whose frames differ
//!   (`amf_clip ... moving`).
//!
//! - `g-small-<encoder>.mp4`: the whole clip as the smallest share, 360p at 30 fps and
//!   150 kbit/s, on Glint's pick, Windows' software encoder and an x264 where there is
//!   one. It must last as long as the clip and show each picture when the clip does,
//!   whatever the encoder left out to hold the bitrate, which it says.
//!
//! Then it reads the timeline's filmstrip: a picture per keyframe, fitted
//! to the lane, in time order; timed.

#![allow(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match gate::run() {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => {
            println!("GATE FAILED");
            std::process::ExitCode::from(1)
        }
        Err(error) => {
            println!("error: {error}");
            std::process::ExitCode::from(2)
        }
    }
}

#[cfg(not(windows))]
fn main() {
    println!("the export gate runs on Windows");
}

#[cfg(windows)]
mod gate {
    use std::fs::File as FsFile;
    use std::io::{BufWriter, Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use glint_core::config::EncoderChoice;
    use glint_core::edits::{
        Aspect, Blend, CropKey, EditList, Piece, Title, TrackEdit, Transition,
    };
    use glint_core::media::{Bgra, Codec};
    use glint_editor::plan::Mode;
    use glint_editor::win::WinBackend;
    use glint_editor::{Exported, Plan, Render, Source, export, plan, render};
    use glint_encode::mf_decode::AacDecoder;
    use glint_mux::mp4::{AudioTrack, File, SampleInfo, index};

    const AUDIO_BITRATE: u32 = 192_000;

    struct Clip {
        path: PathBuf,
        file: File,
    }

    fn open(path: &Path) -> Result<Clip, String> {
        let mut f = FsFile::open(path).map_err(|e| e.to_string())?;
        let file = index(&mut f).map_err(|e| e.to_string())?;
        Ok(Clip {
            path: path.to_path_buf(),
            file,
        })
    }

    fn bytes(f: &mut FsFile, s: &SampleInfo) -> Result<Vec<u8>, String> {
        let mut out = vec![0u8; s.size as usize];
        f.seek(SeekFrom::Start(s.offset))
            .and_then(|_| f.read_exact(&mut out))
            .map_err(|e| e.to_string())?;
        Ok(out)
    }

    fn device() -> Result<windows::Win32::Graphics::Direct3D11::ID3D11Device, String> {
        glint_capture::d3d::create_device().map_err(|e| e.to_string())
    }

    fn backend(clip: &Clip) -> Result<WinBackend, String> {
        WinBackend::new(device()?, &clip.path, clip.file.clone(), AUDIO_BITRATE)
            .map_err(|e| e.to_string())
    }

    /// Runs `edits` on `clip` into `out`; returns what was written and the plan.
    fn run_export(
        clip: &Clip,
        edits: &EditList,
        out: &Path,
    ) -> Result<(Exported, Plan, f64), String> {
        let plan = plan(&clip.file, &clip.file.audio, edits).map_err(|e| e.to_string())?;
        let (done, ms) = run_plan(clip, &plan, out, EncoderChoice::Auto)?;
        Ok((done, plan, ms))
    }

    /// Runs `plan` on `clip` into `out` with `choice`'s encoder; returns what was written
    /// and how long.
    fn run_plan(
        clip: &Clip,
        plan: &Plan,
        out: &Path,
        choice: EncoderChoice,
    ) -> Result<(Exported, f64), String> {
        let mut backend = backend(clip)?.choosing(choice);
        let video_data = FsFile::open(&clip.path).map_err(|e| e.to_string())?;
        let audio_data = FsFile::open(&clip.path).map_err(|e| e.to_string())?;
        let target = BufWriter::new(FsFile::create(out).map_err(|e| e.to_string())?);
        let started = Instant::now();
        let (done, w) = export(
            plan,
            Source {
                video: &clip.file,
                video_data,
                audio: &clip.file.audio,
                audio_data,
            },
            &mut backend,
            target,
            &mut |_| true,
        )
        .map_err(|e| e.to_string())?;
        w.into_inner()
            .map_err(|e| e.to_string())?
            .sync_all()
            .map_err(|e| e.to_string())?;
        Ok((done, started.elapsed().as_secs_f64() * 1000.0))
    }

    /// What one exported frame should show: its sample's picture (`None`: black),
    /// mixed toward another's (or black) by a weight.
    #[derive(Clone, Copy)]
    struct Want {
        sample: Option<usize>,
        mix: Option<(Option<usize>, f32)>,
    }

    /// Each frame `plan` puts in the export, as its steps say.
    fn wants(plan: &Plan, clip: &Clip) -> Vec<Want> {
        use glint_editor::plan::Step;
        let mut out = Vec::new();
        for step in &plan.steps {
            match *step {
                Step::Copy { from, to } | Step::Encode { from, to, .. } => {
                    out.extend((from..to).map(|i| Want {
                        sample: Some(i),
                        mix: None,
                    }));
                }
                Step::Black { frames } => out.extend((0..frames).map(|_| Want {
                    sample: None,
                    mix: None,
                })),
                Step::Run { run, frames, mix } => {
                    let shows = |run: glint_editor::plan::Run, k| {
                        run.sample(k, &clip.file.samples, plan.frame_ticks)
                    };
                    for k in 0..u64::from(frames) {
                        out.push(Want {
                            sample: Some(shows(run, k)),
                            mix: mix.map(|m| (m.with.map(|w| shows(w, k)), m.ramp.at(k))),
                        });
                    }
                }
            }
        }
        out
    }

    /// The pictures of `clip` at `samples`, decoded once from the keyframe before
    /// the first.
    fn pictures_at(
        clip: &Clip,
        samples: &std::collections::BTreeSet<usize>,
    ) -> Result<std::collections::BTreeMap<usize, Bgra>, String> {
        let (Some(&first), Some(&last)) = (samples.first(), samples.last()) else {
            return Ok(std::collections::BTreeMap::new());
        };
        let key = clip.file.samples[..=first]
            .iter()
            .rposition(|s| s.sync)
            .unwrap_or(0);
        let mut out = std::collections::BTreeMap::new();
        backend(clip)?
            .read_back(key, last + 1, None, &mut |i, p| {
                if samples.contains(&i) {
                    out.insert(i, p);
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// What [`frames_as_planned`] found: how many frames beat each kind of rival,
    /// and the lowest PSNR to what a frame should be.
    struct Planned {
        neighbours: usize,
        mixed: usize,
        titled: usize,
        low: f64,
    }

    /// Checks every frame of `export` against what `plan` says it should be.
    /// Each must look more like that than like its sample's neighbours (unmixed
    /// frames), the frame unmixed (mixed 20 to 80 percent), or the frame untitled
    /// (a title showing at least half). Returns the frames checked against each
    /// and the lowest PSNR to what each should be, or the first that failed.
    #[expect(
        clippy::too_many_lines,
        reason = "a Windows-only manual gate, changed only mechanically"
    )]
    fn frames_as_planned(
        clip: &Clip,
        export: &Clip,
        plan: &Plan,
    ) -> Result<Result<Planned, String>, String> {
        use glint_editor::soft::{blend, overlay};
        let wants = wants(plan, clip);
        let mut needed = std::collections::BTreeSet::new();
        let last = clip.file.samples.len() - 1;
        for w in &wants {
            if let Some(i) = w.sample {
                needed.extend([i.saturating_sub(1), i, (i + 1).min(last)]);
            }
            if let Some((Some(j), _)) = w.mix {
                needed.insert(j);
            }
        }
        let theirs = pictures_at(clip, &needed)?;
        let ours = pictures(export, 0, wants.len(), None)?;
        if ours.len() != wants.len() {
            return Ok(Err(format!(
                "{} frames decoded, {} planned",
                ours.len(),
                wants.len()
            )));
        }
        let (w, h) = plan.size;
        let black = Bgra {
            width: w,
            height: h,
            data: std::sync::Arc::from(vec![0u8; (w * h * 4) as usize]),
        };
        let picture = |i: Option<usize>| -> Result<&Bgra, String> {
            match i {
                Some(i) => theirs.get(&i).ok_or(format!("sample {i} not decoded")),
                None => Ok(&black),
            }
        };
        let titled = |k: usize, p: &Bgra| -> (Bgra, f32) {
            let over: Vec<glint_editor::export::Over<'_>> = plan
                .titles
                .iter()
                .filter_map(|t| {
                    let (pic, at) = t.picture.as_ref()?;
                    let shown = t.at(k as u64);
                    (shown > 0.0).then_some((pic, *at, shown))
                })
                .collect();
            let most = over.iter().map(|o| o.2).fold(0.0f32, f32::max);
            (overlay(p, &over), most)
        };
        let (mut mixed_n, mut titled_n, mut neighbour_n) = (0, 0, 0);
        let mut low = f64::MAX;
        for (k, (got, want)) in ours.iter().zip(&wants).enumerate() {
            let base = picture(want.sample)?;
            let mixed = match want.mix {
                Some((with, weight)) => {
                    let with = match with {
                        Some(j) => Some(picture(Some(j))?),
                        None => None,
                    };
                    blend(base, with, weight)
                }
                None => base.clone(),
            };
            let (should, shown) = titled(k, &mixed);
            let score = psnr(got, &should);
            low = low.min(score);
            let mut rivals: Vec<(String, Bgra)> = Vec::new();
            match want.mix {
                Some((_, weight)) if (0.2..=0.8).contains(&weight) => {
                    rivals.push(("unmixed".into(), titled(k, base).0));
                    mixed_n += 1;
                }
                Some(_) => {}
                None => {
                    if let Some(i) = want.sample {
                        for j in [i.saturating_sub(1), (i + 1).min(last)] {
                            if j != i {
                                rivals
                                    .push((format!("sample {j}"), titled(k, picture(Some(j))?).0));
                            }
                        }
                        neighbour_n += 1;
                    }
                }
            }
            if shown >= 0.5 {
                rivals.push(("untitled".into(), mixed.clone()));
                titled_n += 1;
            }
            for (what, rival) in rivals {
                let other = psnr(got, &rival);
                if other >= score {
                    return Ok(Err(format!(
                        "export frame {k} looks more like {what} ({other:.1} dB) than planned ({score:.1} dB)"
                    )));
                }
            }
        }
        Ok(Ok(Planned {
            neighbours: neighbour_n,
            mixed: mixed_n,
            titled: titled_n,
            low,
        }))
    }

    fn psnr(a: &Bgra, b: &Bgra) -> f64 {
        let mut sum = 0f64;
        let mut n = 0f64;
        for y in (0..a.height.min(b.height)).step_by(2) {
            for x in (0..a.width.min(b.width)).step_by(2) {
                let (p, q) = (a.pixel(x, y), b.pixel(x, y));
                for c in 0..3 {
                    let d = f64::from(p[c]) - f64::from(q[c]);
                    sum += d * d;
                    n += 1.0;
                }
            }
        }
        let mse = sum / n.max(1.0);
        if mse == 0.0 {
            99.0
        } else {
            10.0 * (255.0 * 255.0 / mse).log10()
        }
    }

    /// Decoded pictures `from..to` of `clip`, cropped.
    fn pictures(
        clip: &Clip,
        from: usize,
        to: usize,
        crop: Option<(u32, u32, u32, u32)>,
    ) -> Result<Vec<Bgra>, String> {
        let key = clip.file.samples[..=from]
            .iter()
            .rposition(|s| s.sync)
            .unwrap_or(0);
        let mut out = Vec::new();
        backend(clip)?
            .read_back(key, to, crop, &mut |i, p| {
                if i >= from {
                    out.push(p);
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// Checks each of `export`'s pictures `0..n` is most like the clip's `first + j`
    /// among its neighbours. Returns the PSNRs against the right frame, or the
    /// first frame that matched another.
    fn frames_match(
        clip: &Clip,
        export: &Clip,
        first: usize,
        n: usize,
        crop: Option<(u32, u32, u32, u32)>,
    ) -> Result<Result<Vec<f64>, String>, String> {
        let ours = pictures(export, 0, n, None)?;
        let lo = first.saturating_sub(2);
        let theirs = pictures(clip, lo, first + n + 2, crop)?;
        let mut scores = Vec::new();
        for (j, picture) in ours.iter().enumerate() {
            let want = first + j;
            // Ties go to the frame it should be: a game often shows the same
            // picture twice, and identical frames score the same.
            let mut best = (
                theirs.get(want - lo).map_or(f64::MIN, |t| psnr(picture, t)),
                want,
            );
            for k in want.saturating_sub(2)..=want + 2 {
                if let Some(t) = theirs.get(k - lo) {
                    let p = psnr(picture, t);
                    if p > best.0 {
                        best = (p, k);
                    }
                }
            }
            if best.1 != want {
                return Ok(Err(format!(
                    "exported frame {j} looks most like clip frame {} ({:.1} dB), not {want}",
                    best.1, best.0
                )));
            }
            scores.push(best.0);
        }
        Ok(Ok(scores))
    }

    /// A track decoded whole, its edit list applied: stereo float from the start.
    fn sound(path: &Path, track: &AudioTrack) -> Result<Vec<f32>, String> {
        let mut f = FsFile::open(path).map_err(|e| e.to_string())?;
        let config = glint_mux::aac::config_from_esds(&track.config).ok_or("no AAC config")?;
        let decoder = AacDecoder::new(&config, track.rate, track.channels)?;
        let packet = 1024 * 10_000_000 / i64::from(track.rate);
        let mut pcm = vec![0f32; track.delay_ms as usize * track.rate as usize / 1000 * 2];
        let mut all = Vec::new();
        for (k, s) in track.samples.iter().enumerate() {
            for (_, block) in decoder
                .decode(&bytes(&mut f, s)?, k as i64 * packet, packet)
                .map_err(|e| e.to_string())?
            {
                all.extend(block);
            }
        }
        pcm.extend(all.into_iter().skip(track.skip as usize * 2));
        Ok(pcm)
    }

    /// The lag (frames) within ±`reach` at which `b[at..]` best matches
    /// `a[at + lag..] * gain`, and the error left (RMS).
    fn best_lag(a: &[f32], b: &[f32], at: usize, len: usize, reach: i64, gain: f32) -> (i64, f32) {
        let mut best = (0i64, f32::MAX);
        for lag in -reach..=reach {
            let mut e = 0f32;
            for i in 0..len {
                let ai = (at as i64 + i as i64 + lag) as usize * 2;
                let bi = (at + i) * 2;
                if ai + 1 >= a.len() || bi + 1 >= b.len() {
                    e = f32::MAX;
                    break;
                }
                let d = b[bi] - a[ai] * gain;
                e += d * d;
            }
            if e < best.1 {
                best = (lag, e);
            }
        }
        (best.0, (best.1 / len as f32).sqrt())
    }

    fn rms(a: &[f32], from: usize, len: usize) -> f32 {
        let s: f32 = a[from * 2..(from + len) * 2].iter().map(|v| v * v).sum();
        (s / (len * 2) as f32).sqrt()
    }

    fn pieces_us(file: &File, list: &[(u64, usize, usize)]) -> Vec<Piece> {
        let ts = u64::from(file.track.timescale);
        // Sample `i`'s time; the clip's end for one past the last.
        let at = |i: usize| {
            let t = file.samples.get(i).map_or_else(
                || {
                    file.samples
                        .last()
                        .map_or(0, |s| s.time + u64::from(s.duration))
                },
                |s| s.time,
            );
            t * 1_000_000 / ts
        };
        list.iter()
            .map(|&(gap_us, from, to)| Piece {
                gap_us,
                from_us: at(from),
                to_us: at(to),
                ..Default::default()
            })
            .collect()
    }

    /// G: the whole clip as the smallest share, on `choice`'s encoder.
    fn smallest_share(
        clip: &Clip,
        out: &Path,
        choice: EncoderChoice,
        ok: &mut bool,
    ) -> Result<(), String> {
        const SHORT: u32 = 360;
        const FPS: u32 = 30;
        let f = &clip.file;
        let whole = edits(f, &[(0, 0, f.samples.len())]);
        let base = plan(f, &f.audio, &whole).map_err(|e| e.to_string())?;
        let ((w, h), short) = (base.size, base.size.0.min(base.size.1));
        let small = Render {
            codec: Codec::H264,
            bitrate: 150_000,
            size: ((w * SHORT / short) & !1, (h * SHORT / short) & !1),
            every: base.settings.fps.div_ceil(FPS),
        };
        let plan = render(f, &f.audio, &whole, &[], &small).map_err(|e| e.to_string())?;
        println!("g: {choice:?} at {:?} and 150 kbit/s", small.size);
        let path = out.join(format!("g-small-{choice:?}.mp4"));
        let (done, ms) = run_plan(clip, &plan, &path, choice)?;
        println!(
            "  {} of {} frames, {} left out, {} bytes, {ms:.0} ms",
            done.frames,
            plan.frames,
            plan.frames - done.frames,
            done.bytes,
        );
        let back = open(&path)?;
        let us = |ticks: u64, file: &File| ticks * 1_000_000 / u64::from(file.track.timescale);
        let last = back.file.samples.last().ok_or("no pictures")?;
        let end = us(last.time + u64::from(last.duration), &back.file);
        let off = end.abs_diff(plan.duration_us);
        println!("  ends {off} us from the clip's end");
        check(ok, off <= 1000, "as long as the clip");
        let starts: Vec<u64> = f.samples.iter().map(|s| us(s.time, f)).collect();
        let kept = |s: &SampleInfo| {
            let at = us(s.time, &back.file);
            let near = starts.partition_point(|t| t + 500 < at);
            starts.get(near).is_some_and(|t| t.abs_diff(at) <= 500)
        };
        let all = back.file.samples.iter().all(kept);
        check(ok, all, "each picture starts with one of the clip's");
        Ok(())
    }

    fn edits(file: &File, list: &[(u64, usize, usize)]) -> EditList {
        let mut e = EditList::new("clip.mp4", 0, file.audio.len());
        e.pieces = pieces_us(file, list);
        e
    }

    fn check(ok: &mut bool, pass: bool, what: &str) {
        println!("  {} {what}", if pass { "ok  " } else { "FAIL" });
        *ok &= pass;
    }

    #[expect(
        clippy::too_many_lines,
        reason = "a Windows-only manual gate, changed only mechanically"
    )]
    pub(super) fn run() -> Result<bool, String> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let (Some(path), Some(out)) = (args.first(), args.get(1)) else {
            return Err("usage: gate <clip.mp4> <out folder>".into());
        };
        let out = PathBuf::from(out);
        let clip = open(Path::new(path))?;
        let f = &clip.file;
        let keys: Vec<usize> = (0..f.samples.len())
            .filter(|&i| f.samples[i].sync)
            .collect();
        let gop = keys.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(1);
        println!(
            "clip: {}x{} {} at {} ticks/frame, {} frames, keyframe every {gop}, {} audio track(s)",
            f.track.width,
            f.track.height,
            String::from_utf8_lossy(&f.track.sample_entry),
            f.samples.first().map_or(0, |s| s.duration),
            f.samples.len(),
            f.audio.len()
        );
        if keys.len() < 5 {
            return Err("the clip needs at least five keyframes".into());
        }
        let (k1, k2) = (keys[keys.len() / 4], keys[keys.len() * 3 / 4]);
        let mut ok = true;
        let mut src = FsFile::open(&clip.path).map_err(|e| e.to_string())?;

        // A: keyframes.
        println!("a: keyframe cut, samples {k1}..{k2}");
        let a = out.join("a-keyframes.mp4");
        let (done, plan, ms) = run_export(&clip, &edits(f, &[(0, k1, k2)]), &a)?;
        println!(
            "  {} frames, {} re-encoded, {:.0} ms, {} bytes",
            done.frames, done.encoded, ms, done.bytes
        );
        check(
            &mut ok,
            plan.mode == Mode::Passthrough && done.encoded == 0,
            "passthrough, nothing re-encoded",
        );
        let back = open(&a)?;
        let mut exp = FsFile::open(&a).map_err(|e| e.to_string())?;
        let mut same = back.file.samples.len() == k2 - k1;
        for (o, s) in back.file.samples.iter().zip(&f.samples[k1..k2]) {
            same &= bytes(&mut exp, o)? == bytes(&mut src, s)?;
        }
        check(&mut ok, same, "every video sample byte for byte");
        for (n, (t, st)) in back.file.audio.iter().zip(&f.audio).enumerate() {
            let copy = plan.audio[n].copy.ok_or("audio not copied")?;
            let mut same = t.samples.len() == copy.to - copy.from;
            for (o, s) in t.samples.iter().zip(&st.samples[copy.from..copy.to]) {
                same &= bytes(&mut exp, o)? == bytes(&mut src, s)?;
            }
            check(
                &mut ok,
                same,
                &format!("audio track {} packet for packet", n + 1),
            );
        }
        check(&mut ok, ms < 1000.0, "under a second");

        // An AV1 clip's pictures are copied all or none.
        let whole = f.track.codec == glint_core::media::Codec::Av1;
        let (partly, partly_says) = if whole {
            (Mode::Full, "encoded whole")
        } else {
            (Mode::Smart, "smart render")
        };

        // B: between keyframes.
        let (from, to) = (k1 + 7, k2 + 11);
        println!("b: mid-GOP cut, samples {from}..{to}");
        let b = out.join("b-mid-gop.mp4");
        let (done, plan, ms) = run_export(&clip, &edits(f, &[(0, from, to)]), &b)?;
        let next_key = keys[keys.partition_point(|&k| k <= from)];
        println!(
            "  {} frames, {} re-encoded, {:.0} ms, entry {}",
            done.frames,
            done.encoded,
            ms,
            String::from_utf8_lossy(&done.sample_entry)
        );
        check(&mut ok, plan.mode == partly, partly_says);
        let encoded = if whole { to - from } else { next_key - from };
        check(
            &mut ok,
            done.encoded as usize == encoded,
            &format!("only {encoded} frames re-encoded"),
        );
        let back = open(&b)?;
        check(
            &mut ok,
            back.file.samples.len() == to - from,
            "every frame there",
        );
        let mut exp = FsFile::open(&b).map_err(|e| e.to_string())?;
        let mut same = true;
        let copied = next_key - from;
        for (o, s) in back.file.samples[copied..]
            .iter()
            .zip(&f.samples[next_key..to])
        {
            let (o, s) = (bytes(&mut exp, o)?, bytes(&mut src, s)?);
            // In band, a copied keyframe carries the clip's parameter sets first.
            same &= o == s || o.ends_with(&s);
        }
        check(&mut ok, same || whole, "copied samples keep their bytes");
        match frames_match(&clip, &back, from, copied + 3, None)? {
            Ok(scores) => {
                let min = scores[..copied].iter().copied().fold(f64::MAX, f64::min);
                println!("  re-encoded frames: PSNR min {min:.1} dB against the clip");
                check(
                    &mut ok,
                    true,
                    "each frame is the right one (re-encoded edge and first copied)",
                );
            }
            Err(why) => check(&mut ok, false, &why),
        }

        // C: 9:16 crop.
        let (from, to) = (k1 + 7, (k1 + 7 + 120).min(f.samples.len()));
        println!("c: 9:16 crop, samples {from}..{to}");
        let c = out.join("c-tall.mp4");
        let mut e = edits(f, &[(0, from, to)]);
        e.set_crop(Some(CropKey::framed(
            Aspect::Tall,
            (f.track.width, f.track.height),
            1.0,
            (0.5, 0.5),
        )));
        let (done, plan, ms) = run_export(&clip, &e, &c)?;
        let crop = plan.crop.ok_or("no crop")?;
        println!(
            "  {} frames, {} re-encoded, {:.0} ms, crop {crop:?}",
            done.frames, done.encoded, ms
        );
        check(&mut ok, plan.mode == Mode::Full, "full render");
        let back = open(&c)?;
        let (w, h) = (back.file.track.width, back.file.track.height);
        check(
            &mut ok,
            (w, h) == (crop.2, crop.3),
            &format!("{w}x{h}, the crop's size"),
        );
        check(
            &mut ok,
            ((f64::from(w) / f64::from(h)) - 9.0 / 16.0).abs() < 0.01,
            "9:16 within rounding",
        );
        match frames_match(&clip, &back, from, to - from, Some(crop))? {
            Ok(scores) => {
                let min = scores.iter().copied().fold(f64::MAX, f64::min);
                println!("  PSNR min {min:.1} dB against the clip, cropped");
                check(&mut ok, true, "decodes frame for frame, each the right one");
            }
            Err(why) => check(&mut ok, false, &why),
        }

        // D: sound mixed.
        if f.audio.is_empty() {
            println!("d: skipped, the clip has no sound");
        } else {
            // Pieces of up to 1.5 s at 60 fps, as long as the clip allows.
            let len = 90.min(f.samples.len() - (k2 + 3)).min(k2 - k1 - 5);
            if len < 60 {
                return Err("the clip is too short for the mix check".into());
            }
            let p1 = (k1 + 5, k1 + 5 + len);
            let p2 = (k2 + 3, k2 + 3 + len);
            println!("d: two pieces, a 0.5 s gap, track 1 at half volume");
            let d = out.join("d-mix.mp4");
            let mut e = edits(f, &[(0, p1.0, p1.1), (500_000, p2.0, p2.1)]);
            e.set_track(
                0,
                TrackEdit {
                    on: true,
                    volume: 0.5,
                },
            );
            let (done, plan, ms) = run_export(&clip, &e, &d)?;
            println!(
                "  {} frames, {} re-encoded, {:.0} ms",
                done.frames, done.encoded, ms
            );
            check(&mut ok, plan.audio[0].copy.is_none(), "track 1 re-encoded");
            let back = open(&d)?;
            let ours = sound(&d, &back.file.audio[0])?;
            let theirs = sound(&clip.path, &f.audio[0])?;
            let rate = f.audio[0].rate as usize;
            let ts = u64::from(f.track.timescale);
            let start = |i: usize| (f.samples[i].time * rate as u64 / ts) as usize;
            let len1 = start(p1.1) - start(p1.0);
            // Piece 1, a second in: ours[t] = theirs[start(p1) + t] / 2.
            let at = rate / 2;
            let shift = start(p1.0);
            let shifted: Vec<f32> = theirs[shift * 2..].to_vec();
            let (lag, err) = best_lag(&shifted, &ours, at, 4096, 48, 0.5);
            let level = rms(&shifted, at, 4096) * 0.5;
            println!("  piece 1: best lag {lag} samples, error {err:.5} against level {level:.5}");
            check(
                &mut ok,
                lag == 0,
                "piece 1 lines up to the sample, at half volume",
            );
            let gap = rms(&ours, len1 + rate / 10, rate / 4);
            println!("  gap: RMS {gap:.6}");
            check(&mut ok, gap < 1e-3, "silent in the gap");
            let at2 = len1 + rate / 2 + rate / 2;
            let shift2 = start(p2.0) as i64 - (len1 + rate / 2) as i64;
            let shifted: Vec<f32> = theirs[(shift2.max(0) as usize) * 2..].to_vec();
            let (lag, err) = best_lag(&shifted, &ours, at2, 4096, 48, 0.5);
            println!("  piece 2: best lag {lag} samples, error {err:.5}");
            check(&mut ok, lag == 0, "piece 2 lines up to the sample");
            if back.file.audio.len() > 1 {
                check(
                    &mut ok,
                    plan.audio[1].copy.is_none(),
                    "track 2 re-encoded (two pieces)",
                );
            }
        }

        // F: speed, a dissolve, a fade and a title, on the GPU's mixer.
        println!("f: 1.5x, a dissolve, a fade to black and a title");
        let p1 = (k1 + 5, k1 + 5 + 90);
        let p2 = (k2 + 3, (k2 + 3 + 60).min(f.samples.len()));
        let mut e = edits(f, &[(0, p1.0, p1.1), (0, p2.0, p2.1)]);
        e.set_speed(0, 150);
        e.set_into(
            1,
            Transition {
                blend: Blend::Dissolve,
                us: 500_000,
            },
        );
        e.set_out(
            1,
            Transition {
                blend: Blend::Dip,
                us: 250_000,
            },
        );
        e.titles.push(Title {
            words: "GG".into(),
            from_us: 200_000,
            to_us: 1_000_000,
            ..Title::default()
        });
        let mut plan = glint_editor::plan(f, &f.audio, &e).map_err(|e| e.to_string())?;
        // A white block stands for the words: the fonts are the service's.
        let (w, h) = plan.size;
        let block = Bgra {
            width: w / 4,
            height: h / 4,
            data: std::sync::Arc::from(vec![255u8; (w / 4 * h / 4 * 4) as usize]),
        };
        let at = plan.titles[0].place((w, h), (w / 4, h / 4));
        plan.titles[0].picture = Some((block, at));
        let fb = out.join("f-blends.mp4");
        let (done, ms) = run_plan(&clip, &plan, &fb, EncoderChoice::Auto)?;
        println!(
            "  {} frames, {} re-encoded, {:.0} ms",
            done.frames, done.encoded, ms
        );
        // Every frame of it is changed: nothing is left to copy.
        check(&mut ok, plan.mode == Mode::Full, "encoded whole");
        let back = open(&fb)?;
        match frames_as_planned(&clip, &back, &plan)? {
            Ok(Planned {
                neighbours,
                mixed,
                titled,
                low,
            }) => {
                println!(
                    "  {neighbours} frames beat their neighbours, {mixed} beat themselves unmixed, \
                     {titled} beat themselves untitled; PSNR min {low:.1} dB to the plan"
                );
                check(
                    &mut ok,
                    mixed > 0 && titled > 0,
                    "mixed and titled frames checked",
                );
                check(&mut ok, true, "every frame as planned");
            }
            Err(why) => check(&mut ok, false, &why),
        }

        for offer in glint_encode::gpu::offers() {
            smallest_share(&clip, &out, offer.choice, &mut ok)?;
        }

        // E: the timeline's filmstrip, a picture per keyframe.
        println!("e: filmstrip");
        let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
        let t = Instant::now();
        let mut pictures = Vec::new();
        glint_editor::win::filmstrip(
            device,
            &clip.path,
            (384, 96),
            usize::MAX,
            &mut |at, picture, _| {
                pictures.push((at, picture.width, picture.height));
                true
            },
        )
        .map_err(|e| e.to_string())?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!(
            "  {} pictures of {} keyframes, first {:?}, {:.0} ms",
            pictures.len(),
            keys.len(),
            pictures.first(),
            ms
        );
        check(
            &mut ok,
            pictures.len() == keys.len(),
            "a picture for every keyframe",
        );
        check(
            &mut ok,
            pictures.iter().all(|(_, w, h)| *h == 96 && *w <= 384),
            "each fitted to the lane",
        );
        check(
            &mut ok,
            pictures.windows(2).all(|w| w[0].0 < w[1].0),
            "in time order",
        );
        Ok(ok)
    }
}
