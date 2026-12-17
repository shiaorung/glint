//! `glint-lab sheet <name|all> <dir>`: film named motions into PNG + JSON goldens.

use std::path::Path;
use std::process::ExitCode;

use glint_core::fsx::atomic_write;
use glint_core::tokens::Tokens;
use glint_ui::motions::{self, NamedMotion};
use glint_ui::sheet;

pub(crate) fn run(tokens: &Tokens, which: &str, dir: &Path) -> ExitCode {
    let selected: Vec<Box<dyn NamedMotion>> = if which == "all" {
        motions::all()
    } else if let Some(motion) = motions::find(which) {
        vec![motion]
    } else {
        let names: Vec<_> = motions::all().iter().map(|m| m.name()).collect();
        eprintln!("no motion named {which:?}; known: {}", names.join(", "));
        return ExitCode::from(2);
    };
    if let Err(error) = std::fs::create_dir_all(dir) {
        eprintln!("cannot create {}: {error}", dir.display());
        return ExitCode::from(1);
    }
    let mut failed = false;
    for motion in selected {
        let name = motion.name();
        let sheet = match sheet::render(motion.as_ref(), tokens) {
            Ok(sheet) => sheet,
            Err(error) => {
                eprintln!("{name}: {error}");
                failed = true;
                continue;
            }
        };
        for (ext, bytes) in [
            ("png", sheet.png.as_slice()),
            ("json", sheet.json.as_bytes()),
        ] {
            let path = dir.join(format!("{name}.{ext}"));
            if let Err(error) = atomic_write(&path, bytes) {
                eprintln!("cannot write {}: {error}", path.display());
                failed = true;
            }
        }
        let aligned = sheet.worst_cue_offset_ms <= 10.0;
        failed |= !aligned;
        println!(
            "{name:<34} {:>2} frames  {:>7.1} ms  tier {:<8} cue offset {:>5.2} ms {}",
            sheet.times.len(),
            motion.length(tokens).as_secs_f64() * 1000.0,
            format!("{:?}", motion.tier()).to_lowercase(),
            sheet.worst_cue_offset_ms,
            if aligned { "ok" } else { "OVER 10 ms" },
        );
    }
    println!("sheets: {}", dir.display());
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
