//! Motion-sheet goldens. Every named motion is filmed and
//! compared with `design/motion-sheets/<name>.{json,png}`. An unintended motion change
//! fails here; an intended one is accepted with `cargo xtask motion-sheet <name>`,
//! reviewed by looking at the sheet, and committed.

use std::path::PathBuf;

use glint_core::tokens::Tokens;
use glint_ui::motions;
use glint_ui::sheet;
use tiny_skia::Pixmap;

/// Largest per-channel difference tolerated, for float differences between CPUs.
const CHANNEL_TOLERANCE: u8 = 2;
/// Share of pixels allowed to exceed the tolerance.
const PIXEL_SHARE: f64 = 0.001;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../design/motion-sheets")
}

#[test]
fn every_motion_matches_its_golden() {
    let tokens = Tokens::builtin();
    let mut failures = Vec::new();
    for motion in motions::all() {
        let name = motion.name();
        let fresh =
            sheet::render(motion.as_ref(), &tokens).unwrap_or_else(|e| panic!("{name}: {e}"));
        let json_path = golden_dir().join(format!("{name}.json"));
        let png_path = golden_dir().join(format!("{name}.png"));

        match std::fs::read_to_string(&json_path) {
            Ok(golden) if golden.replace("\r\n", "\n") == fresh.json => {}
            Ok(_) => failures.push(format!("{name}: numbers changed ({})", json_path.display())),
            Err(_) => failures.push(format!("{name}: missing {}", json_path.display())),
        }
        match std::fs::read(&png_path)
            .ok()
            .and_then(|bytes| Pixmap::decode_png(&bytes).ok())
        {
            Some(golden) => {
                let current =
                    Pixmap::decode_png(&fresh.png).unwrap_or_else(|e| panic!("{name}: {e}"));
                if golden.width() != current.width() || golden.height() != current.height() {
                    failures.push(format!("{name}: sheet size changed"));
                } else {
                    let over = golden
                        .data()
                        .chunks(4)
                        .zip(current.data().chunks(4))
                        .filter(|(a, b)| {
                            a.iter()
                                .zip(b.iter())
                                .any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE)
                        })
                        .count();
                    let share = over as f64 / f64::from(golden.width() * golden.height());
                    if share > PIXEL_SHARE {
                        failures.push(format!("{name}: {:.2}% of pixels changed", share * 100.0));
                    }
                }
            }
            None => failures.push(format!(
                "{name}: missing or unreadable {}",
                png_path.display()
            )),
        }
    }
    assert!(
        failures.is_empty(),
        "motion sheets differ from their goldens:\n  {}\n\
         If the change is intended: cargo xtask motion-sheet <name>, look at the sheet, commit it.",
        failures.join("\n  ")
    );
}

#[test]
fn no_stale_goldens() {
    let known: Vec<String> = motions::all().iter().map(|m| m.name().to_owned()).collect();
    for entry in std::fs::read_dir(golden_dir()).unwrap() {
        let path = entry.unwrap().path();
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        assert!(
            known.contains(&stem),
            "{} has no motion; delete it",
            path.display()
        );
    }
}
