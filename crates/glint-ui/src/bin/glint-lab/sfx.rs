//! `glint-lab sfx`: render every cue to WAV and print the cue checks.

use std::path::Path;
use std::process::ExitCode;

use glint_core::fsx::atomic_write;
use glint_core::tokens::Tokens;
use glint_ui::sfx::{check_all, render, wav};

pub(crate) fn run(tokens: &Tokens, out: &Path) -> ExitCode {
    if let Err(error) = std::fs::create_dir_all(out) {
        eprintln!("cannot create {}: {error}", out.display());
        return ExitCode::from(1);
    }
    for (name, cue) in &tokens.sfx.cue {
        let path = out.join(format!("{name}.wav"));
        if let Err(error) = atomic_write(&path, &wav::encode(&render(tokens, cue))) {
            eprintln!("cannot write {}: {error}", path.display());
            return ExitCode::from(1);
        }
    }

    let report = check_all(tokens);
    let limits = &tokens.sfx;
    println!(
        "{:<8} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9} {:>6}",
        "cue", "ms", "peak dB", "start dB", "end dB", "dc", "loud", "same"
    );
    for cue in &report.cues {
        println!(
            "{:<8} {:>9.1} {:>9.2} {:>9.1} {:>9.1} {:>9.5} {:>9.2} {:>6}",
            cue.name,
            cue.duration_ms,
            cue.peak_dbfs,
            cue.start_dbfs,
            cue.end_dbfs,
            cue.dc,
            cue.loudness,
            cue.repeatable
        );
    }
    println!(
        "limits: < {} ms, peak <= {} dBFS, edges <= {} dBFS, |dc| <= {}, spread <= {} dB (measured {:.2})",
        limits.max_ms,
        limits.peak_dbfs,
        limits.edge_dbfs,
        limits.dc_max,
        limits.loudness_spread_db,
        report.loudness_spread
    );
    println!("wav: {}", out.display());
    if report.problems.is_empty() {
        println!("sfx-check: PASS (measured only; needs a human listen)");
        ExitCode::SUCCESS
    } else {
        for problem in &report.problems {
            eprintln!("FAIL {problem}");
        }
        ExitCode::from(1)
    }
}
