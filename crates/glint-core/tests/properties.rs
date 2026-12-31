//! Property tests and exhaustive checks: every bug fixed in `glint-core` generalized
//! from its example into a rule over generated inputs, and the implicit invariants
//! of its pure decisions. Each property names the fix it guards by
//! commit. Seeds are fixed, nothing reads the clock, nothing touches the disk
//! outside the repository's fixtures.

use proptest::test_runner::{Config as ProptestConfig, RngSeed};

/// Fixed seed, no failure files: the same cases on every run and every machine.
fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(0x6C69_6E74),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// Game detection: `classify` and the evidence it asks for.
mod games {
    use super::config;
    use glint_core::config::Games;
    use glint_core::games::{
        EMULATORS, Foreground, KNOWN_GAMES, LAUNCHERS, LIBRARY_FOLDERS, NOT_GAME_FOLDERS,
        NOT_GAME_PACKAGES, NOT_GAME_PUBLISHERS, NOT_GAMES, Process, Reason, Verdict, classify,
        judge, launcher_of, tree_roots, wants_evidence, wants_render_load,
    };
    use proptest::prelude::*;
    use proptest::sample::select;

    /// Flips the case of letters by `mask`: names are matched without case.
    fn recase(s: &str, mask: u64) -> String {
        s.chars()
            .enumerate()
            .map(|(i, c)| {
                if mask >> (i % 64) & 1 == 1 {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect()
    }

    fn any_exe() -> impl Strategy<Value = String> {
        prop_oneof![
            select(NOT_GAMES).prop_map(str::to_owned),
            select(KNOWN_GAMES).prop_map(str::to_owned),
            select(LAUNCHERS).prop_map(str::to_owned),
            select(EMULATORS).prop_map(|e| format!("{e}x.exe")),
            "[a-z]{1,8}\\.exe",
            "[a-z]{0,6}launcher\\.exe",
            Just("javaw.exe".to_owned()),
            Just("glint-app.exe".to_owned()),
            Just("godot.windows.template_release.x86_64.exe".to_owned()),
        ]
    }

    fn folder() -> impl Strategy<Value = String> {
        prop_oneof![
            select(LIBRARY_FOLDERS).prop_map(str::to_owned),
            select(NOT_GAME_FOLDERS).prop_map(str::to_owned),
            select(NOT_GAME_PACKAGES).prop_map(|p| format!("{p}_1.0_x64__8wekyb3d8bbwe")),
            select(
                &[
                    "Program Files",
                    "Users",
                    "u",
                    "AppData",
                    "common",
                    "Epic Games",
                    "UE_5.4",
                    "ue_max",
                    "My Games",
                    "Saved Games",
                    "itch",
                    "apps",
                    "Windows",
                    "WindowsApps",
                    "Riot Games",
                    "Tool",
                ][..]
            )
            .prop_map(str::to_owned),
            "[a-z]{1,6}",
        ]
    }

    fn any_path(exe: String) -> impl Strategy<Value = String> {
        prop::collection::vec(folder(), 0..5).prop_map(move |folders| {
            if folders.is_empty() {
                String::new()
            } else {
                format!(r"C:\{}\{exe}", folders.join(r"\"))
            }
        })
    }

    prop_compose! {
        fn window()(
            exe in any_exe(),
            mask in any::<u64>(),
        )(
            path in any_path(exe.clone()),
            exe in Just(recase(&exe, mask)),
            title in select(&["", "Minecraft 1.21", "Minecraft Launcher", "Lunar Client", "Notes"][..]),
            company in prop_oneof![
                select(NOT_GAME_PUBLISHERS).prop_map(str::to_owned),
                select(&["", "Medallion Games", "Some Studio"][..]).prop_map(str::to_owned),
            ],
            flags in any::<[bool; 9]>(),
            launcher in prop::option::of(prop_oneof![
                select(LAUNCHERS).prop_map(str::to_owned),
                Just("aniimolauncher.exe".to_owned()),
            ]),
            gpu in prop::option::of(any::<u8>()),
        ) -> Foreground {
            let [visible, covers_monitor, shell, large, maximized, overlay, exclusive, listed, _] = flags;
            Foreground {
                exe,
                visible,
                covers_monitor,
                shell,
                path,
                title: title.to_owned(),
                company,
                large,
                maximized,
                overlay,
                exclusive,
                listed,
                launcher,
                gpu,
            }
        }
    }

    fn none() -> Games {
        Games::default()
    }

    proptest! {
        #![proptest_config(config(2048))]

        /// 3ae2de1, 1843900, 2dd226d, 1b46e1c, 39b0665, b89554f: each fix named more
        /// programs that are never games. The rule they share: a name on `NOT_GAMES`
        /// is not a game whatever else is true of its window (any case, any folder,
        /// any launcher, Windows' list, exclusive, rendering flat out), unless the
        /// person's own list says it is.
        #[test]
        fn a_program_known_not_to_be_a_game_never_is(
            w in window(),
            name in select(NOT_GAMES),
            mask in any::<u64>(),
        ) {
            let w = Foreground { exe: recase(name, mask), ..w };
            prop_assert_eq!(judge(&w, &none()), Verdict::NotAGame);
            prop_assert!(!wants_evidence(&w), "nothing gathered can change it");
        }

        /// 233ee12: no launcher is a game, whatever its name; and the stores and
        /// launchers that start games are never games themselves.
        #[test]
        fn no_launcher_is_a_game_whatever_its_name(
            w in window(),
            stem in "[a-zA-Z ]{0,10}",
            store in select(LAUNCHERS),
            pick in any::<bool>(),
        ) {
            let exe = if pick { format!("{stem}Launcher.exe") } else { store.to_owned() };
            let w = Foreground { exe, ..w };
            prop_assert_eq!(judge(&w, &none()), Verdict::NotAGame);
        }

        /// The user's word wins: an allowed program is a game and an
        /// ignored one is not, whatever is known or measured, as long as it is a
        /// visible window that is not Glint's.
        #[test]
        fn the_persons_lists_win(w in window(), mask in any::<u64>()) {
            let shown = w.visible && !w.shell && !w.exe.is_empty()
                && !w.exe.to_ascii_lowercase().starts_with("glint");
            let allow = Games { allow: vec![recase(&w.exe, mask)], ignore: vec![] };
            let ignore = Games { allow: vec![], ignore: vec![recase(&w.exe, !mask)] };
            let both = Games { allow: allow.allow.clone(), ignore: ignore.ignore.clone() };
            if shown {
                prop_assert_eq!(classify(&w, &allow), (Verdict::Game, Reason::Allowed));
                prop_assert_eq!(classify(&w, &ignore), (Verdict::NotAGame, Reason::Ignored));
                prop_assert_eq!(classify(&w, &both), (Verdict::Game, Reason::Allowed));
            } else {
                prop_assert_eq!(judge(&w, &allow), Verdict::NotAGame);
            }
        }

        /// Evidence only ever points one way: learning that a window was started by
        /// a launcher, is on Windows' list, holds exclusive full screen or renders
        /// harder never turns a game into a non-game.
        #[test]
        fn more_evidence_never_unmakes_a_game(
            w in window(),
            launcher in select(LAUNCHERS),
            more in 0u8..=255,
        ) {
            let before = judge(&w, &none());
            let after = [
                Foreground { launcher: Some(launcher.to_owned()), ..w.clone() },
                Foreground { listed: true, ..w.clone() },
                Foreground { exclusive: true, ..w.clone() },
                Foreground { gpu: Some(w.gpu.unwrap_or(0).saturating_add(more)), ..w },
            ];
            if before == Verdict::Game {
                for a in &after {
                    prop_assert_eq!(judge(a, &none()), Verdict::Game, "{:?}", a);
                }
            }
        }

        /// dd4b799, b89554f: `wants_evidence` is exactly when the costlier facts can
        /// matter. A window it declines is judged the same whatever its launcher,
        /// Windows' list and GPU load turn out to be; one it asks for can change.
        #[test]
        fn evidence_is_gathered_exactly_when_it_can_change_the_verdict(
            w in window(),
            launcher in prop::option::of(select(LAUNCHERS)),
            listed in any::<bool>(),
            gpu in prop::option::of(any::<u8>()),
        ) {
            let bare = Foreground { launcher: None, listed: false, gpu: None, ..w };
            let before = judge(&bare, &none());
            let found = Foreground {
                launcher: launcher.map(str::to_owned),
                listed,
                gpu,
                ..bare.clone()
            };
            if wants_evidence(&bare) {
                let best = Foreground {
                    launcher: Some("steam.exe".to_owned()),
                    listed: true,
                    gpu: Some(100),
                    ..bare
                };
                prop_assert_eq!(judge(&best, &none()), Verdict::Game, "{:?}", best);
            } else {
                prop_assert_eq!(judge(&found, &none()), before, "{:?}", found);
            }
        }

        /// b89554f, a21591c: the GPU is measured only where its load can change the
        /// verdict, once the launcher and Windows' list are known; a maximized app
        /// filling the screen is never measured.
        #[test]
        fn render_load_is_measured_exactly_when_it_can_matter(w in window(), gpu in any::<u8>()) {
            let unmeasured = Foreground { gpu: None, ..w };
            let before = judge(&unmeasured, &none());
            let measured = Foreground { gpu: Some(gpu), ..unmeasured.clone() };
            if wants_render_load(&unmeasured) {
                let busy = Foreground { gpu: Some(100), ..unmeasured };
                prop_assert_ne!(judge(&busy, &none()), before);
            } else {
                prop_assert_eq!(judge(&measured, &none()), before, "{:?}", measured);
            }
        }

        /// 01c7b70: the engine rules reach only the engines. A folder that starts
        /// `ue_` without a version number (a person's profile folder) changes
        /// nothing, and neither does an executable named like Unreal's folders.
        #[test]
        fn the_engine_rules_reach_only_the_engines(
            w in window(),
            rest in "[a-z][a-z0-9]{0,6}",
        ) {
            let path = |folder: &str| format!(r"C:\Users\{folder}\Games\{}", w.exe);
            let plain = Foreground { path: path("someone"), ..w.clone() };
            let profile = Foreground { path: path(&format!("ue_{rest}")), ..w.clone() };
            prop_assert_eq!(classify(&profile, &none()), classify(&plain, &none()));
            let named = Foreground {
                exe: format!("ue_5{rest}.exe"),
                path: format!(r"C:\Users\someone\Games\ue_5{rest}.exe"),
                ..w.clone()
            };
            prop_assert_ne!(classify(&named, &none()).1, Reason::NotAGame);
        }

        /// 418495f, 233ee12: a game started by its own launcher has that evidence,
        /// up to four parents up, and an app launcher does not vouch for what it
        /// starts. 950e84d's cousin: a parent loop (a reused process id) ends.
        #[test]
        fn a_launcher_up_to_four_parents_up_is_found(
            depth in 1usize..=6,
            stem in "[a-z]{1,8}",
            app in any::<bool>(),
            loops in any::<bool>(),
        ) {
            // pid 1 is the game; pid k + 1 is the parent of pid k; the launcher sits
            // `depth` parents up.
            let name = if app { "flow.launcher.exe".to_owned() } else { format!("{stem}launcher.exe") };
            let top = u32::try_from(depth).unwrap_or(u32::MAX) + 1;
            let mut list: Vec<Process> = (1..top)
                .map(|pid| Process { pid, parent: pid + 1, exe: format!("p{pid}.exe") })
                .collect();
            list.push(Process { pid: top, parent: if loops { 1 } else { 0 }, exe: name.clone() });
            let found = launcher_of(&list, 1);
            if depth <= 4 && !app {
                prop_assert_eq!(found, Some(name));
            } else {
                prop_assert_eq!(found, None);
            }
        }

        /// the roots of an app's process trees are its processes not started
        /// by another of its own, and every one of its processes descends from one
        /// of them (for a forest: parents are older than their children).
        #[test]
        fn every_process_of_an_app_descends_from_one_root(
            parents in prop::collection::vec((any::<prop::sample::Index>(), any::<bool>()), 1..24),
        ) {
            let list: Vec<Process> = parents
                .iter()
                .enumerate()
                .map(|(i, (parent, named))| {
                    let pid = u32::try_from(i).unwrap_or(0) + 10;
                    let parent = if i == 0 { 1 } else { u32::try_from(parent.index(i)).unwrap_or(0) + 10 };
                    let exe = if *named { "Discord.exe" } else { "Update.exe" };
                    Process { pid, parent, exe: exe.to_owned() }
                })
                .collect();
            let roots = tree_roots(&list, "discord.EXE");
            for p in list.iter().filter(|p| p.exe == "Discord.exe") {
                // Walk up through same-named parents to a root.
                let mut at = p;
                while let Some(up) = list.iter().find(|q| q.pid == at.parent && q.exe == "Discord.exe") {
                    at = up;
                }
                prop_assert!(roots.contains(&at.pid), "{} has no root", p.pid);
            }
            for r in &roots {
                let p = list.iter().find(|p| p.pid == *r);
                prop_assert!(p.is_some_and(|p| p.exe == "Discord.exe"));
            }
        }
    }

    /// The lists cannot contradict each other: no known game is also known not to
    /// be one (it would silently lose), and every store or launcher that starts
    /// games is itself never a game. Exhaustive over every listed name.
    #[test]
    fn the_lists_never_contradict_each_other() {
        let full = |exe: &str| Foreground {
            exe: exe.to_owned(),
            visible: true,
            covers_monitor: true,
            large: true,
            path: format!(r"C:\Games\{exe}"),
            ..Foreground::default()
        };
        for name in KNOWN_GAMES {
            assert!(!NOT_GAMES.contains(name), "{name} is on both lists");
            assert_eq!(
                judge(&full(name), &Games::default()),
                Verdict::Game,
                "{name}"
            );
        }
        for name in LAUNCHERS {
            assert_eq!(
                judge(&full(name), &Games::default()),
                Verdict::NotAGame,
                "{name}"
            );
        }
    }
}

/// The replay ring: keyframe cuts, age and memory caps, breaks between
/// sessions.
mod ring {
    use super::config;
    use glint_core::clock::Timestamp;
    use glint_core::media::{Codec, Color, ColorRange, ColorSpace, Packet, StreamInfo};
    use glint_core::ring::{Limits, RingBuffer};
    use proptest::prelude::*;
    use std::sync::Arc;
    use std::time::Duration;

    const INFO: StreamInfo = StreamInfo {
        codec: Codec::Hevc,
        width: 64,
        height: 64,
        fps: 10,
        color: Color {
            space: ColorSpace::Rec709,
            range: ColorRange::Limited,
        },
    };

    const FRAME_NS: u64 = 100_000_000;

    /// What happens to the ring: a packet after a gap of `gap` frames, or a new
    /// encoder session (the same stream) after a break.
    #[derive(Clone, Debug)]
    enum Step {
        Packet { gap: u64, key: bool, size: usize },
        Session { gap: u64 },
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            12 => (1u64..3, prop::bool::weighted(0.15), 1usize..64)
                .prop_map(|(gap, key, size)| Step::Packet { gap, key, size }),
            1 => (0u64..2000).prop_map(|gap| Step::Session { gap }),
        ]
    }

    /// Plays `steps` into a ring, returning it and every packet it kept.
    fn play(limits: Limits, steps: &[Step]) -> (RingBuffer, Vec<Packet>) {
        let mut ring = RingBuffer::new(limits);
        ring.begin(INFO);
        let (mut frame, mut kept) = (0u64, Vec::new());
        let mut session_start = true;
        for s in steps {
            match *s {
                Step::Packet { gap, key, size } => {
                    frame += gap;
                    let p = Packet {
                        time: Timestamp::from_nanos(frame * FRAME_NS),
                        // An encoder session starts on a keyframe.
                        keyframe: key || session_start,
                        data: Arc::from(vec![0u8; size]),
                    };
                    session_start = false;
                    if ring.push(p.clone()) {
                        kept.push(p);
                    }
                }
                Step::Session { gap } => {
                    frame += gap;
                    assert!(!ring.begin(INFO), "the same stream never clears");
                    session_start = true;
                }
            }
        }
        (ring, kept)
    }

    fn limits() -> impl Strategy<Value = Limits> {
        (1u64..30, prop_oneof![Just(usize::MAX), 64usize..4096]).prop_map(|(age, bytes)| Limits {
            max_age: Duration::from_secs(age),
            max_bytes: bytes,
        })
    }

    proptest! {
        #![proptest_config(config(512))]

        /// The ring's bookkeeping and its keyframe rule: whatever it holds starts on
        /// a keyframe, runs forward in time, is counted exactly, stays under its
        /// memory cap but for the newest GOP, and holds the newest packet kept.
        #[test]
        fn the_ring_always_starts_on_a_keyframe_and_counts_true(
            limits in limits(),
            steps in prop::collection::vec(step(), 1..200),
        ) {
            let (ring, kept) = play(limits, &steps);
            let stats = ring.stats();
            let Some(all) = ring.snapshot(Duration::from_secs(1_000_000)) else {
                prop_assert_eq!(stats.packets, 0);
                return Ok(());
            };
            prop_assert!(all.packets[0].keyframe);
            prop_assert!(all.packets.windows(2).all(|w| w[0].time < w[1].time));
            prop_assert_eq!(all.packets.len(), stats.packets);
            let bytes: usize = all.packets.iter().map(|p| p.data.len()).sum();
            prop_assert_eq!(bytes, stats.bytes);
            prop_assert_eq!(stats.gops, all.packets.iter().filter(|p| p.keyframe).count());
            prop_assert!(stats.bytes <= limits.max_bytes || stats.gops == 1);
            prop_assert_eq!(all.packets.last().map(|p| p.time), kept.last().map(|p| p.time));
        }

        /// 7949e05, 8beb842: across a break between sessions the buffer carries on,
        /// and age takes only what is out of range. With memory to spare, every
        /// packet whose frame still shows within `max_age` of the newest is held.
        #[test]
        fn age_takes_only_what_is_out_of_range(
            age in 1u64..30,
            steps in prop::collection::vec(step(), 1..200),
        ) {
            let limits = Limits { max_age: Duration::from_secs(age), max_bytes: usize::MAX };
            let (ring, kept) = play(limits, &steps);
            let Some(newest) = kept.last().map(|p| p.time) else { return Ok(()); };
            let all = ring.snapshot(Duration::from_secs(1_000_000));
            let held: Vec<Timestamp> = all.map(|s| s.packets.iter().map(|p| p.time).collect()).unwrap_or_default();
            for p in &kept {
                let ends = p.time + Duration::from_nanos(FRAME_NS);
                if newest.saturating_since(ends) < limits.max_age {
                    prop_assert!(held.contains(&p.time), "{:?} was dropped", p.time);
                }
            }
        }

        /// 8beb842: a cut starts on a keyframe at or before what was asked, gives at
        /// least what was asked unless it is short, and never starts on a GOP that
        /// stopped showing before the cut begins (a break's empty time).
        #[test]
        fn a_cut_covers_what_was_asked_and_starts_after_a_break(
            steps in prop::collection::vec(step(), 1..200),
            want in 1u64..400,
        ) {
            let limits = Limits { max_age: Duration::from_secs(60), max_bytes: usize::MAX };
            let (ring, _) = play(limits, &steps);
            let requested = Duration::from_nanos(want * FRAME_NS / 4);
            let Some(cut) = ring.snapshot(requested) else { return Ok(()); };
            prop_assert!(cut.packets[0].keyframe);
            let all = ring.snapshot(Duration::from_secs(1_000_000)).unwrap();
            if cut.is_short() {
                // Short only when it already holds everything after a break or all.
                prop_assert!(cut.span <= all.span);
            } else {
                prop_assert!(cut.span + Duration::from_nanos(FRAME_NS / 2) >= requested);
            }
            // The next-newer keyframe would not have been enough: the cut is tight.
            let later = cut.packets.iter().skip(1).find(|p| p.keyframe);
            if let (Some(later), false) = (later, cut.is_short()) {
                let end = cut.packets.last().unwrap().time + Duration::from_nanos(FRAME_NS);
                prop_assert!(end.saturating_since(later.time) + Duration::from_nanos(FRAME_NS / 2) < requested);
            }
        }

        /// A range cut from another stream's clock (the camera to a clip) starts on
        /// a keyframe, stays inside the buffer and stops before its end.
        #[test]
        fn a_range_starts_on_a_keyframe_and_stops_before_its_end(
            steps in prop::collection::vec(step(), 1..200),
            from in 0u64..400,
            len in 0u64..200,
        ) {
            let limits = Limits { max_age: Duration::from_secs(60), max_bytes: usize::MAX };
            let (ring, _) = play(limits, &steps);
            let from = Timestamp::from_nanos(from * FRAME_NS);
            let to = Timestamp::from_nanos(from.as_nanos() + len * FRAME_NS);
            if let Some(cut) = ring.range(from, to) {
                prop_assert!(cut.packets[0].keyframe);
                prop_assert!(cut.packets.iter().all(|p| p.time < to));
                prop_assert!(cut.packets.last().is_some_and(|p| p.time >= from));
            }
        }
    }

    /// A different stream clears the buffer and says so; the same stream never
    /// does. Exhaustive over every pair of codec and frame rate below.
    #[test]
    fn only_a_different_stream_clears_the_buffer() {
        let infos: Vec<StreamInfo> = [Codec::Hevc, Codec::H264, Codec::Av1]
            .into_iter()
            .flat_map(|codec| [10, 30, 60].map(|fps| StreamInfo { codec, fps, ..INFO }))
            .collect();
        for a in &infos {
            for b in &infos {
                let mut ring = RingBuffer::new(Limits {
                    max_age: Duration::from_secs(10),
                    max_bytes: usize::MAX,
                });
                assert!(!ring.begin(*a), "an empty buffer has nothing to clear");
                assert!(ring.push(Packet {
                    time: Timestamp::from_nanos(1),
                    keyframe: true,
                    data: Arc::from(vec![0u8; 4]),
                }));
                assert_eq!(ring.begin(*b), a != b, "{a:?} then {b:?}");
                assert_eq!(ring.stats().packets, usize::from(a == b));
            }
        }
    }
}

/// The edit list: every operation keeps its rules.
mod edits {
    use super::config;
    use glint_core::edits::{
        Blend, EditList, Grid, HISTORY_STEPS, History, Meet, SPEED_MAX, SPEED_MIN, SPEEDS, Spot,
        TRANSITION_LENGTHS, Transition, step_length, step_speed,
    };
    use proptest::prelude::*;

    const SOURCE_US: u64 = 20_000_000;

    #[derive(Clone, Debug)]
    enum Op {
        Razor(u64),
        Lift(usize),
        Ripple(usize),
        CloseGap(usize),
        TrimIn(u64),
        TrimOut(u64),
        TrimHead(usize, u64),
        TrimTail(usize, u64),
        Move(usize, usize),
        Speed(usize, u16),
        Into(usize, u8, u64),
        Out(usize, u8, u64),
    }

    fn op() -> impl Strategy<Value = Op> {
        let t = 0u64..SOURCE_US * 4;
        let i = 0usize..8;
        let blend = 0u8..3;
        prop_oneof![
            4 => t.clone().prop_map(Op::Razor),
            1 => i.clone().prop_map(Op::Lift),
            1 => i.clone().prop_map(Op::Ripple),
            1 => i.clone().prop_map(Op::CloseGap),
            1 => t.clone().prop_map(Op::TrimIn),
            1 => t.clone().prop_map(Op::TrimOut),
            1 => (i.clone(), t.clone()).prop_map(|(i, t)| Op::TrimHead(i, t)),
            1 => (i.clone(), t).prop_map(|(i, t)| Op::TrimTail(i, t)),
            1 => (i.clone(), i.clone()).prop_map(|(a, b)| Op::Move(a, b)),
            1 => (i.clone(), 0u16..500).prop_map(|(i, s)| Op::Speed(i, s)),
            1 => (i.clone(), blend.clone(), 0u64..3_000_000).prop_map(|(i, b, us)| Op::Into(i, b, us)),
            1 => (i, blend, 0u64..3_000_000).prop_map(|(i, b, us)| Op::Out(i, b, us)),
        ]
    }

    fn transition(b: u8, us: u64) -> Transition {
        let blend = match b {
            0 => Blend::Cut,
            1 => Blend::Dissolve,
            _ => Blend::Dip,
        };
        Transition { blend, us }
    }

    fn apply(e: &mut EditList, op: &Op, grid: Grid) -> bool {
        match *op {
            Op::Razor(t) => e.razor(t, grid),
            Op::Lift(i) => e.lift(i),
            Op::Ripple(i) => e.ripple(i),
            Op::CloseGap(i) => e.close_gap(i),
            Op::TrimIn(t) => e.trim_in(t, grid),
            Op::TrimOut(t) => e.trim_out(t, grid),
            Op::TrimHead(i, t) => e.trim_head(i, t, grid),
            Op::TrimTail(i, t) => e.trim_tail(i, t, SOURCE_US, grid),
            Op::Move(i, j) => e.move_piece(i, j),
            Op::Speed(i, s) => e.set_speed(i, s),
            Op::Into(i, b, us) => e.set_into(i, transition(b, us)),
            Op::Out(i, b, us) => e.set_out(i, transition(b, us)),
        }
    }

    /// The rules every edit keeps: at least one piece, none empty, all inside the
    /// source, no black before the first, speeds in range, the timeline in order.
    fn assert_rules(e: &EditList) -> Result<(), TestCaseError> {
        prop_assert!(!e.pieces.is_empty());
        prop_assert_eq!(e.pieces[0].gap_us, 0);
        for p in &e.pieces {
            prop_assert!(p.from_us < p.to_us, "empty piece {:?}", p);
            prop_assert!(p.to_us <= SOURCE_US, "past the source {:?}", p);
            prop_assert!((SPEED_MIN..=SPEED_MAX).contains(&p.speed_pct), "{:?}", p);
        }
        let spans = e.spans();
        let mut t = 0;
        for s in &spans {
            prop_assert!(s.gap == t && s.gap <= s.start && s.start < s.end);
            t = s.end;
        }
        prop_assert_eq!(t, e.duration());
        Ok(())
    }

    proptest! {
        #![proptest_config(config(384))]

        /// Any sequence of edits keeps the edit list's rules, and what plays at each
        /// moment is a piece, a gap or the end, in that order of time.
        #[test]
        fn every_edit_keeps_the_rules(
            fps in prop::sample::select(&[24u32, 30, 60, 144][..]),
            ops in prop::collection::vec(op(), 0..40),
            probes in prop::collection::vec(0u64..SOURCE_US * 4, 8),
        ) {
            let grid = Grid::new(fps);
            let mut e = EditList::new("clip.mp4", SOURCE_US, 2);
            for op in &ops {
                apply(&mut e, op, grid);
                assert_rules(&e)?;
            }
            let duration = e.duration();
            prop_assert_eq!(e.at(duration), Spot::End);
            for t in probes {
                match e.at(t) {
                    Spot::Piece { index, source_us } => {
                        let p = e.pieces[index];
                        prop_assert!(t < duration);
                        prop_assert!((p.from_us..p.to_us).contains(&source_us));
                    }
                    Spot::Gap { before } => prop_assert!(t < e.spans()[before].start),
                    Spot::End => prop_assert!(t >= duration),
                }
                let look = e.look(t);
                prop_assert!((0.0..=1.0).contains(&look.black), "{:?}", look);
                if let Some(w) = look.with {
                    prop_assert!((0.0..=1.0).contains(&w.weight), "{:?}", look);
                }
            }
        }

        /// 95ad93f: the end holds the last picture. Past the last piece the picture
        /// neither jumps to black nor back from it: it is black exactly when the
        /// last piece fades out, and then within a frame's ramp of its last moment.
        #[test]
        fn the_end_holds_the_last_picture(
            ops in prop::collection::vec(op(), 0..30),
        ) {
            let grid = Grid::new(30);
            let mut e = EditList::new("clip.mp4", SOURCE_US, 1);
            for op in &ops {
                apply(&mut e, op, grid);
            }
            let end = e.duration();
            let last = e.pieces.len() - 1;
            let held = e.look(end).black;
            match e.meets(last).1 {
                Meet::Black(d) => {
                    prop_assert!((held - 1.0).abs() < 1e-6);
                    let before = e.look(end - 1).black;
                    prop_assert!(f64::from(held - before) <= 1.0 / d as f64 + 1e-6, "{} then {}", before, held);
                }
                Meet::Cut | Meet::Dissolve(_) => prop_assert!(held.abs() < 1e-6),
            }
        }

        /// Lifting a piece leaves everything else where it was on the timeline;
        /// ripple moves what follows earlier by exactly the piece's length. (Lifting
        /// the first piece closes up like ripple: nothing is black before the first
        /// piece, by the edit list's rules.)
        #[test]
        fn lift_leaves_the_rest_in_place_and_ripple_closes_up(
            cuts in prop::collection::vec(1u64..SOURCE_US, 1..6),
            i in 0usize..6,
        ) {
            let grid = Grid::new(30);
            let mut e = EditList::new("clip.mp4", SOURCE_US, 1);
            for t in cuts {
                e.razor(t, grid);
            }
            let n = e.pieces.len();
            let i = i % n;
            let before = e.spans();
            let mut lifted = e.clone();
            let mut rippled = e.clone();
            if i > 0 && lifted.lift(i) {
                let after = lifted.spans();
                for k in i + 1..n {
                    prop_assert_eq!((after[k - 1].start, after[k - 1].end), (before[k].start, before[k].end));
                }
            }
            if rippled.ripple(i) {
                let after = rippled.spans();
                let len = before[i].end - before[i].start;
                for k in i + 1..n {
                    prop_assert_eq!(after[k - 1].end + len, before[k].end);
                }
            }
        }

        /// A drag of either edge moves nothing else: the pieces before and after
        /// keep their places on the timeline. The first piece's head is the
        /// exception its documentation names: with nothing before it, the timeline
        /// gives or takes the difference.
        #[test]
        fn trimming_an_edge_moves_no_other_piece(
            cuts in prop::collection::vec(1u64..SOURCE_US, 1..5),
            gaps in prop::collection::vec(0usize..5, 0..3),
            i in 0usize..5,
            to in 0u64..SOURCE_US,
            head in any::<bool>(),
            speed in prop::sample::select(&SPEEDS[..]),
        ) {
            let grid = Grid::new(30);
            let mut e = EditList::new("clip.mp4", SOURCE_US, 1);
            for t in cuts {
                e.razor(t, grid);
            }
            for g in gaps {
                e.lift(g % e.pieces.len());
            }
            let n = e.pieces.len();
            let i = i % n;
            e.set_speed(i, speed);
            let before = e.spans();
            let changed = if head { e.trim_head(i, to, grid) } else { e.trim_tail(i, to, SOURCE_US, grid) };
            if changed && !(head && i == 0) {
                let after = e.spans();
                for k in (0..n).filter(|k| *k != i) {
                    prop_assert_eq!((after[k].start, after[k].end), (before[k].start, before[k].end), "piece {}", k);
                }
                if head && i > 0 {
                    prop_assert_eq!(after[i].end, before[i].end, "its end stays put");
                }
            }
        }

        /// Undo after any run of steps comes back exactly, and redo goes forward
        /// exactly.
        #[test]
        fn undo_and_redo_retrace_every_step(states in prop::collection::vec(0u32..6, 0..40)) {
            let mut h = History::new(u32::MAX);
            let mut seen = vec![u32::MAX];
            for s in states {
                if h.push(s) {
                    seen.push(s);
                }
            }
            for want in seen.iter().rev().skip(1) {
                prop_assert!(h.undo());
                prop_assert_eq!(h.now(), want);
            }
            prop_assert!(!h.undo());
            for want in seen.iter().skip(1) {
                prop_assert!(h.redo());
                prop_assert_eq!(h.now(), want);
            }
            prop_assert!(!h.redo());
        }

        /// A speed's timeline and source lengths round-trip to within the speed's
        /// own rounding: a piece neither gains nor loses time by being looked at.
        #[test]
        fn timeline_and_source_lengths_round_trip(
            speed in prop::sample::select(&SPEEDS[..]),
            source in 0u64..10_000_000_000,
        ) {
            let p = glint_core::edits::Piece { speed_pct: speed, ..Default::default() };
            let back = p.source_len(p.timeline_len(source));
            prop_assert!(back.abs_diff(source) <= p.speed().div_ceil(100), "{} -> {}", source, back);
        }
    }

    /// The frame showing at `us`, with the same hair of tolerance as the edit list's
    /// own tests: a time written as a frame's start is that frame.
    fn frame_at(grid: Grid, us: u64) -> u64 {
        let (us, fps, second) = (u128::from(us), u128::from(grid.fps()), 1_000_000u128);
        u64::try_from((us * fps + second / 1000) / second).unwrap_or(u64::MAX)
    }

    /// Frame times round-trip on every grid: the frame at a frame's start is that
    /// frame, and snapping is idempotent. Exhaustive over 1 to 240 fps and the
    /// first 2,000 frames of each (480,000 cases).
    #[test]
    fn every_frame_time_round_trips_on_every_grid() {
        for fps in 1..=240 {
            let grid = Grid::new(fps);
            let mut last = None;
            for frame in 0..2_000 {
                let t = grid.time_of(frame);
                assert_eq!(frame_at(grid, t), frame, "{fps} fps frame {frame}");
                assert_eq!(grid.snap(t), t, "{fps} fps frame {frame}");
                assert!(last.is_none_or(|l| l < t));
                last = Some(t);
            }
        }
    }

    /// The speed and transition steppers land on their lists and step back to
    /// where they were. Exhaustive over every `u16` speed and every length up to
    /// three seconds in microsecond steps of 250 (2 x 65,536 + 12,001 cases).
    #[test]
    fn the_steppers_stay_on_their_lists_and_step_back() {
        for pct in 0..=u16::MAX {
            for faster in [true, false] {
                let s = step_speed(pct, faster);
                assert!(SPEEDS.contains(&s), "{pct}");
                if SPEEDS.contains(&pct) && s != pct {
                    assert_eq!(step_speed(s, !faster), pct);
                }
            }
        }
        for us in (0..=3_000_000).step_by(250) {
            for longer in [true, false] {
                let l = step_length(us, longer);
                assert!(TRANSITION_LENGTHS.contains(&l), "{us}");
                if TRANSITION_LENGTHS.contains(&us) && l != us {
                    assert_eq!(step_length(l, !longer), us);
                }
            }
        }
    }

    /// History keeps at most `HISTORY_STEPS` to undo and forgets the oldest.
    #[test]
    fn history_is_bounded() {
        let mut h = History::new(0usize);
        for s in 1..=HISTORY_STEPS + 10 {
            h.push(s);
        }
        let mut undone = 0;
        while h.undo() {
            undone += 1;
        }
        assert_eq!(undone, HISTORY_STEPS);
        assert_eq!(*h.now(), 10);
    }
}

/// Versioned files: every fixture migrates, saving what was
/// loaded is a fixed point, and versions only go up.
mod schemas {
    use glint_core::config::Config;
    use glint_core::edits::EditList;
    use glint_core::presets::Presets;
    use glint_core::profiles::Profiles;
    use glint_core::schema::{Schema, SchemaError, load, to_text};
    use glint_core::sidecar::Sidecar;
    use std::path::PathBuf;

    fn fixture<T: Schema>(version: u32) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/schemas")
            .join(T::NAME)
            .join(format!("v{version}.{}", T::FORMAT.extension()));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// Every older fixture loads at today's version, writes as today's version,
    /// and loading what was written gives back the same text: a fixed point. A
    /// newer version is refused, never guessed at. Exhaustive over every fixture
    /// of every schema and the next 32 versions of each.
    fn check<T: Schema + PartialEq + std::fmt::Debug>() {
        for version in 1..=T::VERSION {
            let loaded = load::<T>(&fixture::<T>(version)).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(loaded.from_version, version);
            let text = to_text(&loaded.value).unwrap_or_else(|e| panic!("{e}"));
            let again = load::<T>(&text).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(again.from_version, T::VERSION, "{} v{version}", T::NAME);
            assert!(again.unknown_keys.is_empty(), "{:?}", again.unknown_keys);
            let text2 = to_text(&again.value).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(text, text2, "{} v{version} is not a fixed point", T::NAME);
        }
        let example = to_text(&T::example()).unwrap_or_else(|e| panic!("{e}"));
        let round = load::<T>(&example).unwrap_or_else(|e| panic!("{e}")).value;
        assert_eq!(round, T::example(), "{}'s example round-trips", T::NAME);
        for newer in T::VERSION + 1..=T::VERSION + 32 {
            let text = example.replacen(&format!("{}", T::VERSION), &format!("{newer}"), 1);
            assert!(
                matches!(load::<T>(&text), Err(SchemaError::Newer { found, .. }) if found == newer),
                "{} v{newer} is refused",
                T::NAME
            );
        }
    }

    #[test]
    fn every_fixture_migrates_to_a_fixed_point() {
        check::<Config>();
        check::<Sidecar>();
        check::<EditList>();
        check::<Presets>();
        check::<Profiles>();
    }
}

/// Settings and devices.
mod settings {
    use super::config;
    use glint_core::config::{Config, limits, pick_camera};
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(config(1024))]

        /// 47893db: a short buffer caps the save lengths and keeps them. Whatever
        /// buffer lengths are passed through, the saves come back as chosen once the
        /// buffer is long enough, and a clip never outlasts the buffer.
        #[test]
        fn a_short_buffer_caps_the_saves_and_keeps_them(
            save in 0u32..4000,
            secondary in 0u32..4000,
            buffers in prop::collection::vec(0u32..4000, 1..6),
        ) {
            let mut c = Config::default();
            c.save.seconds = save;
            c.save.secondary_seconds = secondary;
            c = c.sanitized();
            let chosen = (c.save.seconds, c.save.secondary_seconds);
            for b in buffers {
                c.buffer.seconds = b;
                c = c.sanitized();
                let saves = c.saves();
                prop_assert!(saves.seconds <= c.buffer.seconds);
                prop_assert!(saves.secondary_seconds <= c.buffer.seconds);
                prop_assert_eq!((c.save.seconds, c.save.secondary_seconds), chosen);
            }
            c.buffer.seconds = limits::BUFFER_S.1;
            let saves = c.sanitized().saves();
            prop_assert_eq!((saves.seconds, saves.secondary_seconds), chosen);
        }

        /// Sanitizing is idempotent: a sanitized config is already in range.
        #[test]
        fn sanitizing_twice_changes_nothing(
            fps in any::<u32>(),
            qp in any::<u8>(),
            kbps in any::<u32>(),
            height in any::<u32>(),
            key in prop_oneof![any::<f64>(), Just(f64::NAN), Just(f64::INFINITY)],
            buffer in any::<u32>(),
            mb in any::<u32>(),
            save in any::<u32>(),
            aac in any::<u32>(),
            gain in prop_oneof![any::<f32>(), Just(f32::NAN)],
        ) {
            let mut c = Config::default();
            c.encode.fps = fps;
            c.encode.qp = qp;
            c.encode.bitrate_kbps = kbps;
            c.encode.height = height;
            c.encode.keyframe_seconds = key;
            c.buffer.seconds = buffer;
            c.buffer.max_mb = mb;
            c.save.seconds = save;
            c.audio.bitrate_kbps = aac;
            c.audio.game.gain = gain;
            let once = c.sanitized();
            let twice = once.clone().sanitized();
            prop_assert_eq!(&once, &twice);
            prop_assert!((limits::FPS.0..=limits::FPS.1).contains(&once.encode.fps));
            prop_assert!(once.encode.keyframe_seconds.is_finite());
            prop_assert!(once.audio.game.gain.is_finite());
            prop_assert!(limits::AAC_KBPS.contains(&once.audio.bitrate_kbps));
        }

        /// d7cdaaf: a camera is picked by its whole name before part of one. When
        /// any camera has exactly the name asked for (in any case), that one is
        /// picked, wherever it sits; otherwise the pick contains the name.
        #[test]
        fn a_camera_is_picked_by_its_whole_name_before_part_of_one(
            names in prop::collection::vec("[A-Za-z ]{1,6}", 0..6),
            wanted in "[A-Za-z]{0,4}",
        ) {
            let picked = pick_camera(&wanted, &names);
            let w = wanted.trim().to_lowercase();
            if w.is_empty() {
                prop_assert_eq!(picked, (!names.is_empty()).then_some(0));
            } else if let Some(exact) = names.iter().position(|n| n.to_lowercase() == w) {
                prop_assert_eq!(picked, Some(exact));
            } else if let Some(i) = picked {
                prop_assert!(names[i].to_lowercase().contains(&w));
            } else {
                prop_assert!(!names.iter().any(|n| n.to_lowercase().contains(&w)));
            }
        }
    }
}

/// Target-size shares: caps, rungs and retries.
mod share {
    use super::config;
    use glint_core::presets::{Ladder, Preset};
    use glint_core::share::{Next, Picture, Refused, first, next};
    use proptest::prelude::*;

    prop_compose! {
        fn preset()(
            max_seconds in prop_oneof![Just(0.0), 1.0f64..600.0],
            max_size in prop_oneof![Just(0u32), 144u32..2160],
            max_fps in prop_oneof![Just(0u32), 10u32..240],
            audio_kbps in prop::sample::select(&[0u32, 96, 128, 160, 192][..]),
        ) -> Preset {
            Preset { max_seconds, max_size, max_fps, audio_kbps, bitrate_kbps: 0, ..Preset::default() }
        }
    }

    prop_compose! {
        fn picture()(width in 2u32..3840, height in 2u32..2160, fps in 1u32..360) -> Picture {
            Picture { width, height, fps }
        }
    }

    proptest! {
        #![proptest_config(config(2048))]

        /// b2a704b: a larger cap is never hidden behind a small one. Whatever the
        /// preset, picture and length, a cap that takes the clip means every larger
        /// cap takes it too.
        #[test]
        fn a_larger_cap_takes_whatever_a_smaller_one_takes(
            preset in preset(),
            picture in picture(),
            seconds in 0.05f64..900.0,
            small in 0.01f64..600.0,
            more in 0.0f64..600.0,
        ) {
            let ladder = Ladder::default();
            let capped = |size_mb: f64| first(&Preset { size_mb, ..preset.clone() }, &ladder, picture, seconds);
            if capped(small).is_ok() {
                prop_assert!(capped(small + more).is_ok(), "{} MB takes it, {} MB does not", small, small + more);
            }
            // Without a cap only the length can refuse.
            let free = first(&Preset { size_mb: 0.0, ..preset.clone() }, &ladder, picture, seconds);
            prop_assert!(!matches!(free, Err(Refused::TooSmall { .. })), "{:?}", free);
        }

        /// the retries end. Each try that comes out too big asks for no more
        /// bits than the one before, never climbs back up the ladder, counts up by
        /// one, and gives up by the ladder's last attempt; every picture is even,
        /// no larger than the source, and no faster.
        #[test]
        fn the_retries_never_ask_for_more_and_end(
            preset in preset(),
            picture in picture(),
            seconds in 0.05f64..900.0,
            size_mb in 0.5f64..600.0,
            over in prop::collection::vec(1.0001f64..4.0, 8),
        ) {
            let ladder = Ladder::default();
            let preset = Preset { size_mb, ..preset };
            let Ok(mut attempt) = first(&preset, &ladder, picture, seconds) else { return Ok(()); };
            let cap = (size_mb * glint_core::presets::MB) as u64;
            let mut tries = 1;
            for k in over {
                prop_assert!(attempt.width.is_multiple_of(2) && attempt.height.is_multiple_of(2), "{:?}", attempt);
                prop_assert!(attempt.width <= picture.width.max(2) && attempt.height <= picture.height.max(2));
                prop_assert!(attempt.fps <= picture.fps && attempt.every >= 1);
                prop_assert_eq!(next(&preset, &ladder, picture, seconds, &attempt, cap), Next::Fits);
                match next(&preset, &ladder, picture, seconds, &attempt, (cap as f64 * k) as u64 + 1) {
                    Next::Retry(again) => {
                        prop_assert_eq!(again.number, attempt.number + 1);
                        prop_assert!(again.video_kbps <= attempt.video_kbps, "{:?} after {:?}", again, attempt);
                        prop_assert!(again.rung >= attempt.rung);
                        attempt = again;
                        tries += 1;
                    }
                    Next::GiveUp => break,
                    Next::Fits => prop_assert!(false, "too big cannot fit"),
                }
            }
            prop_assert!(tries <= ladder.attempts);
        }
    }
}

/// Sound at another rate: the tape resampler.
mod retime {
    use super::config;
    use glint_core::retime::Resampler;
    use proptest::prelude::*;
    use std::collections::VecDeque;

    const RATES: [u32; 6] = [8_000, 22_050, 44_100, 48_000, 96_000, 192_000];

    proptest! {
        #![proptest_config(config(512))]

        /// 6b9b468: every track sounds where the file has it. Converting a track's
        /// rate to the device's, `input_for` is always enough for the next `take`
        /// (a caller that feeds that much never starves into silence), and over
        /// any run of takes the input used keeps pace with the rates: no drift
        /// beyond two frames, so the sound stays where it is in time.
        #[test]
        fn a_resampler_asks_enough_and_never_drifts(
            from in prop::sample::select(&RATES[..]),
            to in prop::sample::select(&RATES[..]),
            takes in prop::collection::vec(1usize..2000, 1..12),
        ) {
            let mut r = Resampler::new(from, to);
            let mut input: VecDeque<f32> = VecDeque::new();
            let (mut fed, mut made) = (0usize, 0usize);
            for out in takes {
                let want = r.input_for(out);
                while input.len() < want * 2 {
                    input.push_back(0.5);
                    input.push_back(-0.5);
                    fed += 1;
                }
                let before = input.len();
                let v = r.take(&mut input, out);
                prop_assert_eq!(v.len(), out * 2);
                prop_assert!((before - input.len()) / 2 <= want);
                // Fed only what was asked for, it never ran dry: no silence.
                prop_assert!(v.chunks(2).skip(usize::from(made == 0)).all(|f| f == [0.5, -0.5]), "{:?}", &v[..8.min(v.len())]);
                made += out;
            }
            // Each take reads ahead of the frame it ends on by less than one step:
            // what it used is what the rates say, less that step, to within a frame.
            let used = fed - input.len() / 2;
            let step = f64::from(from) / f64::from(to);
            let expected = made as f64 * step - step + 1.0;
            prop_assert!((used as f64 - expected).abs() <= 1.0 + 1e-6, "used {} for {}", used, expected);
        }

        /// Linear interpolation never overshoots: every sample out lies between the
        /// smallest and largest sample in (or silence past the end).
        #[test]
        fn a_resampled_sample_lies_between_its_neighbours(
            step in 0.25f64..4.0,
            samples in prop::collection::vec(-1.0f32..1.0, 2..400),
            out in 1usize..400,
        ) {
            let lo = samples.iter().copied().fold(0.0f32, f32::min);
            let hi = samples.iter().copied().fold(0.0f32, f32::max);
            let mut input: VecDeque<f32> = samples.into_iter().collect();
            let v = Resampler::by(step).take(&mut input, out);
            prop_assert!(v.iter().all(|s| (lo - 1e-6..=hi + 1e-6).contains(s)));
        }
    }
}

/// Audio on the service clock: the aligner and the mixer's taps.
mod audio {
    use super::config;
    use glint_core::audio::{Aligner, CHANNELS, GAP, RATE};
    use glint_core::clock::Timestamp;
    use glint_core::mixer::Tap;
    use proptest::prelude::*;
    use std::time::Duration;

    const BLOCK: u64 = 480;

    fn nanos_of(frames: u64) -> u64 {
        frames * 1_000_000_000 / u64::from(RATE)
    }

    /// What the source pushes into a tap, or what the mix pulls out of it.
    #[derive(Clone, Debug)]
    enum Tick {
        Push(u64),
        Pull(u64),
    }

    fn tick() -> impl Strategy<Value = Tick> {
        prop_oneof![
            (1u64..6_000).prop_map(Tick::Push),
            (1u64..6_000).prop_map(Tick::Pull),
        ]
    }

    /// The sample a source frame carries: never silence, and different for every
    /// frame within a tap's reach, so a shifted frame cannot pass for the right one.
    fn sample(frame: u64, channel: usize) -> f32 {
        let v = (frame % 200_000) as f32 + 1.0;
        if channel == 0 { v } else { -v }
    }

    proptest! {
        #![proptest_config(config(512))]

        /// The mixer can lose sound but never move it. However the source's pushes
        /// and the mix's pulls are scheduled (a starved thread, a late wake), every
        /// frame the mix reads is the source's frame for that moment, or silence
        /// when the tap does not hold it yet or any more; and it holds every frame
        /// pushed within its reach. Asked by the lead about a 2 s "slip" in the
        /// self-test: a pull later than the tap's reach reads as 2 s of silence,
        /// not as sound out of place.
        #[test]
        fn a_tap_never_moves_sound_in_time(
            keep_ms in 20u64..400,
            ticks in prop::collection::vec(tick(), 1..40),
        ) {
            let origin = Timestamp::from_nanos(5_000_000_000);
            let mut tap = Tap::new(Duration::from_millis(keep_ms));
            let keep = Duration::from_millis(keep_ms).as_nanos() as u64 * u64::from(RATE) / 1_000_000_000;
            let (mut pushed, mut mixed) = (0u64, 0u64);
            for t in ticks {
                match t {
                    Tick::Push(n) => {
                        let block: Vec<f32> = (pushed..pushed + n)
                            .flat_map(|k| (0..CHANNELS).map(move |c| sample(k, c)))
                            .collect();
                        tap.push(origin, pushed, &block);
                        pushed += n;
                    }
                    Tick::Pull(n) => {
                        let mut out = vec![0.0f32; n as usize * CHANNELS];
                        let from = origin + Duration::from_nanos(nanos_of(mixed));
                        tap.add_into(from, &mut out);
                        for (i, frame) in out.chunks(CHANNELS).enumerate() {
                            let k = mixed + i as u64;
                            let held = k < pushed && pushed - k <= keep;
                            for (c, got) in frame.iter().enumerate() {
                                let want = if held { sample(k, c) } else { 0.0 };
                                prop_assert!(*got == want, "frame {} (pushed {}, keep {}): {} not {}", k, pushed, keep, got, want);
                            }
                        }
                        mixed += n;
                    }
                }
            }
        }

        /// tracks stay in sync however their devices' clocks wander. A device
        /// up to 1,500 ppm fast or slow, its block times jittered by half a
        /// millisecond, stays within 3 ms of the service clock at every block: the
        /// one-frame slips keep up with any real drift.
        #[test]
        fn a_drifting_device_stays_in_sync(
            ppm in -1500i64..1500,
            jitter in prop::collection::vec(-500_000i64..500_000, 400),
        ) {
            let mut a = Aligner::new();
            let mut out = Vec::new();
            let block = vec![0.25f32; BLOCK as usize * CHANNELS];
            let start = 10_000_000_000i64;
            for (i, j) in jitter.into_iter().enumerate() {
                let true_ns = nanos_of(BLOCK * i as u64) as i64;
                let device_ns = true_ns + true_ns * ppm / 1_000_000;
                let time = Timestamp::from_nanos(u64::try_from(start + device_ns + j).unwrap_or(0));
                a.push(time, &block, &mut out);
                let end = a.time_of(a.frames()).map(Timestamp::as_nanos).unwrap_or(0) as i64;
                let block_end = start + device_ns + nanos_of(BLOCK) as i64;
                prop_assert!((end - block_end).abs() <= 3_000_000, "block {}: {} ns off", i, end - block_end);
            }
            prop_assert_eq!(out.len() as u64, a.frames() * CHANNELS as u64);
        }

        /// The aligner's hard rule: after any block, however early, late, short or
        /// long, the stream ends within the gap (40 ms) and a frame of where that
        /// block ends, unless the block came so early that all of it was dropped (or held nothing).
        #[test]
        fn every_block_lands_within_the_gap(
            blocks in prop::collection::vec((-3_000_000_000i64..3_000_000_000, 0u64..4800), 1..40),
        ) {
            let mut a = Aligner::new();
            let mut out = Vec::new();
            let mut at = 100_000_000_000i64;
            for (step, frames) in blocks {
                at = (at + step).max(1_000_000_000);
                let block = vec![0.5f32; frames as usize * CHANNELS];
                let before = a.frames();
                let pushed = a.push(Timestamp::from_nanos(at as u64), &block, &mut out);
                prop_assert_eq!(a.frames(), before + pushed.frames);
                let end = a.time_of(a.frames()).map(Timestamp::as_nanos).unwrap_or(0) as i64;
                let block_end = at + nanos_of(frames) as i64;
                let all_dropped = pushed.dropped == frames;
                if frames > 0 && !all_dropped {
                    let off = (end - block_end).abs();
                    prop_assert!(off <= GAP.as_nanos() as i64 + nanos_of(1) as i64, "{} ns off after {:?}", off, pushed);
                }
            }
            prop_assert_eq!(out.len() as u64, a.frames() * CHANNELS as u64);
        }
    }
}

/// What the encoder is asked for.
mod encode {
    use super::config;
    use glint_core::config::{Encode, PRE_ANALYSIS, limits};
    use glint_core::media::{Codec, RateControl};
    use proptest::prelude::*;

    const RATES: [RateControl; 4] = [
        RateControl::Cbr,
        RateControl::Vbr,
        RateControl::Cqp,
        RateControl::Qvbr,
    ];

    /// fbdfbd0: QVBR and look-ahead wait for an encoder that reads ahead. The
    /// encoder is asked to read ahead only under VBR or QVBR and only where it
    /// can; QVBR is asked for only where it can read ahead; the peak never falls
    /// under the target, and CBR and CQP hold the target. Exhaustive over every
    /// rate control, look-ahead on and off, and five peaks against six targets
    /// (4 x 2 x 5 x 6 = 240 cases).
    #[test]
    fn reading_ahead_and_qvbr_wait_for_an_encoder_that_can() {
        for rate_control in RATES {
            for lookahead in [false, true] {
                for max in [0u32, 1, 1_000, 20_000, u32::MAX] {
                    let e = Encode {
                        rate_control,
                        lookahead,
                        max_bitrate_kbps: max,
                        ..Encode::default()
                    };
                    let rate = e.rate();
                    if e.reads_ahead() {
                        assert!(PRE_ANALYSIS && lookahead);
                        assert!(matches!(rate, RateControl::Vbr | RateControl::Qvbr));
                    }
                    assert!(rate != RateControl::Qvbr || PRE_ANALYSIS);
                    for target in [0u64, 1, 1_000_000, 20_000_000, 200_000_000, u64::MAX / 2] {
                        let peak = e.peak(target);
                        assert!(peak >= target, "{rate_control:?} {max}: {peak} < {target}");
                        if matches!(rate, RateControl::Cbr | RateControl::Cqp) {
                            assert_eq!(peak, target);
                        }
                    }
                }
            }
        }
    }

    proptest! {
        #![proptest_config(config(2048))]

        /// The automatic bitrate is within the limits and never falls as the
        /// picture or its rate grows; a bitrate that is set wins as it is.
        #[test]
        fn a_larger_picture_never_gets_fewer_bits(
            codec in prop::sample::select(&[Codec::H264, Codec::Hevc, Codec::Av1][..]),
            w in 2u32..8000, h in 2u32..8000, fps in 1u32..400,
            more in (0u32..1000, 0u32..1000, 0u32..100),
            set in 0u32..300_000,
        ) {
            let auto = Encode { codec, bitrate_kbps: 0, ..Encode::default() };
            let b = auto.bitrate(w, h, fps);
            let lo = u64::from(limits::KBPS.0) * 1000;
            let hi = u64::from(limits::KBPS.1) * 1000;
            prop_assert!((lo..=hi).contains(&b));
            prop_assert!(auto.bitrate(w + more.0, h + more.1, fps + more.2) >= b);
            let fixed = Encode { codec, bitrate_kbps: set, ..Encode::default() };
            if set > 0 {
                prop_assert_eq!(fixed.bitrate(w, h, fps), u64::from(set) * 1000);
            }
        }
    }
}

/// A track's packets kept for clips.
mod audio_ring {
    use super::config;
    use glint_core::audio_ring::AudioRing;
    use glint_core::clock::Timestamp;
    use glint_core::media::{AudioCodec, AudioInfo, Packet};
    use proptest::prelude::*;
    use std::sync::Arc;
    use std::time::Duration;

    const INFO: AudioInfo = AudioInfo {
        codec: AudioCodec::Pcm,
        rate: 48_000,
        channels: 2,
        bitrate: 0,
    };

    fn at(k: u64) -> Timestamp {
        Timestamp::from_nanos(10_000_000_000 + k * 1024 * 1_000_000_000 / 48_000)
    }

    /// A ring holding packets `0..n` but those in `holes`.
    fn ring(n: u64, holes: &[u64]) -> AudioRing {
        let mut r = AudioRing::new(Duration::from_secs(600));
        r.begin(INFO, Arc::from(vec![0u8; 4]));
        for k in (0..n).filter(|k| !holes.contains(k)) {
            let packet = Packet {
                time: at(k),
                keyframe: true,
                data: Arc::from(vec![1u8; 4]),
            };
            assert!(r.push(packet, Arc::from(vec![1u16; 2])));
        }
        r
    }

    proptest! {
        #![proptest_config(config(512))]

        /// 3a95d6b: wait for the newest audio before cutting tracks. A cut lasts
        /// the clip and starts on it; one taken once the newest audio reaches its
        /// end has no silence there; and taking the later cut of the same range is
        /// never worse than the first.
        #[test]
        fn a_cut_taken_once_the_audio_arrives_has_no_silence_at_its_end(
            n in 4u64..200,
            from in 1u64..150,
            len in 1u64..150,
            missing in 0u64..20,
            holes in prop::collection::vec(0u64..200, 0..4),
        ) {
            let (from, to) = (at(from), at(from + len) + Duration::from_micros(300));
            let early = ring(n.saturating_sub(missing), &holes);
            let late = ring(n, &holes);
            let Some(first) = early.cut(from, to) else {
                return Ok(());
            };
            let span = (to.as_nanos() - from.as_nanos()) * 48_000 / 1_000_000_000;
            prop_assert!(first.frames() >= u64::from(first.skip) + span, "{} frames, skip {}", first.frames(), first.skip);
            prop_assert!(first.skip <= 2 * 1024);
            let second = late.cut(from, to).unwrap();
            let best = first.clone().or_later(Some(second.clone()));
            prop_assert!(best.fillers() <= first.fillers());
            if late.reaches(to) && holes.is_empty() {
                prop_assert_eq!(second.fillers(), 0, "silence in a cut the audio reached");
            }
        }
    }
}

/// Where a window stands on its monitor.
mod geometry {
    use super::config;
    use glint_core::games::{Geometry, Rect, covers_monitor, is_large};
    use proptest::prelude::*;

    prop_compose! {
        fn rect()(left in -3000i32..3000, top in -3000i32..3000, w in 0i32..5000, h in 0i32..5000) -> Rect {
            Rect { left, top, right: left + w, bottom: top + h }
        }
    }

    proptest! {
        #![proptest_config(config(2048))]

        /// 32deb9b: a maximized window with a frame is never fullscreen, however
        /// far its frame overhangs; a window that covers its monitor is large; and
        /// growing a window outward never makes it smaller in either sense.
        #[test]
        fn a_maximized_framed_window_is_never_fullscreen(
            window in rect(),
            monitor in rect(),
            maximized in any::<bool>(),
            framed in any::<bool>(),
            grow in (0i32..500, 0i32..500, 0i32..500, 0i32..500),
        ) {
            let g = Geometry { window, monitor, maximized, framed };
            let covers = covers_monitor(&g);
            if maximized && framed {
                prop_assert!(!covers);
            }
            let sized = monitor.right > monitor.left && monitor.bottom > monitor.top;
            if covers && sized {
                prop_assert!(is_large(&g), "{:?} covers but is not large", g);
            }
            let wider = Geometry {
                window: Rect {
                    left: window.left - grow.0,
                    top: window.top - grow.1,
                    right: window.right + grow.2,
                    bottom: window.bottom + grow.3,
                },
                ..g
            };
            prop_assert!(!covers || covers_monitor(&wider));
            prop_assert!(!is_large(&g) || is_large(&wider));
        }
    }
}

/// The pipe between the app and the service.
mod ipc {
    use super::config;
    use glint_core::ipc::{
        IpcError, MAX_FRAME, Request, Response, ask, hello, read_message, serve, write_handshake,
        write_message,
    };
    use proptest::prelude::*;
    use std::io::{self, Cursor, Read, Write};

    /// One end of a pipe: what the other side sent, and what this side wrote.
    struct End {
        incoming: Cursor<Vec<u8>>,
        outgoing: Vec<u8>,
    }

    impl Read for End {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.incoming.read(buf)
        }
    }

    impl Write for End {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.outgoing.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn request() -> impl Strategy<Value = Request> {
        prop_oneof![
            any::<bool>().prop_map(|sources| Request::Status { sources }),
            any::<u32>().prop_map(|seconds| Request::Save { seconds }),
            Just(Request::Pause),
            Just(Request::Resume),
            Just(Request::Library),
            ".{0,40}".prop_map(Request::DebugEvent),
            Just(Request::PreviewOverlay),
            Just(Request::LendKeys),
        ]
    }

    proptest! {
        #![proptest_config(config(512))]

        /// d445268: one handshake per pipe session. A session that says hello once
        /// and then asks any number of times is served every request in order, and
        /// the service's side of the pipe is exactly its handshake and one answer
        /// per request.
        #[test]
        fn a_session_is_one_handshake_then_every_request_in_order(
            requests in prop::collection::vec(request(), 0..12),
        ) {
            let mut answers = Vec::new();
            write_handshake(&mut answers).unwrap();
            for _ in &requests {
                write_message(&mut answers, &Response::Done).unwrap();
            }
            let mut app = End { incoming: Cursor::new(answers.clone()), outgoing: Vec::new() };
            hello(&mut app).unwrap();
            for r in &requests {
                prop_assert_eq!(ask(&mut app, r).unwrap(), Response::Done);
            }
            let mut service = End { incoming: Cursor::new(app.outgoing), outgoing: Vec::new() };
            let mut seen = Vec::new();
            serve(&mut service, |r| {
                seen.push(r);
                Response::Done
            })
            .unwrap();
            prop_assert_eq!(seen, requests);
            prop_assert_eq!(service.outgoing, answers);
        }

        /// Whatever bytes arrive on the pipe, reading a message gives a message or
        /// an error; it never panics, and a frame longer than the cap is refused
        /// before its bytes are waited for.
        #[test]
        fn any_bytes_on_the_pipe_read_as_a_message_or_an_error(
            bytes in prop::collection::vec(any::<u8>(), 0..64),
            over in 1u32..=(u32::MAX - MAX_FRAME),
        ) {
            let _ = read_message::<Request>(&mut bytes.as_slice());
            let _ = read_message::<Response>(&mut bytes.as_slice());
            let mut huge = (MAX_FRAME + over).to_le_bytes().to_vec();
            huge.extend_from_slice(&bytes);
            let read = read_message::<Request>(&mut huge.as_slice());
            prop_assert!(matches!(read, Err(IpcError::TooLarge(_))), "{:?}", read);
        }
    }
}

/// The library's arrangement: one pipeline from the entries to the
/// sections shown. Its invariants, not a fix: every clip found is shown exactly
/// once, every order is total, and nothing depends on the entries' order.
mod arrangement {
    use super::config;
    use glint_core::config::{ClipOrder, GameOrder, Library};
    use glint_core::library::{Entry, Kind, Query, Section, arrange};
    use proptest::prelude::*;
    use proptest::sample::select;

    fn own(entry: &Entry) -> &str {
        &entry.game
    }

    prop_compose! {
        /// A clip with few distinct values, so ties are common.
        fn entry()(
            n in 0u32..10_000,
            game in select(vec!["Halo", "halo", "Apex", "Roblox", ""]),
            started in 0i64..4,
            duration in select(vec![0u64, 1_000, 2_000]),
            viewed in proptest::option::of(0i64..3),
            favorite in any::<bool>(),
            export in any::<bool>(),
        ) -> Entry {
            let folder = if export { "Exports" } else { "Clips" };
            Entry {
                id: format!("{folder}/{game}/{n}.mp4"),
                kind: if export { Kind::Export } else { Kind::Clip },
                game: game.to_owned(),
                title: if n % 3 == 0 { "Clutch".into() } else { String::new() },
                started_unix_ms: started,
                duration_ms: duration,
                viewed_unix_ms: viewed,
                favorite,
                ..Entry::default()
            }
        }
    }

    fn prefs() -> impl Strategy<Value = Library> {
        (
            any::<bool>(),
            select(vec![
                GameOrder::Recent,
                GameOrder::AToZ,
                GameOrder::ZToA,
                GameOrder::MostClips,
                GameOrder::LeastClips,
            ]),
            select(vec![
                ClipOrder::Newest,
                ClipOrder::Oldest,
                ClipOrder::Viewed,
                ClipOrder::Longest,
                ClipOrder::Shortest,
            ]),
        )
            .prop_map(|(by_game, games, clips)| Library {
                by_game,
                games,
                clips,
            })
    }

    fn query() -> impl Strategy<Value = Query> {
        (
            any::<bool>(),
            any::<bool>(),
            select(vec!["", "clutch", "halo", "x"]),
        )
            .prop_map(|(export, favorites, text)| Query {
                kind: if export { Kind::Export } else { Kind::Clip },
                favorites,
                text: text.into(),
                among: None,
            })
    }

    /// The ids shown, section by section.
    fn shown(entries: &[Entry], sections: &[Section]) -> Vec<(String, Vec<String>)> {
        sections
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    s.entries.iter().map(|&i| entries[i].id.clone()).collect(),
                )
            })
            .collect()
    }

    /// Whether `a` may come before `b` in `order`.
    fn in_order(order: ClipOrder, a: &Entry, b: &Entry) -> bool {
        match order {
            ClipOrder::Newest => a.started_unix_ms >= b.started_unix_ms,
            ClipOrder::Oldest => a.started_unix_ms <= b.started_unix_ms,
            ClipOrder::Viewed => a.viewed_unix_ms.is_some() || b.viewed_unix_ms.is_none(),
            ClipOrder::Longest => b.duration_ms == 0 || a.duration_ms >= b.duration_ms,
            ClipOrder::Shortest => {
                b.duration_ms == 0 || (a.duration_ms != 0 && a.duration_ms <= b.duration_ms)
            }
        }
    }

    proptest! {
        #![proptest_config(config(256))]

        /// Every clip the query finds is shown once, and nothing else is; sections
        /// are never empty and, grouped, hold one game each.
        #[test]
        fn every_clip_found_is_shown_once(
            entries in proptest::collection::vec(entry(), 0..24),
            q in query(),
            p in prefs(),
        ) {
            let sections = arrange(&entries, &q, &p, &own);
            let mut seen: Vec<usize> = sections.iter().flat_map(|s| s.entries.clone()).collect();
            seen.sort_unstable();
            let total = seen.len();
            seen.dedup();
            prop_assert_eq!(seen.len(), total, "a clip shown twice");
            let found: Vec<usize> = (0..entries.len()).filter(|&i| q.matches(&entries[i])).collect();
            prop_assert_eq!(seen, found);
            for s in &sections {
                prop_assert!(!s.entries.is_empty());
                if p.by_game {
                    prop_assert!(s.entries.iter().all(|&i| entries[i].game == s.name));
                } else {
                    prop_assert_eq!(sections.len(), 1);
                }
            }
        }

        /// The orders are total: the same clips in any order arrange alike.
        #[test]
        fn the_arrangement_does_not_depend_on_the_entries_order(
            entries in proptest::collection::vec(entry(), 0..24),
            q in query(),
            p in prefs(),
            seed in any::<u64>(),
        ) {
            let mut ids = std::collections::HashSet::new();
            let entries: Vec<Entry> = entries.into_iter().filter(|e| ids.insert(e.id.clone())).collect();
            let mut shuffled = entries.clone();
            // A fixed shuffle from the seed (xorshift).
            let mut s = seed | 1;
            for i in (1..shuffled.len()).rev() {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                shuffled.swap(i, (s % (i as u64 + 1)) as usize);
            }
            prop_assert_eq!(
                shown(&entries, &arrange(&entries, &q, &p, &own)),
                shown(&shuffled, &arrange(&shuffled, &q, &p, &own))
            );
        }

        /// Each section is in its clips' order, ties included, and the games by
        /// recency are newest first.
        #[test]
        fn each_section_is_in_its_order(
            entries in proptest::collection::vec(entry(), 0..24),
            p in prefs(),
        ) {
            let sections = arrange(&entries, &Query::default(), &p, &own);
            for s in &sections {
                for pair in s.entries.windows(2) {
                    let (a, b) = (&entries[pair[0]], &entries[pair[1]]);
                    prop_assert!(in_order(p.clips, a, b), "{:?}: {} before {}", p.clips, a.id, b.id);
                }
            }
            if p.by_game && p.games == GameOrder::Recent {
                let newest = |s: &Section| s.entries.iter().map(|&i| entries[i].started_unix_ms).max();
                for pair in sections.windows(2) {
                    prop_assert!(newest(&pair[0]) >= newest(&pair[1]));
                }
            }
        }
    }
}

/// Game identity: the parsers and `resolve`.
mod identity {
    use super::config;
    use glint_core::identity::{
        Evidence, Found, Install, Source, Version, epic_item, holder, icon_files, icon_path,
        named_paths, resolve, search_order, steam_app, steam_libraries, uninstall_row, vdf,
    };
    use proptest::prelude::*;
    use proptest::sample::select;

    /// Text built from the pieces manifests and paths are made of, so the parsers
    /// meet their own syntax often, not only noise.
    fn text() -> impl Strategy<Value = String> {
        prop_oneof![
            any::<String>(),
            proptest::collection::vec(
                select(vec![
                    "\"",
                    "{",
                    "}",
                    "\\",
                    "\\\\",
                    "//",
                    "[$W]",
                    "\n",
                    " ",
                    "path",
                    "name",
                    "installdir",
                    "AppState",
                    "libraryfolders",
                    "0",
                    "C:",
                    ":",
                    ",",
                    "-1",
                    "DisplayName",
                    "InstallLocation",
                    "LaunchExecutable",
                    "[",
                    "]",
                    "é",
                    "™",
                ]),
                0..64,
            )
            .prop_map(|parts| parts.concat()),
        ]
    }

    fn source() -> impl Strategy<Value = Source> {
        select(vec![Source::Steam, Source::Epic, Source::Uninstall])
    }

    /// An install somewhere under a few folders, so paths often hold each other.
    fn install() -> impl Strategy<Value = Install> {
        (
            source(),
            "[A-Za-z ]{0,8}",
            proptest::collection::vec(select(vec!["C:", "Games", "A", "b", "Steam"]), 0..4),
            proptest::option::of("[a-c]{1,2}\\.exe"),
        )
            .prop_map(|(source, name, parts, exe)| {
                let folder = parts.join("\\");
                let exe = exe.map(|e| format!("{folder}\\{e}")).unwrap_or_default();
                Install {
                    source,
                    name,
                    folder,
                    icon: exe.clone(),
                    exe,
                }
            })
    }

    /// Where the shell found an executable, with or without version strings.
    fn found() -> impl Strategy<Value = Found> {
        (
            proptest::collection::vec(select(vec!["C:", "Games", "A", "b", "Steam", "x"]), 0..5),
            "[a-c]{1,2}\\.exe",
            proptest::option::of((
                "[A-Za-z ]{0,6}",
                select(vec!["", "Unity", "Game", "a.exe", "Real Name"]),
            )),
        )
            .prop_map(|(parts, exe, version)| Found {
                path: format!("{}\\{exe}", parts.join("\\")),
                version: version.map(|(product, description)| Version {
                    product,
                    description: description.to_owned(),
                }),
            })
    }

    proptest! {
        #![proptest_config(config(1024))]

        /// The files come from other programs and the registry: whatever they say,
        /// reading them never panics.
        #[test]
        fn the_parsers_never_panic(t in text(), u in text(), v in text()) {
            let _ = vdf(&t);
            let _ = steam_libraries(&t);
            let _ = steam_app(&t, &u);
            let _ = epic_item(&t);
            let _ = uninstall_row(&t, &u, &v);
            let _ = icon_path(&t);
        }

        /// Resolving never panics on any text either, and the same facts always give
        /// the same name, in whatever order the installs were read.
        #[test]
        fn resolution_is_deterministic_and_ignores_the_order_read(
            game in "[A-Za-z ]{0,8}",
            exe in "[a-c]{0,2}(\\.exe)?",
            installs in proptest::collection::vec(install(), 0..6),
            found in found(),
            noise in text(),
        ) {
            let once = resolve(&game, &exe, &installs, &found);
            prop_assert_eq!(&once, &resolve(&game, &exe, &installs, &found));
            let mut reversed = installs.clone();
            reversed.reverse();
            prop_assert_eq!(&once, &resolve(&game, &exe, &reversed, &found));
            let odd = Found { path: noise.clone(), version: None };
            let _ = resolve(&noise, &noise, &installs, &odd);
            let _ = named_paths(&noise, &noise, &installs, std::slice::from_ref(&noise));
            let _ = search_order(&noise, &noise, &installs);
            let _ = icon_files(&once, &installs, &odd);
        }

        /// Evidence comes in its order: an install that holds the executable wins
        /// over its version strings, which win over a namesake, which wins over the
        /// raw name; and a name is never empty.
        #[test]
        fn evidence_keeps_its_order(
            game in "[A-Za-z]{1,8}",
            installs in proptest::collection::vec(install(), 0..6),
            found in found(),
        ) {
            let exe = found.path.rsplit('\\').next().unwrap_or("").to_owned();
            let r = resolve(&game, &exe, &installs, &found);
            prop_assert!(!r.name.is_empty());
            let held = holder(&found.path, &installs).is_some_and(|i| !i.name.trim().is_empty());
            let versioned = found.version.as_ref().and_then(Version::name).is_some();
            match r.evidence {
                Evidence::Install(_) => prop_assert!(held),
                Evidence::Version => prop_assert!(!held && versioned),
                Evidence::Named(_) | Evidence::Raw => prop_assert!(!held && !versioned),
            }
            if r.evidence == Evidence::Raw {
                prop_assert_eq!(&r.name, &game);
            }
            // An install that names the executable outright takes it from anything.
            let mut more = installs;
            more.push(Install {
                source: Source::Epic,
                name: "Named Outright".into(),
                folder: String::new(),
                exe: found.path.clone(),
                icon: String::new(),
            });
            let r = resolve(&game, &exe, &more, &found);
            prop_assert!(matches!(r.evidence, Evidence::Install(_)), "{:?}", r);
        }
    }
}

/// A clip's sound: `AudioRing::cut` over sessions that start late, stop, leave
/// holes and meet off each other's grid.
mod audio_cuts {
    use super::config;
    use glint_core::audio::PEAK_FRAMES;
    use glint_core::audio_ring::AudioRing;
    use glint_core::clock::Timestamp;
    use glint_core::media::{AudioCodec, AudioInfo, Packet};
    use proptest::prelude::*;
    use std::sync::Arc;
    use std::time::Duration;

    const INFO: AudioInfo = AudioInfo {
        codec: AudioCodec::Aac,
        rate: 48_000,
        channels: 2,
        bitrate: 160_000,
    };
    const D: u64 = AudioInfo::PACKET_FRAMES as u64;

    /// Frames from `a` to `b` at the rate, to the nearest.
    fn frames(a: Timestamp, b: Timestamp) -> i64 {
        let nanos = i128::from(b.as_nanos()) - i128::from(a.as_nanos());
        let f = (nanos.unsigned_abs() * 48_000 + 500_000_000) / 1_000_000_000;
        let f = i64::try_from(f).unwrap_or(i64::MAX);
        if nanos < 0 { -f } else { f }
    }

    /// Sessions of `count` packets each, every one starting `gap` ns after the
    /// last ended (less than a packet before it, when negative): each packet's
    /// bytes say which it is.
    fn ring(sessions: &[(i64, u16)]) -> (AudioRing, Vec<Timestamp>) {
        let mut ring = AudioRing::new(Duration::from_secs(3600));
        ring.begin(INFO, Arc::from(vec![0u8; 6]));
        let mut times = Vec::new();
        let mut end = 1_000_000_000_i64;
        for &(gap, count) in sessions {
            let origin = end + gap;
            for k in 0..u64::from(count) {
                let at = origin + i64::try_from(k * D * 1_000_000_000 / 48_000).unwrap_or(0);
                let time = Timestamp::from_nanos(u64::try_from(at).unwrap_or(0));
                let n = u32::try_from(times.len()).unwrap_or(u32::MAX);
                let packet = Packet {
                    time,
                    keyframe: true,
                    data: Arc::from(n.to_le_bytes().to_vec()),
                };
                if ring.push(packet, Arc::from(vec![peak(n); D as usize / PEAK_FRAMES])) {
                    times.push(time);
                }
                end = at + i64::try_from(D * 1_000_000_000 / 48_000).unwrap_or(0);
            }
        }
        (ring, times)
    }

    /// Packet `n`'s peaks, told apart from silence's.
    fn peak(n: u32) -> u16 {
        u16::try_from(n % 30_000 + 1).unwrap_or(1)
    }

    fn sessions() -> impl Strategy<Value = Vec<(i64, u16)>> {
        prop::collection::vec((-21_000_000i64..3_000_000_000, 1u16..300), 1..6)
    }

    proptest! {
        #![proptest_config(config(512))]

        /// Every packet held in the clip's range comes once, in order, exactly
        /// where its time puts it (to a frame), with its waveform there too; holes
        /// are filled, and the sound lasts the clip, at most a packet past it.
        #[test]
        fn every_packet_lands_where_its_time_says(
            sessions in sessions(),
            from_ms in 0u64..30_000,
            len_ms in 1u64..30_000,
        ) {
            let (ring, times) = ring(&sessions);
            let from = Timestamp::from_nanos(500_000_000 + from_ms * 1_000_000);
            let to = from + Duration::from_millis(len_ms);
            let cut = ring.cut(from, to).expect("the ring held packets");
            let skip = i64::from(cut.skip);
            let mut at = 0i64;
            let mut last = None;
            for packet in &cut.packets {
                prop_assert!(packet.frames >= 1);
                if !packet.filler {
                    let n = u32::from_le_bytes(packet.data[..4].try_into().expect("4 bytes"));
                    prop_assert!(last.is_none_or(|l| n > l), "{n} after {last:?}");
                    last = Some(n);
                    let time = times[n as usize];
                    let want = frames(from, time);
                    prop_assert!((at - skip - want).abs() <= 1, "packet {n}: {} vs {want}", at - skip);
                    // Its waveform is drawn where it plays, unless the next packet cut
                    // it down to less than a peak's worth.
                    let first = usize::try_from(skip).unwrap_or(0) / PEAK_FRAMES;
                    let shown = usize::try_from(at).unwrap_or(0) / PEAK_FRAMES;
                    if packet.frames as usize >= PEAK_FRAMES
                        && let Some(&p) = shown.checked_sub(first).and_then(|i| cut.peaks.get(i))
                    {
                        prop_assert_eq!(p, peak(n), "packet {}'s peak", n);
                    }
                }
                at += i64::from(packet.frames);
            }
            let wanted = frames(from, to);
            prop_assert!(at - skip >= wanted - 1, "{} short of {wanted}", at - skip);
            prop_assert!(at - skip <= wanted + D as i64 + 1, "{} past {wanted}", at - skip);
            let kept = times.iter().filter(|t| **t >= from && **t < to).count();
            let real = cut.packets.iter().filter(|p| !p.filler).count();
            prop_assert!(real >= kept, "{real} of {kept} in range");
            let peaks = usize::try_from(wanted.max(0)).unwrap_or(0).div_ceil(PEAK_FRAMES);
            prop_assert!(cut.peaks.len().abs_diff(peaks) <= 1, "{} peaks for {peaks}", cut.peaks.len());
        }
    }
}

/// Damaged settings and edit files: every fixture of every version of every
/// schema with values swapped for extremes or the wrong kind, lines lost or
/// repeated, and its version told wrong.
mod damaged_files {
    use glint_core::config::Config;
    use glint_core::edits::EditList;
    use glint_core::presets::Presets;
    use glint_core::profiles::Profiles;
    use glint_core::schema::{Format, Schema, load, to_text};
    use glint_core::sidecar::Sidecar;
    use std::path::PathBuf;

    /// Numbers from a seed, each below its bound.
    fn numbers(mut state: u64) -> impl FnMut(u64) -> u64 {
        move |bound| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound.max(1)
        }
    }

    fn fixture<T: Schema>(version: u32) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/schemas")
            .join(T::NAME)
            .join(format!("v{version}.{}", T::FORMAT.extension()));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// Values a damaged or hand-edited file could hold.
    fn odd_value(format: Format, next: &mut dyn FnMut(u64) -> u64) -> &'static str {
        const BOTH: [&str; 16] = [
            "-1",
            "0",
            "1",
            "65536",
            "4294967296",
            "9223372036854775807",
            "-9223372036854775808",
            "1e308",
            "-1e308",
            "0.5",
            "-0.5",
            "\"\"",
            "\"x\"",
            "true",
            "[]",
            "{}",
        ];
        const TOML: [&str; 4] = ["nan", "inf", "-inf", "[1, 2, 3]"];
        const JSON: [&str; 3] = ["null", "[1, 2, 3]", "{\"a\": 1}"];
        let more: &[&str] = match format {
            Format::Toml => &TOML,
            Format::Json => &JSON,
        };
        let i = next((BOTH.len() + more.len()) as u64) as usize;
        BOTH.get(i).copied().unwrap_or_else(|| more[i - BOTH.len()])
    }

    /// `line` with its value swapped for `value`, if it holds one.
    fn with_value(line: &str, value: &str) -> Option<String> {
        let (key, rest) = line.split_once(['=', ':'])?;
        let comma = if rest.trim_end().ends_with(',') {
            ","
        } else {
            ""
        };
        let rest = rest.trim().trim_end_matches(',');
        if rest.is_empty() || rest == "{" || rest == "[" {
            return None;
        }
        let sep = if line.as_bytes()[key.len()] == b'=' {
            "="
        } else {
            ":"
        };
        Some(format!("{key}{sep} {value}{comma}"))
    }

    /// `text` damaged a few ways.
    fn damage(format: Format, text: &str, newest: u32, next: &mut dyn FnMut(u64) -> u64) -> String {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        for _ in 0..1 + next(4) {
            if lines.is_empty() {
                break;
            }
            let i = next(lines.len() as u64) as usize;
            match next(8) {
                0 => {
                    lines.remove(i);
                }
                1 => {
                    let line = lines[i].clone();
                    lines.insert(i, line);
                }
                2 => {
                    // Its version told wrong: a newer file read as an older one.
                    let version = 1 + next(u64::from(newest));
                    if let Some(at) = lines.iter().position(|l| l.contains("version"))
                        && let Some(line) = with_value(&lines[at], &version.to_string())
                    {
                        lines[at] = line;
                    }
                }
                _ => {
                    if let Some(line) = with_value(&lines[i], odd_value(format, next)) {
                        lines[i] = line;
                    }
                }
            }
        }
        lines.join("\n")
    }

    /// Each damaged file loads or is refused; it never panics, and what loads
    /// saves and loads again.
    fn check<T: Schema>(cases: u32, next: &mut dyn FnMut(u64) -> u64, after: fn(T) -> T) -> u32 {
        let fixtures: Vec<String> = (1..=T::VERSION).map(fixture::<T>).collect();
        let mut loaded = 0;
        for _ in 0..cases {
            let text = &fixtures[next(fixtures.len() as u64) as usize];
            let damaged = damage(T::FORMAT, text, T::VERSION, next);
            let Ok(value) = load::<T>(&damaged) else {
                continue;
            };
            loaded += 1;
            let value = after(value.value);
            let saved = to_text(&value)
                .unwrap_or_else(|e| panic!("{}: {e}\n--- loaded from\n{damaged}", T::NAME));
            if let Err(e) = load::<T>(&saved) {
                panic!(
                    "{}: {e}\n--- saved\n{saved}\n--- loaded from\n{damaged}",
                    T::NAME
                );
            }
        }
        loaded
    }

    fn damaged_files_load_or_are_refused(cases: u32) {
        let mut next = numbers(0x9E37_79B9_7F4A_7C15);
        let loaded = [
            check::<Config>(cases, &mut next, Config::sanitized),
            check::<Profiles>(cases, &mut next, |p| p),
            check::<Presets>(cases, &mut next, |p| p),
            check::<Sidecar>(cases, &mut next, |s| s),
            check::<EditList>(cases, &mut next, |mut e| {
                e.tidy_to(Some(60_000_000));
                e
            }),
        ];
        // Not all refused: the damage reaches the code past parsing.
        assert!(
            loaded.iter().all(|n| *n > cases / 10),
            "{loaded:?} of {cases}"
        );
    }

    #[test]
    fn damaged_files_load_or_are_refused_quickly() {
        damaged_files_load_or_are_refused(400);
    }

    #[test]
    #[ignore = "a stress run: --ignored, in release for speed"]
    fn many_damaged_files_load_or_are_refused() {
        damaged_files_load_or_are_refused(40_000);
    }
}

/// Studio's moves: whatever a drag, resize, stretch, turn or nudge does, from
/// wherever a source was (a damaged file's far-off one too), the placement it
/// keeps is finite, so the profile it is saved in loads again.
mod studio_moves {
    use super::config;
    use glint_core::scene::{Anchor, HEIGHT_RANGE, Placement, PxRect, SAFE_MARGIN};
    use glint_core::studio::{Corner, Targets, drag, place, resize, resize_turned, stretch};
    use proptest::prelude::*;

    fn corner() -> impl Strategy<Value = Corner> {
        prop_oneof![
            Just(Corner::TopLeft),
            Just(Corner::TopRight),
            Just(Corner::BottomLeft),
            Just(Corner::BottomRight),
        ]
    }

    /// An offset as Studio leaves it, or as a damaged file holds it.
    fn offset() -> impl Strategy<Value = f32> {
        prop_oneof![
            8 => -4.0f32..4.0,
            1 => prop::sample::select(vec![f32::MAX, -f32::MAX, 1e30, -1e30]),
        ]
    }

    fn finite(p: &Placement) -> bool {
        [p.x, p.y, p.height, p.width].iter().all(|v| v.is_finite())
    }

    proptest! {
        #![proptest_config(config(4096))]

        #[test]
        fn every_move_keeps_a_finite_placement(
            frame in (16.0f32..8000.0, 16.0f32..4400.0),
            sides in (-1i8..=1, -1i8..=1),
            x in offset(),
            y in offset(),
            height in prop_oneof![8 => 0.0f32..5.0, 1 => Just(f32::MAX)],
            aspect in 0.01f32..10.0,
            moves in prop::collection::vec(
                (0u8..5, corner(), -20_000.0f32..20_000.0, -20_000.0f32..20_000.0, -720.0f32..720.0, any::<bool>()),
                1..6,
            ),
            snap in 0.0f32..16.0,
        ) {
            let mut placement = Placement {
                anchor: Anchor::from_sides(sides.0, sides.1),
                x,
                y,
                height,
                width: 0.0,
            };
            let targets = Targets::new(frame, SAFE_MARGIN * frame.1, &[]);
            let min = HEIGHT_RANGE.0 * frame.1;
            for (kind, corner, dx, dy, degrees, free) in moves {
                let start = placement.rect(frame, aspect);
                let delta = (dx, dy);
                let rect = match kind {
                    0 => drag(start, delta, &targets, snap).0,
                    1 => resize(start, corner, delta, &targets, snap, min).0,
                    2 => stretch(start, corner, delta, &targets, snap, min).0,
                    3 => resize_turned(start, degrees, corner, delta, free, min),
                    _ => PxRect::new(start.x + dx.signum(), start.y + dy.signum(), start.w, start.h),
                };
                placement = place(rect, frame);
                prop_assert!(finite(&placement), "{placement:?} from {start:?} by {kind}");
            }
        }
    }
}
