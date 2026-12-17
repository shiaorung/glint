//! Dev tool (Windows): which tone each audio track holds, in the order the player
//! plays them, decoding the first second of each with no sound. For checking the
//! player's track order against a file. Not shipped.

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

#[cfg(windows)]
fn main() {
    use windows::Win32::Media::MediaFoundation::{
        MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup,
    };
    let Some(path) = std::env::args().nth(1) else {
        println!("usage: pitch <clip.mp4>");
        return;
    };
    #[expect(
        unsafe_code,
        reason = "one call to start Media Foundation, balanced below"
    )]
    // SAFETY: a reference-counted process-wide start, balanced at the end.
    let started = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.is_ok();
    match glint_player::win::probe_pitch(std::path::Path::new(&path)) {
        Ok(tracks) => {
            for (i, (name, crossings)) in tracks.iter().enumerate() {
                println!("track {i} ({name}): about {} Hz", crossings / 2);
            }
        }
        Err(error) => println!("{error}"),
    }
    if started {
        #[expect(unsafe_code, reason = "balances the start above")]
        // SAFETY: balances the successful MFStartup above.
        let _ = unsafe { MFShutdown() };
    }
}

#[cfg(not(windows))]
fn main() {}
