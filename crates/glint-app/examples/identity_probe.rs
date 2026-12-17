//! Dev probe, read-only: resolves library games on this machine as the app
//! would, and says what decided each name, where the executable was found and how
//! big its icon is. Icons are written as PNGs into the folder given, with the names
//! file the app would keep (there, not in Glint's own data folder). Reads Steam's and
//! Epic's manifests, Windows' Uninstall rows and game list, and executables' version
//! strings and icons; writes nothing else. Not shipped.
//!
//! `cargo run -p glint-app --example identity_probe -- <out folder> <game> <exe> ...`

#![expect(clippy::print_stdout, reason = "a dev tool reporting to its terminal")]

use std::path::PathBuf;
use std::time::Instant;

use glint_app::identify::{Facts, gather, identify, look_up};
use glint_core::identity::Source;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((out, rest)) = args.split_first() else {
        println!("usage: identity_probe <out folder> <game> <exe> [<game> <exe> ...]");
        return;
    };
    let out = PathBuf::from(out);
    let pairs: Vec<(String, String)> = rest
        .chunks(2)
        .map(|p| (p[0].clone(), p.get(1).cloned().unwrap_or_default()))
        .collect();
    let started = Instant::now();
    let facts = gather();
    let count = |s: Source| facts.installs.iter().filter(|i| i.source == s).count();
    println!(
        "gathered in {:.0} ms: {} Steam, {} Epic, {} Uninstall rows; Windows' list {}",
        started.elapsed().as_secs_f64() * 1e3,
        count(Source::Steam),
        count(Source::Epic),
        count(Source::Uninstall),
        facts.listed.len()
    );
    for (game, exe) in &pairs {
        let started = Instant::now();
        let looked = look_up(&facts, game, exe);
        println!(
            "\n{game:?} / {exe:?} -> {:?} by {:?} ({:.0} ms)\n  exe at: {:?}\n  version: {:?}\n  icon: {}",
            looked.resolved.name,
            looked.resolved.evidence,
            started.elapsed().as_secs_f64() * 1e3,
            looked.found.path,
            looked.found.version,
            looked.icon.as_ref().map_or("none".to_owned(), |i| format!(
                "{}x{} from {:?}",
                i.width, i.height, i.from
            )),
        );
    }
    // The app's own path, end to end, kept in the folder given: once looked up,
    // then read back without gathering.
    let kept = out.join("games");
    for round in ["looked up", "read back"] {
        let started = Instant::now();
        let mut lines = Vec::new();
        identify(
            &kept,
            &pairs,
            &mut |i| {
                lines.push(format!(
                    "  {:?} -> {:?} ({:?}), icon {:?}",
                    i.game,
                    i.name,
                    i.evidence,
                    i.icon.as_ref().map(|p| (p.width, p.height))
                ));
            },
            if round == "looked up" {
                gather
            } else {
                no_facts
            },
        );
        println!(
            "\n{round} in {:.0} ms into {}:",
            started.elapsed().as_secs_f64() * 1e3,
            kept.display()
        );
        for line in lines {
            println!("{line}");
        }
    }
}

/// The second round must find everything kept.
fn no_facts() -> Facts {
    Facts::default()
}
