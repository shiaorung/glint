//! Game identity through the app: a library that names new games asks the
//! shell to resolve them, once each, and what comes back is what the views read.

use glint_app::app::{App, Cmd, Msg, Tab};
use glint_app::identities::Identity;
use glint_app::view::Layout;
use glint_core::clock::Timestamp;
use glint_core::identity::{Evidence, Source};
use glint_core::library::{Entry, Index};
use glint_core::profiles::Profiles;
use glint_core::tokens::Tokens;
use glint_ui::scene::Picture;

const SIZE: (f64, f64) = (1344.0, 840.0);

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

fn library(games: &[(&str, &str)]) -> Index {
    let mut index = Index::new("C:/Videos/Glint");
    for (i, (game, exe)) in games.iter().enumerate() {
        index.entries.push(Entry {
            id: format!("Clips/{game}/2026-12-06_1{i}-00-00.mp4"),
            game: (*game).into(),
            exe: (*exe).into(),
            started_unix_ms: 1_000 + i as i64,
            started_local: format!("2026-12-06T1{i}:00:00"),
            duration_ms: 10_000,
            ..Entry::default()
        });
    }
    index.sort();
    index
}

fn send(app: &mut App, tokens: &Tokens, msg: Msg, ms: u64) -> Vec<Cmd> {
    let layout = Layout::new(app, SIZE, tokens);
    app.update(msg, at(ms), &layout, tokens)
}

fn asked(cmds: &[Cmd]) -> Vec<Vec<(String, String)>> {
    cmds.iter()
        .filter_map(|c| {
            if let Cmd::Identify(games) = c {
                Some(games.clone())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn new_games_are_resolved_once_and_shown_by_their_canonical_names() {
    let tokens = Tokens::builtin();
    let mut app = App::new(None, Some(Profiles::default()), false, Timestamp::ZERO);
    app.tab = Tab::Clips;
    let first = library(&[("left4dead2", "left4dead2.exe"), ("Mystery", "")]);
    let cmds = send(&mut app, &tokens, Msg::Library(Box::new(first.clone())), 1);
    assert_eq!(
        asked(&cmds),
        vec![vec![
            ("Mystery".to_owned(), String::new()),
            ("left4dead2".to_owned(), "left4dead2.exe".to_owned()),
        ]]
    );
    // The same library again asks for nothing; a new game is asked for alone.
    let cmds = send(&mut app, &tokens, Msg::Library(Box::new(first)), 2);
    assert!(asked(&cmds).is_empty());
    let more = library(&[
        ("left4dead2", "left4dead2.exe"),
        ("VALORANT", "VALORANT-Win64-Shipping.exe"),
    ]);
    let cmds = send(&mut app, &tokens, Msg::Library(Box::new(more)), 3);
    assert_eq!(
        asked(&cmds),
        vec![vec![(
            "VALORANT".to_owned(),
            "VALORANT-Win64-Shipping.exe".to_owned()
        )]]
    );
    // Until it is resolved a game shows its own name and no icon.
    assert_eq!(app.games.name("left4dead2", "left4dead2.exe"), "left4dead2");
    assert!(app.games.icon("left4dead2").is_none());
    let icon = Picture {
        key: 7,
        width: 64,
        height: 64,
        bgra: std::sync::Arc::from(vec![255u8; 64 * 64 * 4]),
    };
    let resolved = Identity {
        game: "left4dead2".into(),
        exe: "left4dead2.exe".into(),
        name: "Left 4 Dead 2".into(),
        evidence: Evidence::Install(Source::Steam),
        icon: Some(icon),
    };
    let cmds = send(&mut app, &tokens, Msg::Identified(Box::new(resolved)), 4);
    assert!(cmds.is_empty());
    assert_eq!(
        app.games.name("left4dead2", "left4dead2.exe"),
        "Left 4 Dead 2"
    );
    assert_eq!(app.games.icon("Left 4 Dead 2").map(|p| p.key), Some(7));
    // The clip itself is untouched: its game is still the folder's name.
    assert!(
        app.clips
            .index
            .entries
            .iter()
            .any(|e| e.game == "left4dead2")
    );
}

/// A game filed under its engine's name
/// before, and under its executable's since, is one game under one heading, with
/// the icon found for it in either folder; another game in the engine's folder has
/// its own heading and icon.
#[test]
fn an_engine_s_folder_and_the_executables_meet_under_one_heading_per_game() {
    use glint_app::clips_view::Heading;
    let tokens = Tokens::builtin();
    let mut app = App::new(None, Some(Profiles::default()), false, Timestamp::ZERO);
    app.tab = Tab::Clips;
    let shooter = "ShooterGame-Win64-Shipping.exe";
    let index = library(&[
        ("Unreal Engine", shooter),
        ("Unreal Engine", "Racer.exe"),
        ("ShooterGame-Win64-Shipping", shooter),
    ]);
    let cmds = send(&mut app, &tokens, Msg::Library(Box::new(index)), 1);
    assert_eq!(
        asked(&cmds)[0].len(),
        3,
        "each executable in the engine's folder"
    );
    let found = |game: &str, exe: &str, name: &str, icon: Option<u64>| {
        Msg::Identified(Box::new(Identity {
            game: game.into(),
            exe: exe.into(),
            name: name.into(),
            evidence: Evidence::Version,
            icon: icon.map(|key| Picture {
                key,
                width: 1,
                height: 1,
                bgra: std::sync::Arc::from([0u8, 0, 0, 255].as_slice()),
            }),
        }))
    };
    let old = found("Unreal Engine", shooter, "Shooter Game", Some(3));
    send(&mut app, &tokens, old, 2);
    let racer = found("Unreal Engine", "Racer.exe", "Racer", Some(4));
    send(&mut app, &tokens, racer, 3);
    let new = found("ShooterGame-Win64-Shipping", shooter, "Shooter Game", None);
    send(&mut app, &tokens, new, 4);
    let layout = Layout::new(&app, SIZE, &tokens);
    let mut headings: Vec<(&str, Option<u64>)> = layout
        .clips
        .headings
        .iter()
        .map(|(Heading::Game(name), _, _)| (name.as_str(), app.games.icon(name).map(|p| p.key)))
        .collect();
    headings.sort_unstable();
    assert_eq!(headings, [("Racer", Some(4)), ("Shooter Game", Some(3))]);
    // Shooter Game's heading holds both its folders' clips.
    let shooters = layout
        .clips
        .spots
        .iter()
        .filter(|s| app.clips.index.entries[s.entry].exe == shooter)
        .count();
    assert_eq!(shooters, 2);
}
