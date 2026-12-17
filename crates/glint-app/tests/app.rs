//! The app's decisions, pure: messages in, commands out, frames at fixed times.
#![expect(
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    reason = "these tests predate the lean lints: long scripted scenarios that match on a few commands among many"
)]

use glint_app::able::Reads;
use glint_app::app::{
    App, Cmd, FirstRun, Key, Knob, Mods, Msg, OVERLAY_EVENTS, Tab, cue, wipe_length,
};
use glint_app::presence::Slot;
use glint_app::settings::Section;
use glint_app::system::{Dial, Page, Pick};
use glint_app::view::{Layout, Target, view};
use glint_core::clock::Timestamp;
use glint_core::config::{Corner, Panel};
use glint_core::ipc::{Request, Status, Target as Game};
use glint_core::profiles::Profiles;
use glint_core::scene::Kind;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::scene::{Ink, Item, Rect};
use glint_ui::text::Fonts;
use std::time::Duration;

const SIZE: (f64, f64) = (1344.0, 840.0);

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

/// An app with Studio's sources open, as most tests here work in them; see
/// [`closed`] for how it starts.
fn app() -> (App, Tokens) {
    let (mut app, tokens) = closed();
    app.config.window.hidden.clear();
    (app, tokens)
}

/// An app as it starts: Studio's sources closed into their button.
fn closed() -> (App, Tokens) {
    let status = Status {
        target: Some(Game {
            name: "Roblox".into(),
            exe: "RobloxPlayerBeta.exe".into(),
            pid: 1,
        }),
        ..Status::default()
    };
    (
        App::new(
            Some(status),
            Some(Profiles::default()),
            false,
            Timestamp::ZERO,
        ),
        Tokens::builtin(),
    )
}

fn step(app: &mut App, tokens: &Tokens, msg: Msg, now: Timestamp) -> Vec<Cmd> {
    let layout = Layout::new(app, SIZE, tokens);
    app.update(msg, now, &layout, tokens)
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

/// Where an item named `id` is drawn, and how strongly, at `now`.
/// Where each glass or fill named `id` is drawn at `now`.
/// Whether `drawn` is `rest` as a control under the hand is drawn: grown about its
/// middle by at most `motion.touch.lift_px`.
fn lifted(drawn: Rect, rest: Rect, tokens: &Tokens) -> bool {
    let (a, b) = (drawn.center(), rest.center());
    let grown = drawn.w.max(drawn.h) - rest.w.max(rest.h);
    (a.0 - b.0).abs() < 1e-6
        && (a.1 - b.1).abs() < 1e-6
        && (-1e-6..=tokens.motion.touch.lift_px + 1e-6).contains(&grown)
}

fn rects(app: &App, tokens: &Tokens, now: Timestamp, id: &str) -> Vec<Rect> {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
    scene
        .items
        .iter()
        .chain(&scene.backdrop)
        .filter_map(|item| match item {
            Item::Glass { id: i, rect, .. } | Item::Fill { id: i, rect, .. } if *i == id => {
                Some(*rect)
            }
            _ => None,
        })
        .collect()
}

fn find(app: &App, tokens: &Tokens, now: Timestamp, id: &str) -> Vec<(f64, f64)> {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
    scene
        .items
        .iter()
        .chain(&scene.backdrop)
        .filter_map(|item| match item {
            Item::Glass {
                id: i,
                rect,
                opacity,
                ..
            }
            | Item::Fill {
                id: i,
                rect,
                opacity,
                ..
            } if *i == id => Some((rect.x, *opacity)),
            _ => None,
        })
        .collect()
}

/// The runs kept between frames are a memo: a page drawn after every
/// other page, at another scale and in the other theme, is the page drawn by an
/// app that has drawn nothing.
#[test]
fn a_page_drawn_with_kept_runs_is_the_page_drawn_fresh() {
    let draw = |app: &App, tokens: &Tokens, theme: Theme, scale: f32| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, tokens);
        view(app, &layout, at(0), tokens, theme, scale, &mut fonts)
    };
    let pages = [
        (Tab::Studio, Page::General),
        (Tab::Clips, Page::General),
        (Tab::System, Page::General),
        (Tab::System, Page::Video),
        (Tab::System, Page::Encoder),
        (Tab::System, Page::Audio),
    ];
    let (mut warm, tokens) = app();
    for (tab, page) in pages {
        for (other, other_page) in pages {
            (warm.tab, warm.system.page) = (other, other_page);
            draw(&warm, &tokens, Theme::Light, 2.0);
            draw(&warm, &tokens, Theme::Dark, 1.0);
        }
        (warm.tab, warm.system.page) = (tab, page);
        let kept = draw(&warm, &tokens, Theme::Dark, 1.0);
        let (mut fresh, _) = app();
        (fresh.tab, fresh.system.page) = (tab, page);
        let drawn = draw(&fresh, &tokens, Theme::Dark, 1.0);
        assert!(kept == drawn, "{tab:?} {page:?}");
    }
}

#[test]
fn a_keyboard_tab_switch_wipes_quickly_with_a_cue_and_every_frame_is_exact() {
    let (mut app, tokens) = app();
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Digit(3), ctrl()), at(1000));
    assert_eq!(app.tab, Tab::System);
    assert_eq!(cmds, [Cmd::Cue(cue::SELECT)]);
    let length = wipe_length(&tokens, true);
    assert!(length < wipe_length(&tokens, false), "keyboard is faster");

    // Start: Studio's panel fully there; System's not yet (its list's glass, the
    // chosen page's bead).
    let studio = find(&app, &tokens, at(1000), "sources");
    let system = find(&app, &tokens, at(1000), "page chosen");
    assert_eq!(studio.len(), 1);
    assert!((studio[0].1 - 1.0).abs() < 1e-9);
    assert!(system[0].1.abs() < 1e-9);
    // Midway: both, moving apart (Studio left, System from the right).
    let mid = at(1000 + length.as_millis() as u64 / 2);
    let (s, y) = (
        find(&app, &tokens, mid, "sources"),
        find(&app, &tokens, mid, "page chosen"),
    );
    assert!(s[0].1 > 0.0 && s[0].1 < 1.0 && y[0].1 > 0.0 && y[0].1 < 1.0);
    let rest = Layout::new(&app, SIZE, &tokens);
    assert!(
        s[0].0 < rest.studio.list.expect("list").x,
        "Studio leaves to the left"
    );
    assert!(
        y[0].0 > rest.system.sidebar.x,
        "System arrives from the right"
    );
    // After: only System, at rest.
    let end = at(1000 + length.as_millis() as u64 + 1);
    assert!(find(&app, &tokens, end, "layers").is_empty());
    let y = find(&app, &tokens, end, "page chosen");
    assert!((y[0].0 - rest.system.sidebar.x).abs() < 1e-9 && (y[0].1 - 1.0).abs() < 1e-9);
    assert!(!app.animating(&tokens, end));
}

#[test]
fn reduced_motion_wipes_without_travel() {
    let (mut app, tokens) = app();
    app.reduced = true;
    step(&mut app, &tokens, Msg::Key(Key::Digit(3), ctrl()), at(0));
    let mid = at(wipe_length(&tokens, true).as_millis() as u64 / 2);
    let rest = Layout::new(&app, SIZE, &tokens);
    let y = find(&app, &tokens, mid, "page chosen");
    assert!(
        (y[0].0 - rest.system.sidebar.x).abs() < 1e-9,
        "no travel, a fade"
    );
}

/// the tray's Clips in Glint shows Clips as its tab's press does, and on
/// Clips already, nothing changes.
#[test]
fn the_tray_shows_clips_as_its_tab_would() {
    let (mut app, tokens) = app();
    assert_ne!(app.tab, Tab::Clips);
    step(&mut app, &tokens, Msg::Show(Tab::Clips), at(0));
    assert_eq!(app.tab, Tab::Clips);
    assert!(step(&mut app, &tokens, Msg::Show(Tab::Clips), at(1_000)).is_empty());
    assert_eq!(app.tab, Tab::Clips);
}

/// Windows' animation effects are followed while the app runs. Turned
/// off, the next tab switch fades in place; turned on again, the next one
/// travels; the same value again changes nothing.
#[test]
fn reduced_motion_follows_windows_while_the_app_runs() {
    let (mut app, tokens) = app();
    let rest = Layout::new(&app, SIZE, &tokens).system.sidebar.x;
    let half = wipe_length(&tokens, true).as_millis() as u64 / 2;
    let travels = |app: &App, t: u64| {
        let y = find(app, &tokens, at(t + half), "page chosen");
        (y[0].0 - rest).abs() > 1e-9
    };
    assert!(step(&mut app, &tokens, Msg::Reduced(true), at(0)).is_empty());
    assert!(app.reduced);
    step(&mut app, &tokens, Msg::Key(Key::Digit(3), ctrl()), at(0));
    assert!(!travels(&app, 0), "reduced: a fade in place");
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Digit(1), ctrl()),
        at(5_000),
    );
    // The same value again: nothing to do, still reduced.
    assert!(step(&mut app, &tokens, Msg::Reduced(true), at(6_000)).is_empty());
    assert!(app.reduced);
    step(&mut app, &tokens, Msg::Reduced(false), at(10_000));
    assert!(!app.reduced);
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Digit(3), ctrl()),
        at(10_000),
    );
    assert!(travels(&app, 10_000), "motion back: it travels again");
}

#[test]
fn first_run_is_done_by_doing() {
    let tokens = Tokens::builtin();
    let mut app = App::new(None, None, true, Timestamp::ZERO);
    assert_eq!(app.first_run, Some(FirstRun::Hotkey));
    // A letter alone is not a hotkey; with Ctrl+Shift it is.
    assert!(
        step(
            &mut app,
            &tokens,
            Msg::Key(Key::Letter('S'), Mods::default()),
            at(1)
        )
        .is_empty()
    );
    let mods = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    assert_eq!(
        step(&mut app, &tokens, Msg::Key(Key::Letter('S'), mods), at(2)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert_eq!(app.hotkey, "Ctrl+Shift+S");
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Enter, Mods::default()),
        at(3),
    );
    assert!(cmds.contains(&Cmd::SetSaveHotkey("Ctrl+Shift+S".into())));
    assert_eq!(app.first_run, Some(FirstRun::Folder));
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Enter, Mods::default()),
        at(4),
    );
    assert_eq!(cmds, [Cmd::FirstRunDone]);
    assert_eq!(app.first_run, None);
}

/// the pointer's shape says what a press will do: the selected source moves
/// under the cross and resizes on its corners, a source not chosen keeps the arrow,
/// and the cross holds while it is dragged; a typed field takes the I-beam, a menu's
/// field keeps the arrow.
#[test]
fn the_pointer_shows_what_a_press_will_do() {
    use glint_app::field::Field;
    use glint_app::pointer::{Shape, shape};
    let (mut app, tokens) = app();
    let layout = Layout::new(&app, SIZE, &tokens);
    let cam = layout.to_screen(app.studio.layers()[1].dest);
    let (cx, cy) = (cam.x + cam.w / 2.0, cam.y + cam.h / 2.0);
    let here = |app: &App| shape(app, &Layout::new(app, SIZE, &tokens), &tokens);
    step(&mut app, &tokens, Msg::Pointer(cx, cy), at(0));
    assert_eq!(here(&app), Shape::Arrow, "not chosen yet");
    step(&mut app, &tokens, Msg::Press, at(1));
    assert_eq!(here(&app), Shape::Move, "held");
    step(&mut app, &tokens, Msg::Release, at(2));
    assert_eq!(here(&app), Shape::Move, "the selection, under the hand");
    let layout = Layout::new(&app, SIZE, &tokens);
    let cam = layout.to_screen(app.studio.layers()[1].dest);
    step(&mut app, &tokens, Msg::Pointer(cam.x, cam.y), at(3));
    assert_eq!(here(&app), Shape::ResizeNwse);
    step(
        &mut app,
        &tokens,
        Msg::Pointer(cam.x + cam.w, cam.y + cam.h),
        at(4),
    );
    assert_eq!(here(&app), Shape::ResizeNwse);
    step(&mut app, &tokens, Msg::Pointer(cam.x + cam.w, cam.y), at(5));
    assert_eq!(here(&app), Shape::ResizeNesw);
    // System: what is typed takes the I-beam; a menu's field does not.
    let (mut app, tokens) = system();
    let fps = place(&mut app, &tokens, Target::Field(Field::Fps));
    step(&mut app, &tokens, Msg::Pointer(fps.0, fps.1), at(6));
    assert_eq!(here(&app), Shape::Text);
    let encoder = place(&mut app, &tokens, Target::Field(Field::Encoder));
    step(&mut app, &tokens, Msg::Pointer(encoder.0, encoder.1), at(7));
    assert_eq!(here(&app), Shape::Arrow);
}

#[test]
fn dragging_on_the_canvas_sends_the_profile_once_on_drop() {
    let (mut app, tokens) = app();
    let layout = Layout::new(&app, SIZE, &tokens);
    let cam = layout.to_screen(app.studio.layers()[1].dest);
    let (cx, cy) = (cam.x + cam.w / 2.0, cam.y + cam.h / 2.0);
    step(&mut app, &tokens, Msg::Pointer(cx, cy), at(0));
    assert_eq!(app.hover, Target::Canvas);
    assert_eq!(
        step(&mut app, &tokens, Msg::Press, at(1)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert!(
        step(
            &mut app,
            &tokens,
            Msg::Pointer(cx - 200.0, cy - 150.0),
            at(2)
        )
        .is_empty()
    );
    let cmds = step(&mut app, &tokens, Msg::Release, at(3));
    let [Cmd::Ask(Request::SetProfile(profile))] = cmds.as_slice() else {
        panic!("{cmds:?}");
    };
    assert_eq!(
        profile.exe, "RobloxPlayerBeta.exe",
        "the game gets its own profile"
    );
    assert_ne!(
        profile.sources()[1].placement,
        Profiles::default().default.sources()[1].placement
    );
}

/// The canvas answers the hand: the source a press would take is
/// outlined in light and its row lit; pointing at a row outlines its source; the
/// selected one keeps its box instead, and a drag outlines nothing more.
#[test]
fn the_source_under_the_hand_is_outlined_and_its_row_lit_and_the_other_way() {
    let (mut app, tokens) = app();
    let layout = Layout::new(&app, SIZE, &tokens);
    let index = app.studio.layers()[1].index;
    let cam = layout.to_screen(app.studio.layers()[1].dest);
    let (cx, cy) = cam.center();
    let row = layout
        .studio
        .rows
        .iter()
        .find(|r| r.index == index)
        .expect("a row")
        .row;
    // Each looked at once its light has come or gone (it fades as hover
    // does, within the constant tier).
    let outlined = |app: &App, ms: u64| rects(app, &tokens, at(ms + 500), "pointed");
    let lit = |app: &App, ms: u64| rects(app, &tokens, at(ms + 500), "source row").contains(&row);
    step(&mut app, &tokens, Msg::Pointer(cx, cy), at(0));
    assert_eq!(app.pointed, Some(index));
    assert_eq!(outlined(&app, 0).len(), 1);
    assert!(lit(&app, 0), "its row lit as if the pointer were on it");
    step(&mut app, &tokens, Msg::Pointer(1.0, SIZE.1 - 1.0), at(1000));
    assert_eq!(app.pointed, None);
    assert!(outlined(&app, 1000).is_empty() && !lit(&app, 1000));
    // Pointing at its row outlines it on the canvas, where it is drawn.
    let (rx, ry) = row.center();
    step(&mut app, &tokens, Msg::Pointer(rx, ry), at(2000));
    assert_eq!(app.pointed, Some(index));
    let drawn = outlined(&app, 2000);
    assert_eq!(drawn.len(), 1);
    let o = drawn[0];
    assert!(o.x <= cx && cx <= o.x + o.w && o.y <= cy && cy <= o.y + o.h);
    // Selected, it has its box, not the outline.
    step(&mut app, &tokens, Msg::Pointer(cx, cy), at(3000));
    step(&mut app, &tokens, Msg::Press, at(4000));
    assert_eq!(app.studio.selected, Some(index));
    assert!(outlined(&app, 4000).is_empty());
    step(&mut app, &tokens, Msg::Release, at(5000));
    step(&mut app, &tokens, Msg::PointerLeft, at(6000));
    assert_eq!(app.pointed, None);
}

#[test]
fn an_image_picked_is_added_selected_sent_and_loaded() {
    let (mut app, tokens) = app();
    let cmds = step(
        &mut app,
        &tokens,
        Msg::ImagePicked(Some("C:\\art\\logo.gif".into())),
        at(0),
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::SetProfile(p))
        if p.sources().last().is_some_and(|s| s.kind == Kind::Image)))
    );
    assert!(cmds.contains(&Cmd::LoadImage("C:\\art\\logo.gif".into())));
    assert_eq!(app.studio.selected, Some(2));
    assert_eq!(
        app.studio.layers().len(),
        2,
        "no pixels yet, so not laid out"
    );
    let picture = glint_ui::icons::picture(glint_ui::icons::Icon::Image, 40, [255; 4]);
    step(
        &mut app,
        &tokens,
        Msg::Image("C:\\art\\logo.gif".into(), picture),
        at(1),
    );
    assert_eq!(app.studio.layers().len(), 3);
    // Undo takes it away again.
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Letter('Z'), ctrl()), at(2));
    assert!(
        matches!(cmds.as_slice(), [Cmd::Ask(Request::SetProfile(p))] if p.sources().len() == 2)
    );
}

/// The app on the System tab.
fn system() -> (App, Tokens) {
    let (mut app, tokens) = app();
    app.tab = Tab::System;
    (app, tokens)
}

fn click(app: &mut App, tokens: &Tokens, at_px: (f64, f64), now: Timestamp) -> Vec<Cmd> {
    step(app, tokens, Msg::Pointer(at_px.0, at_px.1), now);
    let mut cmds = step(app, tokens, Msg::Press, now);
    cmds.extend(step(app, tokens, Msg::Release, now));
    cmds
}

fn written(cmds: &[Cmd]) -> Vec<glint_core::config::Overlay> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::SetOverlay(o) => Some((**o).clone()),
            _ => None,
        })
        .collect()
}

/// Each text run drawn in `app` at `now`: its id and its words.
fn words(app: &App, tokens: &Tokens, now: Timestamp) -> Vec<(&'static str, String)> {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
    scene
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { id, run, .. } => Some((*id, run.text.clone())),
            _ => None,
        })
        .collect()
}

/// each readout is named on its row in its card; with no figure it is
/// never drawn as 0 or a blank, and the three reasons for none (awaited, nothing
/// measures it, not running) are told apart from each other and from a real zero.
#[test]
fn performance_names_each_readout_and_tells_why_there_is_no_figure() {
    use glint_core::ipc::Perf;
    use glint_ui::strings::{MEASURING as WAIT, UNKNOWN as NONE};
    let (mut app, tokens) = system();
    app.system.page = Page::Performance;
    let shown = |app: &App, ids: &[&str]| -> Vec<String> {
        words(app, &tokens, at(0))
            .into_iter()
            .filter(|(id, _)| ids.contains(id))
            .map(|(_, t)| t)
            .collect()
    };
    let readings = |app: &App| shown(app, &["cost value", "cost waiting", "cost none"]);
    let faint = |app: &App| -> Vec<bool> {
        let l = Layout::new(app, SIZE, &tokens);
        l.system
            .rows
            .iter()
            .map(|r| r.reads == Reads::Inactive)
            .collect()
    };
    assert_eq!(
        shown(&app, &["row name"]),
        [
            "Encoder", "Render", "Encode", "Load", "Dropped", "CPU", "Memory"
        ]
    );
    assert_eq!(Layout::new(&app, SIZE, &tokens).system.cards.len(), 2);
    // A game captured, its first frames not timed yet: capture's readouts await
    // theirs; the service's share, which the machine did not give, has none.
    assert_eq!(readings(&app), [WAIT, WAIT, WAIT, WAIT, WAIT, NONE, NONE]);
    assert!(faint(&app).iter().all(|f| !f));
    // Timed: figures, real zeros among them, each unit after its figure. The
    // encoder's load, read only while the HUD shows, has none.
    let mut status = app.status.clone().expect("a status");
    status.perf = Perf {
        picture_us: 410,
        encode_us: 1250,
        encoder_percent: None,
        dropped: 0,
        cpu_permille: 0,
        memory_mb: 1480,
    };
    app.status = Some(status.clone());
    assert_eq!(
        readings(&app),
        [WAIT, "0.41", "1.25", NONE, "0", "0.0", "1480"]
    );
    assert_eq!(shown(&app, &["cost unit"]), ["ms", "ms", "%", "MB"]);
    // Nothing captured: capture's rows go faint, each a dash; the service's read on.
    status.target = None;
    app.status = Some(status);
    assert_eq!(
        readings(&app),
        [NONE, NONE, NONE, NONE, NONE, "0.0", "1480"]
    );
    assert_eq!(faint(&app), [true, true, true, true, true, false, false]);
    // No service: nothing measures anything, and nothing is faint for it.
    app.status = None;
    assert_eq!(readings(&app), [NONE; 7]);
    assert!(faint(&app).iter().all(|f| !f));
}

/// The middle of event `i`'s switch on the Overlay page.
fn event_switch(layout: &Layout, i: usize) -> (f64, f64) {
    layout
        .system
        .switches
        .iter()
        .find(|(t, _)| *t == Target::Event(i))
        .map(|(_, r)| r.center())
        .expect("each event has a switch")
}

#[test]
fn the_overlay_page_writes_each_change_and_a_slider_once_when_let_go() {
    let (mut app, tokens) = system();
    app.system.page = Page::Overlay;
    let layout = Layout::new(&app, SIZE, &tokens);
    let o = &layout.system.overlay;
    // Every event is a row named for it, with its own switch.
    let names: Vec<&str> = layout.system.rows.iter().map(|r| r.name.as_str()).collect();
    let events: Vec<&str> = names[names.len() - OVERLAY_EVENTS.len()..].to_vec();
    let mut distinct = events.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), OVERLAY_EVENTS.len(), "{events:?}");
    assert!(events.iter().all(|n| !n.is_empty()));
    // An event's switch hides it, and shows it again. The events' card is under
    // the overlay's look: scrolled to, its first row a row below the page's edge.
    let first = layout
        .system
        .switches
        .iter()
        .find(|(t, _)| *t == Target::Event(0))
        .map(|(_, r)| *r)
        .expect("the first event");
    app.system.scroll = first.y - layout.system.view.y - tokens.layout.setting;
    let toggle = event_switch(&Layout::new(&app, SIZE, &tokens), 0);
    let cmds = click(&mut app, &tokens, toggle, at(1));
    assert_eq!(written(&cmds)[0].hidden, [OVERLAY_EVENTS[0]]);
    // A switch's latch, let go.
    assert!(cmds.contains(&Cmd::Cue(cue::OFF)));
    let cmds = click(&mut app, &tokens, toggle, at(2));
    assert!(written(&cmds)[0].hidden.is_empty());
    assert!(cmds.contains(&Cmd::Cue(cue::ON)));
    app.system.scroll = 0.0;
    // A slider follows the pointer and is written once, snapped, where let go.
    let (knob, track) = o.knobs[1];
    assert_eq!(knob, Knob::Seconds);
    let y = track.y + track.h / 2.0;
    step(&mut app, &tokens, Msg::Pointer(track.x, y), at(3));
    assert!(written(&step(&mut app, &tokens, Msg::Press, at(3))).is_empty());
    let mid = track.x + track.w * 0.52;
    assert!(written(&step(&mut app, &tokens, Msg::Pointer(mid, y), at(4))).is_empty());
    let cmds = step(&mut app, &tokens, Msg::Release, at(5));
    let all = written(&cmds);
    assert_eq!(all.len(), 1);
    assert!((all[0].seconds - 5.5).abs() < 1e-6, "{}", all[0].seconds);
    // The preview's quadrants place it; the keys toggle one by one.
    let p = o.preview;
    let cmds = click(&mut app, &tokens, (p.x + 2.0, p.y + 2.0), at(6));
    assert_eq!(written(&cmds)[0].corner, Corner::TopLeft);
    // The interact keys are set by holding them, then Enter.
    click(&mut app, &tokens, o.interact.center(), at(7));
    let held = |ctrl, shift| Mods {
        ctrl,
        shift,
        ..Mods::default()
    };
    step(&mut app, &tokens, Msg::Held(held(true, false)), at(7));
    step(&mut app, &tokens, Msg::Held(held(true, true)), at(7));
    step(&mut app, &tokens, Msg::Held(held(false, true)), at(7));
    step(&mut app, &tokens, Msg::Held(Mods::default()), at(7));
    assert_eq!(app.system.holding.as_deref(), Some("Ctrl+Shift"));
    let cmds = press_key(&mut app, &tokens, Key::Enter, Mods::default(), 8);
    assert_eq!(written(&cmds)[0].interact, "Ctrl+Shift");
    assert_eq!(app.system.holding, None);
    let cmds = click(&mut app, &tokens, o.hud.center(), at(9));
    assert!(written(&cmds)[0].hud);
}

#[test]
fn with_the_overlay_off_its_other_controls_take_nothing() {
    let (mut app, tokens) = system();
    app.system.page = Page::Overlay;
    let layout = Layout::new(&app, SIZE, &tokens);
    let cmds = click(&mut app, &tokens, layout.system.overlay.on.center(), at(1));
    assert!(!written(&cmds)[0].enabled);
    // Off, they stay where they are, faded and disabled: the hand on one
    // lights nothing, and a press there is refused and writes nothing.
    let off = Layout::new(&app, SIZE, &tokens);
    let o = &off.system.overlay;
    assert_eq!(off.hit(o.hud.x + 1.0, o.hud.y + 1.0), Target::Hud);
    let refused = vec![Cmd::Cue(cue::FAILED)];
    assert_eq!(click(&mut app, &tokens, o.hud.center(), at(2)), refused);
    assert_eq!(app.hover, Target::None);
    // Its keycap and sliders too, and the keys pass them all by.
    let (x, y) = o.interact.center();
    assert_eq!(click(&mut app, &tokens, (x, y), at(2)), refused);
    assert_eq!(app.system.holding, None);
    let (knob, track) = o.knobs[0];
    let (x, y) = track.center();
    assert!(matches!(off.hit(x, y), Target::Knob(k, _) if k == knob));
    assert_eq!(click(&mut app, &tokens, (x, y), at(2)), refused);
    app.focus = Some(Target::OverlayOn);
    press_key(&mut app, &tokens, Key::Tab, Mods::default(), 2);
    assert!(
        !matches!(
            app.focus,
            Some(
                Target::Hud
                    | Target::InteractKeys
                    | Target::Knob(..)
                    | Target::Event(_)
                    | Target::Corner(_)
            )
        ),
        "{:?}",
        app.focus
    );
    let cmds = click(&mut app, &tokens, o.on.center(), at(3));
    assert!(written(&cmds)[0].enabled);
}

#[test]
fn the_overlay_canvas_shows_the_overlay_lights_the_sky_and_the_list_glides() {
    use glint_ui::scene::Picture;
    let (mut app, tokens) = system();
    // The list's light glides to a page chosen with the pointer, then rests.
    let layout = Layout::new(&app, SIZE, &tokens);
    let (_, overlay) = *layout
        .system
        .pages
        .iter()
        .find(|(p, _)| *p == Page::Overlay)
        .expect("listed");
    click(&mut app, &tokens, overlay.center(), at(1));
    assert_eq!(app.system.page, Page::Overlay);
    assert!(app.page_pill.moving(&tokens, at(1)));
    assert!(app.animating(&tokens, at(100)));
    app.frame(at(5_000), &tokens);
    assert!(!app.page_pill.moving(&tokens, at(5_000)));
    // The canvas shows the overlay itself, drawn as its window draws it:
    // what is switched on or hidden changes it.
    let shown = |app: &App| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        let scene = view(
            app,
            &layout,
            at(5_000),
            &tokens,
            Theme::Dark,
            1.0,
            &mut fonts,
        );
        scene.items.iter().find_map(|item| match item {
            Item::Image {
                id: "overlay sample",
                picture,
                ..
            } => Some(picture.clone()),
            _ => None,
        })
    };
    let plain = shown(&app).expect("the overlay on the canvas");
    // A still page draws it once: the next frame shows the very same pixels.
    let again = shown(&app).expect("the overlay on the canvas");
    assert!(
        std::sync::Arc::ptr_eq(&plain.bgra, &again.bgra),
        "kept, not drawn again"
    );
    app.overlay.hud = true;
    app.overlay.hidden = vec!["armed".into()];
    let changed = shown(&app).expect("the overlay on the canvas");
    assert_ne!(changed.key, plain.key);
    // The game's frame on it lends the sky its hues; another page gives them back.
    let red = Picture {
        key: 7,
        width: 4,
        height: 4,
        bgra: std::sync::Arc::from([[40u8, 40, 220, 255]; 16].concat()),
    };
    step(
        &mut app,
        &tokens,
        Msg::Reference("RobloxPlayerBeta.exe".into(), Some(red)),
        at(5_001),
    );
    app.frame(at(6_000), &tokens);
    assert!(app.glow.lent(), "the canvas lent the sky its hue");
    app.system.page = Page::General;
    app.frame(at(7_000), &tokens);
    app.frame(at(20_000), &tokens);
    assert!(!app.glow.lent(), "given back");
}

#[test]
fn the_keyboard_walks_the_system_tab_and_moves_the_corner_and_sliders() {
    let (mut app, tokens) = system();
    app.system.page = Page::Overlay;
    app.connected = true;
    let none = Mods::default();
    let key = |app: &mut App, k: Key, n: u64| step(app, &tokens, Msg::Key(k, none), at(n));
    // From the page's entry to the overlay's own switch.
    let layout = Layout::new(&app, SIZE, &tokens);
    let to = layout
        .order
        .iter()
        .position(|(_, t)| *t == Target::OverlayOn)
        .expect("in order");
    for n in 0..=to {
        key(&mut app, Key::Tab, n as u64);
    }
    assert_eq!(app.focus, Some(Target::OverlayOn));
    let cmds = key(&mut app, Key::Enter, 3);
    assert!(!written(&cmds)[0].enabled);
    let cmds = key(&mut app, Key::Enter, 4);
    assert!(written(&cmds)[0].enabled);
    // Shift+Tab goes back to the canvas's play button, then the canvas:
    // arrows move the corner.
    let back = |app: &mut App, n: u64| {
        step(
            app,
            &tokens,
            Msg::Key(
                Key::Tab,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            ),
            at(n),
        )
    };
    back(&mut app, 5);
    assert_eq!(app.focus, Some(Target::PlayOverlay));
    back(&mut app, 6);
    assert!(matches!(app.focus, Some(Target::Corner(_))));
    let cmds = key(&mut app, Key::Left, 20);
    assert_eq!(written(&cmds)[0].corner, Corner::BottomLeft);
    let cmds = key(&mut app, Key::Up, 21);
    assert_eq!(written(&cmds)[0].corner, Corner::TopLeft);
    // On past the play button, the switch, the HUD, the orbit and the interact keycap
    // to the size slider: one step at a time. Convergence, held on by the orbit,
    // takes no focus.
    for n in 0..6 {
        key(&mut app, Key::Tab, 22 + n);
    }
    assert!(matches!(app.focus, Some(Target::Knob(Knob::Size, _))));
    let cmds = key(&mut app, Key::Right, 30);
    assert!((written(&cmds)[0].size - 1.05).abs() < 1e-6);
    // The focus ring is drawn where the focus is, once it has glided there:
    // glacier light standing off the control by space.xs, so it reads apart from a
    // selection on its edge.
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(&app, SIZE, &tokens);
    let scene = view(
        &app,
        &layout,
        at(3_000),
        &tokens,
        Theme::Dark,
        1.0,
        &mut fonts,
    );
    let focus = app.focus.expect("focus");
    let (spot, _) = layout
        .order
        .iter()
        .find(|(_, t)| t.same(focus))
        .expect("spot");
    let s = tokens.space.xs;
    let rings: Vec<_> = scene
        .items
        .iter()
        .filter(|i| i.id() == "focus")
        .map(|i| (i.bounds(), format!("{i:?}")))
        .collect();
    assert!(
        rings.iter().any(|(r, d)| d.contains("Glacier")
            && (r.w - (spot.w + 2.0 * s)).abs() < 1e-6
            && (r.h - (spot.h + 2.0 * s)).abs() < 1e-6),
        "{rings:?} round {spot:?}"
    );
}

/// the canvas's play button plays the overlay live. It sits at the
/// canvas's middle over its quadrants, pinned, after the canvas in the keys' order;
/// a press or Enter asks the service to play it, with no cue of the app's own; a
/// rest names it, from the pointer and from the keys; and with Show off or the
/// service away it asks nothing, refuses with the failed cue and keeps its tip.
#[test]
fn the_overlay_canvas_s_play_button_plays_the_overlay() {
    let (mut app, tokens) = system();
    app.system.page = Page::Overlay;
    app.connected = true;
    let none = Mods::default();
    let delay = tokens.beats(tokens.tooltip.delay_beats).as_millis() as u64;
    let layout = Layout::new(&app, SIZE, &tokens);
    let (canvas, play) = (layout.system.overlay.preview, layout.system.overlay.play);
    let (x, y) = play.center();
    assert!((x - canvas.center().0).abs() < 1e-9 && (y - canvas.center().1).abs() < 1e-9);
    assert!((play.w - tokens.layout.hit).abs() < 1e-9);
    assert_eq!(layout.hit(x, y), Target::PlayOverlay);
    // The quadrants round it still pick the corner.
    assert!(matches!(
        layout.hit(x - play.w, y - play.h),
        Target::Corner(_)
    ));
    let order: Vec<Target> = layout.order.iter().map(|(_, t)| *t).collect();
    let at_canvas = order
        .iter()
        .position(|t| matches!(t, Target::Corner(_)))
        .expect("the canvas");
    assert_eq!(
        order[at_canvas + 1..at_canvas + 3],
        [Target::PlayOverlay, Target::OverlayOn]
    );
    // Scrolled, it stays with the canvas.
    app.system.scroll = 200.0;
    let scrolled = Layout::new(&app, SIZE, &tokens);
    assert_eq!(scrolled.system.overlay.play, play);
    assert_eq!(scrolled.hit(x, y), Target::PlayOverlay);
    app.system.scroll = 0.0;
    // The pointer resting on it names it.
    step(&mut app, &tokens, Msg::Pointer(x, y), at(1));
    assert!(tips(&app, &tokens, at(1 + delay / 2)).is_empty(), "not yet");
    assert_eq!(tips(&app, &tokens, at(1 + delay + 500)), ["Preview"]);
    // A press asks the service to play it; the overlay's own cue is the first heard.
    let cmds = click(&mut app, &tokens, (x, y), at(2_000));
    assert_eq!(cmds, vec![Cmd::Ask(Request::PreviewOverlay)]);
    // The keys: from the canvas, Tab comes to it and Enter plays it; resting there
    // names it under it, the pointer elsewhere.
    step(&mut app, &tokens, Msg::PointerLeft, at(3_000));
    app.focus = Some(Target::Corner(app.overlay.corner));
    press_key(&mut app, &tokens, Key::Tab, none, 5_000);
    assert_eq!(app.focus, Some(Target::PlayOverlay));
    assert!(
        tips(&app, &tokens, at(5_000 + delay / 2)).is_empty(),
        "not yet"
    );
    let shown = at(5_000 + delay + 500);
    assert_eq!(tips(&app, &tokens, shown), ["Preview"]);
    let tip = rects(&app, &tokens, shown, "tooltip")[0];
    assert!((tip.center().0 - x).abs() < play.w, "{tip:?} {play:?}");
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, 7_000);
    assert_eq!(cmds, vec![Cmd::Ask(Request::PreviewOverlay)]);
    // Show off: it asks nothing, refuses with the failed cue, takes no hover and
    // keeps its tip; the keys pass it by.
    let refused = vec![Cmd::Cue(cue::FAILED)];
    app.focus = None;
    app.overlay.enabled = false;
    let (sx, sy) = layout.system.overlay.on.center();
    step(&mut app, &tokens, Msg::Pointer(sx, sy), at(7_500));
    step(&mut app, &tokens, Msg::Pointer(x, y), at(8_000));
    assert_eq!(app.hover, Target::None);
    assert_eq!(tips(&app, &tokens, at(8_000 + delay + 500)), ["Preview"]);
    assert_eq!(click(&mut app, &tokens, (x, y), at(9_000)), refused);
    // The service away: the same, Show on.
    app.overlay.enabled = true;
    app.connected = false;
    step(&mut app, &tokens, Msg::PointerLeft, at(10_000));
    assert_eq!(click(&mut app, &tokens, (x, y), at(10_100)), refused);
    app.focus = Some(Target::Corner(app.overlay.corner));
    press_key(&mut app, &tokens, Key::Tab, none, 11_000);
    assert_eq!(app.focus, Some(Target::OverlayOn));
}

// ---- System ----------------------------------------------------------------------

/// The sections a step wrote.
fn sections(cmds: &[Cmd]) -> Vec<Section> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::SetSection(s) => Some((**s).clone()),
            _ => None,
        })
        .collect()
}

/// Where `target` is, on whichever settings page holds it (that page is shown).
fn place(app: &mut App, tokens: &Tokens, target: Target) -> (f64, f64) {
    let pages = std::iter::once(app.system.page).chain(Page::ALL);
    for page in pages.collect::<Vec<_>>() {
        app.system.page = page;
        let layout = Layout::new(app, SIZE, tokens);
        if let Some((r, _)) = layout.order.iter().find(|(_, t)| t.same(target)) {
            return r.center();
        }
    }
    panic!("{target:?} is on no page")
}

fn press_key(app: &mut App, tokens: &Tokens, key: Key, mods: Mods, n: u64) -> Vec<Cmd> {
    step(app, tokens, Msg::Key(key, mods), at(n))
}

#[test]
fn a_hotkey_is_set_by_pressing_it_and_kept_with_enter() {
    let (mut app, tokens) = system();
    let none = Mods::default();
    // The marker's keycap: what is pressed shows; Ctrl+1 is taken, not a tab switch.
    let cap = place(&mut app, &tokens, Target::Bind(2));
    assert!(click(&mut app, &tokens, cap, at(1)).is_empty());
    assert_eq!(app.system.binding, Some((2, "Alt+F9".into())));
    press_key(&mut app, &tokens, Key::Digit(1), ctrl(), 2);
    assert_eq!(app.tab, Tab::System);
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, 3);
    assert_eq!(app.system.binding, None);
    match sections(&cmds).as_slice() {
        [Section::Hotkeys(h)] => assert_eq!(h.marker, "Ctrl+1"),
        other => panic!("{other:?}"),
    }
    assert!(cmds.contains(&Cmd::Cue(cue::CONFIRM)));
    // Escape leaves it as it was; Backspace then Enter turns it off.
    click(&mut app, &tokens, cap, at(4));
    press_key(&mut app, &tokens, Key::F(5), none, 5);
    assert!(press_key(&mut app, &tokens, Key::Escape, none, 6).is_empty());
    assert_eq!(app.config.hotkeys.marker, "Ctrl+1");
    click(&mut app, &tokens, cap, at(7));
    press_key(&mut app, &tokens, Key::Backspace, none, 8);
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, 9);
    assert!(matches!(sections(&cmds).as_slice(), [Section::Hotkeys(h)] if h.marker.is_empty()));
    // A press elsewhere leaves a hotkey being set as it was.
    let save = place(&mut app, &tokens, Target::Bind(0));
    click(&mut app, &tokens, save, at(10));
    press_key(&mut app, &tokens, Key::F(6), none, 11);
    let length = place(&mut app, &tokens, Target::Length(1));
    click(&mut app, &tokens, length, at(12));
    assert_eq!(app.system.binding, None);
    assert_eq!(app.config.hotkeys.save, "Alt+F10");
}

#[test]
fn a_save_length_steps_on_a_click_and_with_the_arrows_within_the_buffer() {
    let (mut app, tokens) = system();
    let chip = place(&mut app, &tokens, Target::Length(0));
    let cmds = click(&mut app, &tokens, chip, at(1));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Save(s)] if s.seconds == 45));
    app.focus = Some(Target::Length(0));
    let cmds = press_key(&mut app, &tokens, Key::Left, Mods::default(), 2);
    assert!(matches!(sections(&cmds).as_slice(), [Section::Save(s)] if s.seconds == 30));
    // A shorter buffer caps the saves without rewriting them, so passing through
    // a short one on the way to a longer one loses nothing. The keys
    // act on the dial on its page, shown.
    place(&mut app, &tokens, Target::Dial(Dial::Buffer, 0.0));
    app.focus = Some(Target::Dial(Dial::Buffer, 0.0));
    for n in 0..20 {
        press_key(&mut app, &tokens, Key::Left, Mods::default(), 3 + n);
    }
    assert_eq!(app.config.buffer.seconds, 5);
    let cmds = press_key(&mut app, &tokens, Key::Right, Mods::default(), 30);
    match sections(&cmds).as_slice() {
        [Section::Buffer(b)] => assert_eq!(b.seconds, 10),
        other => panic!("{other:?}"),
    }
    let saves = app.config.saves();
    assert_eq!((saves.seconds, saves.secondary_seconds), (10, 10));
    for n in 0..4 {
        press_key(&mut app, &tokens, Key::Right, Mods::default(), 31 + n);
    }
    assert_eq!(app.config.buffer.seconds, 30);
    let saves = app.config.saves();
    assert_eq!((saves.seconds, saves.secondary_seconds), (30, 30));
    // Stepping a capped length steps from what it shows, on its page.
    place(&mut app, &tokens, Target::Length(1));
    app.focus = Some(Target::Length(1));
    let cmds = press_key(&mut app, &tokens, Key::Left, Mods::default(), 40);
    assert!(matches!(sections(&cmds).as_slice(), [Section::Save(s)] if s.secondary_seconds == 20));
}

#[test]
fn a_track_switches_and_its_gain_is_written_once_when_let_go() {
    let (mut app, tokens) = system();
    app.system.page = Page::Audio;
    let layout = Layout::new(&app, SIZE, &tokens);
    let mic = layout.system.tracks[1];
    let y = mic.dial.y + mic.dial.h / 2.0;
    step(&mut app, &tokens, Msg::Pointer(mic.dial.x, y), at(1));
    assert!(sections(&step(&mut app, &tokens, Msg::Press, at(1))).is_empty());
    let right = mic.dial.x + mic.dial.w;
    assert!(sections(&step(&mut app, &tokens, Msg::Pointer(right, y), at(2))).is_empty());
    let cmds = step(&mut app, &tokens, Msg::Release, at(3));
    match sections(&cmds).as_slice() {
        [Section::Audio(a)] => assert!((a.mic.gain - 4.0).abs() < 1e-6, "{}", a.mic.gain),
        other => panic!("{other:?}"),
    }
    // Off, the track's slider is faded and disabled: a press on it is
    // refused and moves nothing.
    let switch = place(&mut app, &tokens, Target::TrackOn(1));
    let cmds = click(&mut app, &tokens, switch, at(4));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Audio(a)] if !a.mic.enabled));
    let off = Layout::new(&app, SIZE, &tokens);
    assert!(matches!(
        off.hit(mic.dial.x + 4.0, y),
        Target::Dial(Dial::Gain(1), _)
    ));
    step(&mut app, &tokens, Msg::Pointer(mic.dial.x + 4.0, y), at(5));
    assert_eq!(app.hover, Target::None);
    assert_eq!(
        step(&mut app, &tokens, Msg::Press, at(5)),
        [Cmd::Cue(cue::FAILED)]
    );
    assert!(sections(&step(&mut app, &tokens, Msg::Pointer(right, y), at(6))).is_empty());
    assert!(sections(&step(&mut app, &tokens, Msg::Release, at(7))).is_empty());
}

#[test]
fn programs_are_picked_for_tracks_and_lists_once_each_and_taken_away() {
    let (mut app, tokens) = system();
    let add = place(&mut app, &tokens, Target::AddApp);
    assert_eq!(
        click(&mut app, &tokens, add, at(1)),
        [Cmd::PickExe(Pick::AppTrack)]
    );
    let picked = |p: &str| Some(p.to_owned());
    let cmds = step(
        &mut app,
        &tokens,
        Msg::ExePicked(Pick::AppTrack, picked(r"C:\Apps\Discord\Discord.exe")),
        at(2),
    );
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Audio(a)] if a.apps[0].exe == "Discord.exe")
    );
    // The same program again (any case), or none: nothing.
    let again = Msg::ExePicked(Pick::AppTrack, picked(r"D:\discord.EXE"));
    assert!(step(&mut app, &tokens, again, at(3)).is_empty());
    assert!(
        step(
            &mut app,
            &tokens,
            Msg::ExePicked(Pick::AppTrack, None),
            at(4)
        )
        .is_empty()
    );
    // Its row has its own slider and a way out.
    let drop = place(&mut app, &tokens, Target::DropApp(2));
    let cmds = click(&mut app, &tokens, drop, at(5));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Audio(a)] if a.apps.is_empty()));
    assert!(cmds.contains(&Cmd::Cue(cue::DELETE)));
    // The never-armed list.
    let add = place(&mut app, &tokens, Target::AddGame(1));
    assert_eq!(
        click(&mut app, &tokens, add, at(6)),
        [Cmd::PickExe(Pick::Games(1))]
    );
    let cmds = step(
        &mut app,
        &tokens,
        Msg::ExePicked(Pick::Games(1), picked(r"C:\Launcher\Launcher.exe")),
        at(7),
    );
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Games(g)] if g.ignore == ["Launcher.exe"])
    );
    let drop = place(&mut app, &tokens, Target::DropGame(1, 0));
    let cmds = click(&mut app, &tokens, drop, at(8));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Games(g)] if g.ignore.is_empty()));

    // The games captured by their display: the service keeps them.
    let add = place(&mut app, &tokens, Target::AddGame(2));
    assert_eq!(
        click(&mut app, &tokens, add, at(9)),
        [Cmd::PickExe(Pick::Games(2))]
    );
    let cmds = step(
        &mut app,
        &tokens,
        Msg::ExePicked(Pick::Games(2), picked(r"C:\Games\Fortress.exe")),
        at(10),
    );
    let ask = |exe: &str, display| {
        Cmd::Ask(glint_core::ipc::Request::CaptureByDisplay {
            exe: exe.into(),
            display,
        })
    };
    assert_eq!(cmds, [ask("Fortress.exe", true), Cmd::Cue(cue::CONFIRM)]);
    assert!(sections(&cmds).is_empty(), "not the config's");
    let again = Msg::ExePicked(Pick::Games(2), picked(r"D:\fortress.EXE"));
    assert!(
        step(&mut app, &tokens, again, at(11)).is_empty(),
        "listed once"
    );
    let drop = place(&mut app, &tokens, Target::DropGame(2, 0));
    let cmds = click(&mut app, &tokens, drop, at(12));
    assert_eq!(cmds, [ask("Fortress.exe", false), Cmd::Cue(cue::DELETE)]);
    assert!(app.profiles.as_ref().is_some_and(|p| p.display.is_empty()));
}

#[test]
fn clean_up_is_picked_from_its_menu_and_a_click_outside_closes_it() {
    use glint_app::field::Field;
    let (mut app, tokens) = system();
    // Its limits wait while it is off.
    app.config.storage.clean = true;
    let field = place(&mut app, &tokens, Target::Field(Field::Clean));
    assert_eq!(
        click(&mut app, &tokens, field, at(1)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert!(
        app.menu
            .is_some_and(|m| m.field == Field::Clean && m.at == 3),
        "on 90 days, the default"
    );
    // The menu's entries are over everything; 30 days is the third.
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), 5);
    let cmds = click(&mut app, &tokens, menu.items[2].center(), at(2));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Storage(s)] if s.clean_after_days == 30)
    );
    assert!(app.menu.is_none());
    // Open again: a click anywhere else closes it and does nothing more.
    click(&mut app, &tokens, field, at(3));
    let elsewhere = place(&mut app, &tokens, Target::Folder);
    assert!(click(&mut app, &tokens, elsewhere, at(4)).is_empty());
    assert!(app.menu.is_none());
    // The keyboard: Space opens it, arrows walk it, Enter picks, Escape closes.
    app.focus = Some(Target::Field(Field::Clean));
    let none = Mods::default();
    press_key(&mut app, &tokens, Key::Space, none, 5);
    assert_eq!(app.menu.map(|m| m.at), Some(2));
    press_key(&mut app, &tokens, Key::Up, none, 6);
    press_key(&mut app, &tokens, Key::Up, none, 7);
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, 8);
    assert!(matches!(sections(&cmds).as_slice(), [Section::Storage(s)] if s.clean_after_days == 0));
    press_key(&mut app, &tokens, Key::Space, none, 9);
    assert!(press_key(&mut app, &tokens, Key::Escape, none, 10).is_empty());
    assert!(app.menu.is_none());
}

/// the clean-up is a switch; its limits wait while it is off, and its
/// size limit is picked as its age is.
#[test]
fn clean_up_is_switched_on_and_its_size_limit_is_picked() {
    use glint_app::field::Field;
    let (mut app, tokens) = system();
    assert!(!app.config.storage.clean);
    let switch = place(&mut app, &tokens, Target::CleanUp);
    let cmds = click(&mut app, &tokens, switch, at(1));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Storage(s)] if s.clean));
    let field = place(&mut app, &tokens, Target::Field(Field::CleanSize));
    click(&mut app, &tokens, field, at(2));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), 7);
    // Off, 25, 50, 100 GB: the fourth.
    let cmds = click(&mut app, &tokens, menu.items[3].center(), at(3));
    assert!(matches!(
        sections(&cmds).as_slice(),
        [Section::Storage(s)] if s.clean && s.clean_over_gb == 100 && s.cap_bytes() == 100 << 30
    ));
    let cmds = click(&mut app, &tokens, switch, at(4));
    assert!(matches!(
        sections(&cmds).as_slice(),
        [Section::Storage(s)] if !s.clean && s.clean_over_gb == 100 && s.cap_bytes() == 0
    ));
}

#[test]
fn a_typed_field_takes_digits_and_keeps_them_pulled_into_range() {
    use glint_app::field::Field;
    let (mut app, tokens) = system();
    let none = Mods::default();
    let fps = place(&mut app, &tokens, Target::Field(Field::Fps));
    assert!(click(&mut app, &tokens, fps, at(1)).is_empty());
    assert!(
        app.typing
            .as_ref()
            .is_some_and(|t| t.fresh && t.text == "60")
    );
    step(&mut app, &tokens, Msg::Text("75".into()), at(2));
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, 3);
    assert!(matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.fps == 75));
    // Too high is pulled into range; a click elsewhere keeps what was typed.
    click(&mut app, &tokens, fps, at(4));
    step(&mut app, &tokens, Msg::Text("999".into()), at(5));
    let cursor = place(&mut app, &tokens, Target::Cursor);
    let cmds = click(&mut app, &tokens, cursor, at(6));
    match sections(&cmds).as_slice() {
        [Section::Encode(e), Section::Capture(c)] => assert_eq!((e.fps, c.cursor), (360, false)),
        other => panic!("{other:?}"),
    }
    // Escape leaves it as it was; Up raises it to the next preset and writes it.
    click(&mut app, &tokens, fps, at(7));
    step(&mut app, &tokens, Msg::Text("30".into()), at(8));
    assert!(press_key(&mut app, &tokens, Key::Escape, none, 9).is_empty());
    assert_eq!(app.config.encode.fps, 360);
    app.config.encode.fps = 60;
    app.focus = Some(Target::Field(Field::Fps));
    let cmds = press_key(&mut app, &tokens, Key::Up, none, 10);
    assert!(matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.fps == 90));
    // Digits typed on a focused field start a new value.
    step(&mut app, &tokens, Msg::Text("1".into()), at(11));
    step(&mut app, &tokens, Msg::Text("44".into()), at(12));
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, 13);
    assert!(matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.fps == 144));
}

/// a switch answers with its own latch: rising as it turns on, falling as
/// it turns off, by a press or Enter; a choice that is not a switch keeps the select
/// tick.
#[test]
fn a_switch_sounds_its_latch_on_and_off() {
    let (mut app, tokens) = system();
    let cursor = place(&mut app, &tokens, Target::Cursor);
    let was = app.config.capture.cursor;
    let cue = |cmds: &[Cmd]| {
        cmds.iter()
            .find_map(|c| match c {
                Cmd::Cue(name) => Some(*name),
                _ => None,
            })
            .expect("a cue")
    };
    let first = click(&mut app, &tokens, cursor, at(1));
    assert_eq!(cue(&first), if was { cue::OFF } else { cue::ON });
    let second = click(&mut app, &tokens, cursor, at(2));
    assert_eq!(cue(&second), if was { cue::ON } else { cue::OFF });
    assert_eq!(app.config.capture.cursor, was);
    // Enter on the focused switch is the same press.
    app.focus = Some(Target::Cursor);
    let cmds = press_key(&mut app, &tokens, Key::Enter, Mods::default(), 3);
    assert_eq!(cue(&cmds), if was { cue::OFF } else { cue::ON });
}

/// the downscale filter is picked from its menu on the Video page,
/// in order: bilinear, bicubic, Lanczos, area.
#[test]
fn the_video_page_picks_the_downscale_filter() {
    use glint_app::field::Field;
    use glint_core::config::ScaleFilter;
    let (mut app, tokens) = system();
    let filter = place(&mut app, &tokens, Target::Field(Field::Filter));
    assert_eq!(app.system.page, Page::Video);
    click(&mut app, &tokens, filter, at(1));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), ScaleFilter::ALL.len());
    let cmds = click(&mut app, &tokens, menu.items[2].center(), at(2));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.filter == ScaleFilter::Lanczos)
    );
}

/// choosing another part of a segmented control sets its drop off: it
/// stretches from the part it was on toward the new one, and rests there.
#[test]
fn a_segment_chosen_stretches_its_drop_across() {
    use glint_app::liquid::Drop;
    use glint_core::config::CaptureMode;
    let (mut app, tokens) = system();
    let monitor = place(&mut app, &tokens, Target::Mode(CaptureMode::Monitor));
    // The control is seen once, on the part it has, before anything is chosen.
    step(&mut app, &tokens, Msg::Pointer(monitor.0, monitor.1), at(1));
    click(&mut app, &tokens, monitor, at(2));
    assert_eq!(app.config.capture.mode, CaptureMode::Monitor);
    let key = Target::Mode(CaptureMode::Window);
    let Drop::Span(back, front) = app.segmented.drop(
        key,
        1,
        at(2) + std::time::Duration::from_millis(25),
        &tokens,
    ) else {
        panic!("a span");
    };
    assert!(back < front && back < 1.0 && front > 0.0, "{back} {front}");
    let later = at(2) + std::time::Duration::from_secs(2);
    assert_eq!(
        app.segmented.drop(key, 1, later, &tokens),
        Drop::Span(1.0, 1.0)
    );
}

/// a setting that shows something else than its default is marked at
/// its row's left; a press on the mark (or Enter on it) puts it back, written as
/// its control writes it, with one cue. A default config marks nothing.
#[test]
fn a_changed_setting_is_marked_and_its_mark_puts_it_back() {
    use glint_app::field::Field;
    use glint_core::config::{CaptureMode, Config};
    // As it starts (`system()` opens Studio's sources, which is a change).
    let (mut app, tokens) = closed();
    app.tab = Tab::System;
    for page in Page::ALL {
        app.system.page = page;
        let l = Layout::new(&app, SIZE, &tokens);
        assert!(l.system.marks.is_empty(), "{page:?} marks a default");
    }
    // A field, a switch and a segment changed.
    app.config.encode.bitrate_kbps = 24_000;
    app.config.capture.cursor = false;
    app.config.capture.mode = CaptureMode::Monitor;
    let bitrate = place(&mut app, &tokens, Target::Field(Field::Bitrate));
    let l = Layout::new(&app, SIZE, &tokens);
    let marked = |l: &Layout, target: Target| {
        l.system
            .marks
            .iter()
            .position(|m| m.targets.iter().any(|t| t.same(target)))
    };
    let i = marked(&l, Target::Field(Field::Bitrate)).expect("bitrate marked");
    let mark = l.system.marks[i].clone();
    assert!(mark.rect.x + mark.rect.w <= bitrate.0, "at the row's left");
    assert!(!rects(&app, &tokens, at(1), "changed").is_empty());
    // Under the pointer it is the glyph that puts it back.
    let (mx, my) = mark.rect.center();
    step(&mut app, &tokens, Msg::Pointer(mx, my), at(1));
    assert_eq!(app.hover, Target::Reset(i));
    let cmds = click(&mut app, &tokens, (mx, my), at(2));
    assert_eq!(
        app.config.encode.bitrate_kbps,
        Config::default().encode.bitrate_kbps
    );
    assert!(
        sections(&cmds)
            .iter()
            .any(|s| matches!(s, Section::Encode(e) if e.bitrate_kbps == Config::default().encode.bitrate_kbps)),
        "{cmds:?}"
    );
    let cues = cmds.iter().filter(|c| matches!(c, Cmd::Cue(_))).count();
    assert_eq!(cues, 1);
    let l = Layout::new(&app, SIZE, &tokens);
    assert_eq!(marked(&l, Target::Field(Field::Bitrate)), None, "gone");
    // From the keyboard: the mark comes just before its row's first control, and
    // Enter on it puts the segment back; the keyboard goes on to the control.
    let monitor = Target::Mode(CaptureMode::Monitor);
    place(&mut app, &tokens, monitor);
    let l = Layout::new(&app, SIZE, &tokens);
    let i = marked(&l, monitor).expect("capture mode marked");
    let at_mark = l
        .order
        .iter()
        .position(|(_, t)| *t == Target::Reset(i))
        .expect("in order");
    let first = l.system.marks[i].targets[0];
    assert!(l.order[at_mark + 1].1.same(first));
    app.focus = Some(Target::Reset(i));
    press_key(&mut app, &tokens, Key::Enter, Mods::default(), 3);
    assert_eq!(app.config.capture.mode, CaptureMode::Window);
    assert_eq!(app.focus, Some(first));
    // The switch, on the same page or another, still marked until pressed back.
    place(&mut app, &tokens, Target::Cursor);
    let l = Layout::new(&app, SIZE, &tokens);
    let i = marked(&l, Target::Cursor).expect("cursor marked");
    let (mx, my) = l.system.marks[i].rect.center();
    click(&mut app, &tokens, (mx, my), at(4));
    assert!(app.config.capture.cursor);
}

/// the color space and range are picked from their menus on the
/// Video page, each in its order, and written to the encode section.
#[test]
fn the_video_page_picks_the_color_space_and_range() {
    use glint_app::field::Field;
    use glint_core::media::{ColorRange, ColorSpace};
    let (mut app, tokens) = system();
    let space = place(&mut app, &tokens, Target::Field(Field::ColorSpace));
    assert_eq!(app.system.page, Page::Video);
    click(&mut app, &tokens, space, at(1));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), ColorSpace::ALL.len());
    let at_srgb = ColorSpace::ALL
        .iter()
        .position(|c| *c == ColorSpace::Srgb)
        .unwrap();
    let cmds = click(&mut app, &tokens, menu.items[at_srgb].center(), at(2));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.color_space == ColorSpace::Srgb)
    );
    let range = place(&mut app, &tokens, Target::Field(Field::ColorRange));
    click(&mut app, &tokens, range, at(3));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), ColorRange::ALL.len());
    let at_full = ColorRange::ALL
        .iter()
        .position(|c| *c == ColorRange::Full)
        .unwrap();
    let cmds = click(&mut app, &tokens, menu.items[at_full].center(), at(4));
    assert!(matches!(
        sections(&cmds).as_slice(),
        [Section::Encode(e)] if e.color_range == ColorRange::Full && e.color_space == ColorSpace::Srgb
    ));
}

/// each rate control shows what it reads; the preset and the
/// H.264 profile are picked from menus; psycho-visual tuning is a switch, shown
/// where it applies. Each writes the encode section. QVBR and look-ahead show only
/// once the encoder can read ahead; until then a config holding QVBR shows VBR.
#[test]
fn the_encoder_page_offers_the_encoder_s_depth_where_it_applies() {
    use glint_app::field::Field;
    use glint_core::config::{PRE_ANALYSIS, Preset, Profile};
    use glint_core::media::{Codec, RateControl};
    let (mut app, tokens) = system();
    let shows = |app: &App, target: Target| {
        Layout::new(app, SIZE, &tokens)
            .order
            .iter()
            .any(|(_, t)| t.same(target))
    };
    let field = |f: Field| Target::Field(f);
    // CBR, HEVC: no max bitrate, quality, profile or look-ahead.
    let vbr = place(&mut app, &tokens, Target::Rate(RateControl::Vbr));
    assert!(!shows(&app, field(Field::MaxBitrate)));
    assert!(!shows(&app, field(Field::Profile)));
    assert!(!shows(&app, Target::Lookahead));
    assert!(shows(&app, Target::PsychoVisual));
    assert_eq!(shows(&app, Target::Rate(RateControl::Qvbr)), PRE_ANALYSIS);
    let cmds = click(&mut app, &tokens, vbr, at(1));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.rate_control == RateControl::Vbr)
    );
    for f in [Field::Bitrate, Field::MaxBitrate] {
        assert!(shows(&app, field(f)), "{f:?}");
    }
    assert!(!shows(&app, field(Field::Quality)));
    assert_eq!(shows(&app, Target::Lookahead), PRE_ANALYSIS);
    // A config holding QVBR, from a build that offered it, shows what runs.
    app.config.encode.rate_control = RateControl::Qvbr;
    assert_eq!(shows(&app, field(Field::Quality)), PRE_ANALYSIS);
    assert!(shows(&app, field(Field::MaxBitrate)));
    app.config.encode.rate_control = RateControl::Vbr;
    // Psycho-visual tuning switches.
    let psycho = place(&mut app, &tokens, Target::PsychoVisual);
    let cmds = click(&mut app, &tokens, psycho, at(3));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if !e.psycho_visual));
    // The preset from its menu, in order: Speed, Balanced, Quality, High quality.
    let preset = place(&mut app, &tokens, field(Field::Preset));
    click(&mut app, &tokens, preset, at(4));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), Preset::ALL.len());
    let cmds = click(&mut app, &tokens, menu.items[3].center(), at(5));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.preset == Preset::HighQuality)
    );
    // H.264 brings its profile.
    app.config.encode.codec = Codec::H264;
    let profile = place(&mut app, &tokens, field(Field::Profile));
    click(&mut app, &tokens, profile, at(6));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    let cmds = click(&mut app, &tokens, menu.items[2].center(), at(7));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.profile == Profile::High)
    );
    // CQP: neither look-ahead nor psycho-visual tuning.
    let cqp = place(&mut app, &tokens, Target::Rate(RateControl::Cqp));
    click(&mut app, &tokens, cqp, at(8));
    assert!(!shows(&app, Target::Lookahead));
    assert!(!shows(&app, Target::PsychoVisual));
}

#[test]
fn the_encoder_page_shows_qp_for_cqp_and_the_video_page_sets_the_capture() {
    use glint_app::field::Field;
    use glint_core::config::CaptureMode;
    use glint_core::media::RateControl;
    let (mut app, tokens) = system();
    let cqp = place(&mut app, &tokens, Target::Rate(RateControl::Cqp));
    let shows = |app: &App, field: Field| {
        Layout::new(app, SIZE, &tokens)
            .system
            .field(field)
            .is_some()
    };
    assert!(shows(&app, Field::Bitrate) && !shows(&app, Field::Qp));
    let cmds = click(&mut app, &tokens, cqp, at(1));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.rate_control == RateControl::Cqp)
    );
    assert!(!shows(&app, Field::Bitrate) && shows(&app, Field::Qp));
    // The codec is picked from its menu.
    let codec = place(&mut app, &tokens, Target::Field(Field::Codec));
    click(&mut app, &tokens, codec, at(2));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    let cmds = click(&mut app, &tokens, menu.items[2].center(), at(3));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.codec == glint_core::media::Codec::Av1)
    );
    // The monitor, and the resolution from its chevron's menu.
    let monitor = place(&mut app, &tokens, Target::Mode(CaptureMode::Monitor));
    let cmds = click(&mut app, &tokens, monitor, at(4));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Capture(c)] if c.mode == CaptureMode::Monitor)
    );
    // Desktop capture, off until switched on.
    assert!(!app.config.capture.desktop);
    let desktop = place(&mut app, &tokens, Target::Desktop);
    let cmds = click(&mut app, &tokens, desktop, at(4));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Capture(c)] if c.desktop));
    let l = Layout::new(&app, SIZE, &tokens);
    let height = l.system.field(Field::Height).expect("on the page");
    let chevron = (height.x + height.w - 4.0, height.y + height.h / 2.0);
    assert_eq!(l.hit(chevron.0, chevron.1), Target::Open(Field::Height));
    click(&mut app, &tokens, chevron, at(5));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    let p1080 = Field::Height
        .presets()
        .iter()
        .position(|h| *h == 1080.0)
        .expect("offered");
    let cmds = click(&mut app, &tokens, menu.items[p1080].center(), at(6));
    assert!(matches!(sections(&cmds).as_slice(), [Section::Encode(e)] if e.height == 1080));
    assert_eq!(app.studio.config_height, 1080, "Studio's frame follows");
}

#[test]
fn the_encoder_menu_lists_the_machines_encoders_and_the_software_one_records_h264() {
    use glint_app::field::Field;
    use glint_core::config::EncoderChoice;
    use glint_core::ipc::{EncoderOffer, Status};
    use glint_core::media::Codec;
    let (mut app, tokens) = system();
    app.config.encode.codec = Codec::Hevc;
    // AMD's GPU, and the processor.
    app.status.get_or_insert_with(Status::default).encoders = vec![
        EncoderOffer {
            choice: EncoderChoice::Amd,
            codecs: vec![Codec::H264, Codec::Hevc, Codec::Av1],
        },
        EncoderOffer {
            choice: EncoderChoice::Software,
            codecs: vec![Codec::H264],
        },
    ];
    let encoder = place(&mut app, &tokens, Target::Field(Field::Encoder));
    click(&mut app, &tokens, encoder, at(1));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    // Glint's pick, then what this machine has: no NVENC, no Quick Sync.
    assert_eq!(menu.items.len(), 3);
    // The software encoder makes H.264 only: the codec follows it.
    let cmds = click(&mut app, &tokens, menu.items[2].center(), at(2));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)]
            if e.encoder == EncoderChoice::Software && e.codec == Codec::H264),
        "{cmds:?}"
    );
    // The arrows step through the same three, and AMD's keeps the codec.
    app.config.encode.codec = Codec::Hevc;
    app.focus = Some(Target::Field(Field::Encoder));
    let cmds = press_key(&mut app, &tokens, Key::Down, Mods::default(), 3);
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)]
            if e.encoder == EncoderChoice::Amd && e.codec == Codec::Hevc),
        "{cmds:?}"
    );
    // One chosen on another machine still shows, so the choice is seen.
    app.config.encode.encoder = EncoderChoice::Nvidia;
    click(&mut app, &tokens, encoder, at(4));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), 4);
}

#[test]
fn an_installed_x264_is_listed_last_and_records_h264() {
    use glint_app::field::Field;
    use glint_core::config::EncoderChoice;
    use glint_core::ipc::{EncoderOffer, Status};
    use glint_core::media::Codec;
    let (mut app, tokens) = system();
    app.config.encode.codec = Codec::Hevc;
    // AMD's GPU, the processor, and an x264 installed by hand.
    app.status.get_or_insert_with(Status::default).encoders = vec![
        EncoderOffer {
            choice: EncoderChoice::Amd,
            codecs: vec![Codec::H264, Codec::Hevc, Codec::Av1],
        },
        EncoderOffer {
            choice: EncoderChoice::Software,
            codecs: vec![Codec::H264],
        },
        EncoderOffer {
            choice: EncoderChoice::X264,
            codecs: vec![Codec::H264],
        },
    ];
    let encoder = place(&mut app, &tokens, Target::Field(Field::Encoder));
    click(&mut app, &tokens, encoder, at(1));
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    assert_eq!(menu.items.len(), 4);
    let cmds = click(&mut app, &tokens, menu.items[3].center(), at(2));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Encode(e)]
            if e.encoder == EncoderChoice::X264 && e.codec == Codec::H264),
        "{cmds:?}"
    );
}

#[test]
fn every_page_is_reached_by_a_click_and_every_control_on_it_by_the_keyboard() {
    use glint_core::config::Arrangement;
    let (mut base, tokens) = system();
    // Reaching the service, so the overlay's play button is walked too.
    base.connected = true;
    let mut walked = 0;
    for arrangement in [Arrangement::Island, Arrangement::Rail, Arrangement::Docks] {
        for size in [SIZE, (960.0, 600.0)] {
            for page in Page::ALL {
                let mut app = base.clone();
                app.config.window.arrangement = arrangement;
                let l = Layout::new(&app, size, &tokens);
                let (_, r) = l
                    .system
                    .pages
                    .iter()
                    .find(|(p, _)| *p == page)
                    .expect("listed");
                let (x, y) = r.center();
                assert_eq!(l.hit(x, y), Target::Page(page), "{arrangement:?} {size:?}");
                app.update(Msg::Pointer(x, y), at(0), &l, &tokens);
                app.update(Msg::Press, at(0), &l, &tokens);
                app.update(Msg::Release, at(0), &l, &tokens);
                assert_eq!(app.system.page, page);
                // Tab walks the page; each control, once focused and the page come
                // to rest (it glides there), is in view and answers the
                // pointer where it is drawn.
                let n = Layout::new(&app, size, &tokens).order.len();
                for i in 0..n {
                    let l = Layout::new(&app, size, &tokens);
                    let t = i as u64 * 3_000;
                    app.update(Msg::Key(Key::Tab, Mods::default()), at(t), &l, &tokens);
                    app.frame(at(t + 2_000), &tokens);
                    let l = Layout::new(&app, size, &tokens);
                    let focus = app.focus.expect("focused");
                    let (r, _) = l
                        .order
                        .iter()
                        .find(|(_, t)| t.same(focus))
                        .expect("in order");
                    let v = l.system.view;
                    // The list and the overlay's canvas, with its play button, stay
                    // put as the page scrolls: always in view.
                    if !matches!(
                        focus,
                        Target::Page(_) | Target::Corner(_) | Target::PlayOverlay
                    ) {
                        assert!(
                            r.y >= v.y - 1e-6 && r.y + r.h <= v.y + v.h + 1e-6,
                            "{page:?} {focus:?} {r:?} out of {v:?} ({arrangement:?} {size:?})"
                        );
                    }
                    // The canvas's middle is its play button's: a
                    // quadrant answers for the canvas.
                    let (cx, cy) = if matches!(focus, Target::Corner(_)) {
                        (r.x + r.w / 4.0, r.y + r.h / 4.0)
                    } else {
                        r.center()
                    };
                    assert!(
                        l.hit(cx, cy).same(focus),
                        "{page:?} {focus:?} hit as {:?} ({arrangement:?} {size:?})",
                        l.hit(cx, cy)
                    );
                    // A changed setting's mark is walked and checked,
                    // not counted: Rail and Docks are changes from the default.
                    if !matches!(focus, Target::Reset(_)) {
                        walked += 1;
                    }
                }
            }
        }
    }
    // Every arrangement and size: the same controls.
    assert_eq!(walked % 6, 0);
    assert!(walked / 6 > 40, "{walked}");
}

#[test]
fn a_page_s_cards_come_in_one_after_another_and_settle_in_place() {
    let (mut app, tokens) = system();
    let layout = Layout::new(&app, SIZE, &tokens);
    let (_, audio) = *layout
        .system
        .pages
        .iter()
        .find(|(p, _)| *p == Page::Audio)
        .expect("audio");
    click(&mut app, &tokens, audio.center(), at(1000));
    assert_eq!(app.system.page, Page::Audio);
    let rest = Layout::new(&app, SIZE, &tokens).system.cards;
    assert!(rest.len() >= 2, "{rest:?}");
    // Early on, each card is under its place, rising, and the later ones are
    // further behind.
    let early = at(1040);
    let cards = rects(&app, &tokens, early, "card");
    let shown = find(&app, &tokens, early, "card");
    assert_eq!(cards.len(), rest.len());
    for (now, place) in cards.iter().zip(&rest) {
        assert!(
            now.y >= place.y && now.y <= place.y + tokens.space.sm + 1e-9,
            "{now:?} {place:?}"
        );
    }
    assert!(cards[0].y < cards[1].y - rest[1].y + rest[0].y, "{cards:?}");
    assert!(shown[0].1 > shown[1].1 && shown[1].1 < 1.0, "{shown:?}");
    assert!(app.animating(&tokens, early));
    // Then all in place, whole.
    let late = at(2000);
    assert_eq!(rects(&app, &tokens, late, "card"), rest);
    assert!(
        find(&app, &tokens, late, "card")
            .iter()
            .all(|(_, o)| (o - 1.0).abs() < 1e-9)
    );
    // With reduced motion they only fade in, in place, on the same timing.
    let (mut calm, _) = system();
    calm.reduced = true;
    click(&mut calm, &tokens, audio.center(), at(1000));
    assert_eq!(rects(&calm, &tokens, early, "card"), rest);
    let faded = find(&calm, &tokens, early, "card");
    assert!(faded[0].1 < 1.0 && faded[0].1 > faded[1].1, "{faded:?}");
}

/// The keyboard's rings drawn at `now`: each one's rect, corner and opacity.
fn rings(app: &App, tokens: &Tokens, now: Timestamp) -> Vec<(Rect, f64, f64)> {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
    scene
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fill {
                id: "focus",
                rect,
                radius,
                opacity,
                ..
            } => Some((*rect, *radius, *opacity)),
            _ => None,
        })
        .collect()
}

/// `r` with the keyboard's ring round it: `space.xs` out each side.
fn ring_round(r: Rect, tokens: &Tokens) -> Rect {
    let s = tokens.space.xs;
    Rect::new(r.x - s, r.y - s, r.w + 2.0 * s, r.h + 2.0 * s)
}

fn near(a: Rect, b: Rect) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)]
        .iter()
        .all(|(p, q)| (p - q).abs() < 1e-6)
}

/// The keyboard's ring goes round a System control
/// as it is drawn, following its corners. A switch's pill, not its row's height; a
/// typed field whole, its chevron with it; a changed setting's mark round its
/// glyph; the overlay's canvas at its own corners. The ring glides off from that
/// shape when the focus moves on.
#[test]
fn the_keyboard_s_ring_goes_round_a_system_control_as_it_is_drawn() {
    use glint_app::field::Field;
    let (mut app, tokens) = system();
    app.config.encode.bitrate_kbps = 24_000;
    let xs = tokens.space.xs;
    let mut n = 0;
    let mut ringed = |app: &mut App, target: Target| {
        n += 10_000;
        app.focus = Some(target);
        step(app, &tokens, Msg::PointerLeft, at(n));
        let drawn = rings(app, &tokens, at(n + 3_000));
        assert_eq!(drawn.len(), 1, "{target:?}: {drawn:?}");
        (drawn[0].0, drawn[0].1, n + 3_000)
    };
    // A switch: round its pill, a pill itself.
    let page = Page::ALL
        .into_iter()
        .find(|p| {
            app.system.page = *p;
            let l = Layout::new(&app, SIZE, &tokens);
            l.system.switches.first().is_some_and(|(_, r)| {
                r.y >= l.system.view.y && r.y + r.h <= l.system.view.y + l.system.view.h
            })
        })
        .expect("a page with a switch in view");
    app.system.page = page;
    let (switch, spot) = Layout::new(&app, SIZE, &tokens).system.switches[0];
    let [w, h] = tokens.layout.switch;
    let pill = Rect::new(spot.x + spot.w - w, spot.y + (spot.h - h) / 2.0, w, h);
    assert!(spot.h > pill.h, "the place is taller than the pill");
    let (r, radius, then) = ringed(&mut app, switch);
    assert!(near(r, ring_round(pill, &tokens)), "{r:?} round {pill:?}");
    assert!((radius - (h / 2.0 + xs)).abs() < 1e-6, "{radius}");
    // Tab on: the ring sets off from the pill's ring, not the place's.
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Tab, Mods::default()),
        at(then),
    );
    let off = rings(&app, &tokens, at(then));
    assert!(
        off.iter()
            .any(|(r, ..)| near(*r, ring_round(pill, &tokens))),
        "{off:?} from {pill:?}"
    );

    // A typed field: the whole field, its chevron in it.
    place(&mut app, &tokens, Target::Field(Field::Bitrate));
    let l = Layout::new(&app, SIZE, &tokens);
    let field = l.system.field(Field::Bitrate).expect("bitrate");
    let (body, _) = *l
        .order
        .iter()
        .find(|(_, t)| *t == Target::Field(Field::Bitrate))
        .expect("in the order");
    assert!(body.w < field.w, "the keyboard's place is its body");
    let (r, radius, _) = ringed(&mut app, Target::Field(Field::Bitrate));
    assert!(near(r, ring_round(field, &tokens)), "{r:?} round {field:?}");
    assert!((radius - (tokens.shape.radius_sm + xs)).abs() < 1e-6);

    // A changed setting's mark: round its glyph.
    let l = Layout::new(&app, SIZE, &tokens);
    let i = l
        .system
        .marks
        .iter()
        .position(|m| m.targets.contains(&Target::Field(Field::Bitrate)))
        .expect("bitrate marked");
    let mark = l.system.marks[i].clone();
    let (r, radius, _) = ringed(&mut app, Target::Reset(i));
    let (cx, cy) = r.center();
    assert!(
        (cx - mark.dot.0).abs() < 1e-6 && (cy - mark.dot.1).abs() < 1e-6,
        "{r:?} round {:?}",
        mark.dot
    );
    assert!(
        (r.w - r.h).abs() < 1e-6 && (radius - r.w / 2.0).abs() < 1e-6,
        "round: {r:?} {radius}"
    );
    let glyph = (mark.rect.w - xs).min(tokens.layout.icon);
    assert!(r.w >= glyph - 1e-6, "round the glyph: {r:?} {glyph}");
    // Inside the margin with a gap each side: clear of the name and the card's edge.
    let gap = |a: f64, b: f64| b - a >= xs / 2.0 - 1e-6;
    assert!(
        gap(mark.rect.x, r.x) && gap(r.x + r.w, mark.rect.x + mark.rect.w),
        "{r:?} in {:?}",
        mark.rect
    );

    // The overlay's canvas: at its own corners.
    app.system.page = Page::Overlay;
    let canvas = Layout::new(&app, SIZE, &tokens).system.overlay.preview;
    let corner = Target::Corner(app.overlay.corner);
    let (r, radius, _) = ringed(&mut app, corner);
    assert!(
        near(r, ring_round(canvas, &tokens)),
        "{r:?} round {canvas:?}"
    );
    assert!((radius - (tokens.shape.radius_lg + xs)).abs() < 1e-6);
}

/// the keyboard's ring on a System page arrives with its card, under its
/// place and faded as the card is. The list of pages' ring stays where the list
/// is.
#[test]
fn the_keyboard_s_ring_on_a_page_arrives_with_its_card() {
    let (mut app, tokens) = system();
    let layout = Layout::new(&app, SIZE, &tokens);
    let (_, audio) = *layout
        .system
        .pages
        .iter()
        .find(|(p, _)| *p == Page::Audio)
        .expect("audio");
    click(&mut app, &tokens, audio.center(), at(1000));
    let l = Layout::new(&app, SIZE, &tokens);
    let view = l.system.view;
    let (_, target) = *l
        .order
        .iter()
        .find(|(r, t)| {
            !matches!(t, Target::Page(_) | Target::Search | Target::Reset(_))
                && r.y >= view.y
                && r.y + r.h <= view.y + view.h
        })
        .expect("a control in view");
    app.focus = Some(target);
    step(&mut app, &tokens, Msg::PointerLeft, at(1001));
    let (shape, _) = l.ringed(Tab::System, target, &tokens).expect("ringed");
    let rest = ring_round(shape, &tokens);
    // Early, under its place and faded, as its card.
    let early = rings(&app, &tokens, at(1040));
    assert_eq!(early.len(), 1, "{early:?}");
    let (r0, _, o0) = early[0];
    assert!(
        r0.y > rest.y && r0.y <= rest.y + tokens.space.sm + 1e-9,
        "{r0:?} {rest:?}"
    );
    assert!(o0 < 1.0, "{o0}");
    // Then in place, whole.
    let late = rings(&app, &tokens, at(3000));
    assert_eq!(late.len(), 1, "{late:?}");
    assert!(
        near(late[0].0, rest) && (late[0].2 - 1.0).abs() < 1e-9,
        "{late:?}"
    );
    // The list's ring does not arrive with the next page: it is not the page's.
    let (_, video) = *l
        .system
        .pages
        .iter()
        .find(|(p, _)| *p == Page::Video)
        .expect("video");
    click(&mut app, &tokens, video.center(), at(5000));
    app.focus = Some(Target::Page(Page::Video));
    step(&mut app, &tokens, Msg::PointerLeft, at(5001));
    let listed = rings(&app, &tokens, at(5040));
    let ringed = ring_round(video, &tokens);
    assert!(
        listed
            .iter()
            .any(|(r, _, o)| near(*r, ringed) && (o - 1.0).abs() < 1e-9),
        "{listed:?} round {ringed:?}"
    );
}

/// with reduced motion nothing changes size or travels. A pressed switch
/// does not stretch; a changed setting's mark fades into its glyph at the glyph's
/// size; the search's chosen find fades from one find to the next, never a drop
/// between them. Each is shown moving without it, so the test sees a difference.
#[test]
fn reduced_motion_never_stretches_a_switch_grows_a_mark_or_carries_a_find() {
    use glint_app::field::Field;
    let scene_of = |app: &App, tokens: &Tokens, now: Timestamp, id: &str| -> Vec<(Rect, f64)> {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, tokens);
        let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
        scene
            .items
            .iter()
            .filter(|i| i.id() == id)
            .map(|i| (i.bounds(), i.opacity()))
            .collect()
    };
    for reduced in [false, true] {
        // A switch held down.
        let (mut app, tokens) = closed();
        app.tab = Tab::System;
        app.reduced = reduced;
        let switch = place(&mut app, &tokens, Target::UpdateCheck);
        step(&mut app, &tokens, Msg::Pointer(switch.0, switch.1), at(10));
        step(&mut app, &tokens, Msg::Press, at(10));
        // Its thumb, as long as it is tall at rest.
        let thumbs: Vec<f64> = ["switch thumb", "switch thumb on"]
            .iter()
            .flat_map(|id| scene_of(&app, &tokens, at(60), id))
            .filter(|(r, _)| (r.y + r.h / 2.0 - switch.1).abs() < r.h)
            .map(|(r, _)| r.w / r.h)
            .collect();
        assert!(!thumbs.is_empty());
        let stretched = thumbs.iter().any(|k| *k > 1.0 + 1e-9);
        assert_eq!(stretched, !reduced, "{reduced}: {thumbs:?}");
        // A changed setting's mark under the hand, mid-way.
        app.config.encode.bitrate_kbps = 24_000;
        step(&mut app, &tokens, Msg::Release, at(70));
        place(&mut app, &tokens, Target::Field(Field::Bitrate));
        let l = Layout::new(&app, SIZE, &tokens);
        let mark = l
            .system
            .marks
            .iter()
            .find(|m| {
                m.targets
                    .iter()
                    .any(|t| t.same(Target::Field(Field::Bitrate)))
            })
            .expect("bitrate marked")
            .clone();
        let (mx, my) = mark.rect.center();
        step(&mut app, &tokens, Msg::Pointer(mx, my), at(2_000));
        let mid = scene_of(&app, &tokens, at(2_030), "reset");
        let whole = scene_of(&app, &tokens, at(5_000), "reset");
        assert!(mid.len() == 1 && whole.len() == 1, "{mid:?} {whole:?}");
        assert!(mid[0].1 < 1.0, "on its way: {mid:?}");
        assert_eq!(mid[0].0 == whole[0].0, reduced, "grown: {}", !reduced);
    }
    // The search's chosen find: two fades in place, then one.
    let (mut app, tokens) = with_library();
    app.tab = Tab::Studio;
    app.reduced = true;
    step(&mut app, &tokens, Msg::Key(Key::Letter('K'), ctrl()), at(1));
    step(&mut app, &tokens, Msg::Text("r".into()), at(2));
    assert!(app.palette.hits.len() >= 2, "{}", app.palette.hits.len());
    let first = scene_of(&app, &tokens, at(1_000), "search chosen");
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Down, Mods::default()),
        at(1_000),
    );
    let fade = glint_ui::pill::fade_length(&tokens).as_millis() as u64;
    let mid = scene_of(&app, &tokens, at(1_000 + fade / 2), "search chosen");
    let after = scene_of(&app, &tokens, at(1_000 + fade + 100), "search chosen");
    // A chosen find is a tint and an edge: the places they are at, and how much.
    let places = |v: &[(Rect, f64)]| {
        let mut out: Vec<(Rect, f64)> = Vec::new();
        for (r, o) in v {
            match out.iter_mut().find(|(at, _)| at == r) {
                Some((_, sum)) => *sum += o,
                None => out.push((*r, *o)),
            }
        }
        out
    };
    let (first, mid, after) = (places(&first), places(&mid), places(&after));
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(mid.len(), 2, "two places, fading: {mid:?}");
    assert_eq!(mid[0].0, first[0].0, "fading where it was");
    assert!((mid[0].1 + mid[1].1 - first[0].1).abs() < 1e-9, "{mid:?}");
    assert_eq!(after.len(), 1);
    assert_eq!(mid[1].0, after[0].0, "and where it goes");
    let (a, b) = (first[0].0, after[0].0);
    assert!(
        a.y != b.y && (a.w, a.h) == (b.w, b.h),
        "a find's size, never a drop"
    );
}

#[test]
fn the_keyboard_goes_up_and_down_the_list_of_pages() {
    let (mut app, tokens) = system();
    let none = Mods::default();
    press_key(&mut app, &tokens, Key::Tab, none, 1);
    assert_eq!(app.focus, Some(Target::Page(Page::General)));
    let cmds = press_key(&mut app, &tokens, Key::Down, none, 2);
    assert_eq!(cmds, [Cmd::Cue(cue::SELECT)]);
    assert_eq!(app.system.page, Page::Video);
    assert_eq!(app.focus, Some(Target::Page(Page::Video)));
    press_key(&mut app, &tokens, Key::Up, none, 3);
    assert!(
        press_key(&mut app, &tokens, Key::Up, none, 4).is_empty(),
        "stops at the top"
    );
    assert_eq!(app.system.page, Page::General);
    // A click on a page shows it from its top.
    app.system.scroll = 40.0;
    let l = Layout::new(&app, SIZE, &tokens);
    let (_, games) = l.system.pages[7];
    click(&mut app, &tokens, games.center(), at(5));
    assert_eq!((app.system.page, app.system.scroll), (Page::Games, 0.0));
}

#[test]
fn the_app_card_starts_with_windows_checks_for_updates_and_keeps_the_webhook() {
    let (mut app, tokens) = system();
    // Not known: the switch is there but disabled, and refuses a press.
    let layout = Layout::new(&app, SIZE, &tokens);
    let startup = layout
        .system
        .switches
        .iter()
        .find(|(t, _)| *t == Target::Startup)
        .map(|(_, r)| r.center())
        .expect("shown");
    assert_eq!(
        click(&mut app, &tokens, startup, at(1)),
        [Cmd::Cue(cue::FAILED)]
    );
    step(&mut app, &tokens, Msg::Startup(Some(false)), at(2));
    let cmds = click(&mut app, &tokens, startup, at(3));
    assert_eq!(cmds[0], Cmd::SetStartup(true));
    // A newer release shows its button, which opens its page; the check off hides it.
    step(&mut app, &tokens, Msg::Newer(Some("9.9.9".into())), at(4));
    let dotted = |app: &App| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        view(app, &layout, at(4), &tokens, Theme::Dark, 1.0, &mut fonts)
            .items
            .iter()
            .any(|i| {
                matches!(
                    i,
                    Item::Fill {
                        id: "update dot",
                        ..
                    }
                )
            })
    };
    let mut elsewhere = app.clone();
    elsewhere.tab = Tab::Clips;
    assert!(dotted(&elsewhere), "the System tab shows a dot");
    let release = place(&mut app, &tokens, Target::Release);
    assert_eq!(click(&mut app, &tokens, release, at(5)), [Cmd::OpenRelease]);
    let check = place(&mut app, &tokens, Target::UpdateCheck);
    let cmds = click(&mut app, &tokens, check, at(6));
    assert!(matches!(sections(&cmds).as_slice(), [Section::System(s)] if !s.update_check));
    assert_eq!(app.system.release, None);
    step(&mut app, &tokens, Msg::Newer(Some("9.9.9".into())), at(7));
    assert_eq!(app.system.release, None, "not kept while the check is off");
    assert!(!dotted(&app));
    // The webhook: pasted from the clipboard; forgotten only once stored.
    let paste = place(&mut app, &tokens, Target::PasteWebhook);
    assert_eq!(click(&mut app, &tokens, paste, at(8)), [Cmd::PasteWebhook]);
    assert_eq!(
        step(&mut app, &tokens, Msg::Pasted(false), at(9)),
        [Cmd::Cue(cue::FAILED)]
    );
    let shown = Layout::new(&app, SIZE, &tokens);
    assert!(!shown.order.iter().any(|(_, t)| *t == Target::ClearWebhook));
    step(&mut app, &tokens, Msg::Webhook(true), at(10));
    let clear = place(&mut app, &tokens, Target::ClearWebhook);
    assert_eq!(
        click(&mut app, &tokens, clear, at(11))[0],
        Cmd::ClearWebhook
    );
    let logs = place(&mut app, &tokens, Target::Logs);
    assert_eq!(click(&mut app, &tokens, logs, at(12)), [Cmd::OpenLogs]);
}

#[test]
fn a_small_window_scrolls_a_long_page_and_the_keyboard_brings_its_focus_into_view() {
    let (mut app, tokens) = system();
    app.system.page = Page::Overlay;
    let small = (960.0, 600.0);
    let layout = Layout::new(&app, small, &tokens);
    let max = layout.system.max_scroll();
    assert!(max > 0.0, "the page does not fit");
    app.update(Msg::Scroll(1e6), at(1), &layout, &tokens);
    assert!((app.system.scroll - max).abs() < 1e-9);
    // What scrolled past the page's edge takes no clicks; the list of pages stays,
    // and so does the canvas at the page's head, with its play button.
    let layout = Layout::new(&app, small, &tokens);
    let view = layout.system.view;
    let pinned =
        |t: &Target| matches!(t, Target::Page(_) | Target::Corner(_) | Target::PlayOverlay);
    let scrolls = layout
        .order
        .iter()
        .position(|(_, t)| !pinned(t))
        .expect("a control that scrolls");
    let (first, target) = layout.order[scrolls];
    assert!(
        first.y < view.y,
        "the first control scrolled under the page's edge"
    );
    assert_ne!(layout.hit(first.x + 1.0, first.y + 1.0), target);
    let (entry, page) = layout.order[0];
    assert_eq!(layout.hit(entry.x + 1.0, entry.y + 1.0), page);
    let (canvas, corner) = layout.order[1];
    assert!(matches!(corner, Target::Corner(_)));
    assert!(layout.hit(canvas.x + 1.0, canvas.y + 1.0).same(corner));
    // Tab from the end comes round to the page's entry, the canvas, which needs no
    // scrolling, then the first control that scrolls, scrolled into view.
    app.update(Msg::Key(Key::Tab, Mods::default()), at(2), &layout, &tokens);
    assert_eq!(app.focus, Some(Target::Page(Page::Overlay)));
    assert!((app.system.scroll - max).abs() < 1e-9, "the page stays");
    let layout = Layout::new(&app, small, &tokens);
    app.update(Msg::Key(Key::Tab, Mods::default()), at(3), &layout, &tokens);
    assert!(app.focus.is_some_and(|f| f.same(corner)));
    assert!((app.system.scroll - max).abs() < 1e-9, "the page stays");
    // It glides there as a wheel's notch does: nothing jumps, it is on
    // its way, and it comes to rest with the control whole in view.
    let mut calm = app.clone();
    calm.reduced = true;
    let layout = Layout::new(&app, small, &tokens);
    app.update(Msg::Key(Key::Tab, Mods::default()), at(4), &layout, &tokens);
    assert!((app.system.scroll - max).abs() < 1e-9, "no jump");
    assert!(app.animating(&tokens, at(5)), "on its way");
    app.frame(at(40), &tokens);
    assert!(
        app.system.scroll > 0.0 && app.system.scroll < max,
        "mid-way: {}",
        app.system.scroll
    );
    app.frame(at(3_000), &tokens);
    assert!(!app.animating(&tokens, at(3_000)));
    let in_view = |app: &App| {
        let shown = Layout::new(app, small, &tokens);
        assert_eq!(app.focus, Some(shown.order[scrolls].1));
        let r = shown.order[scrolls].0;
        let view = shown.system.view;
        assert!(
            r.y >= view.y && r.y + r.h <= view.y + view.h,
            "{r:?} in {view:?}"
        );
    };
    in_view(&app);
    // With reduced motion it is there at once.
    calm.update(Msg::Key(Key::Tab, Mods::default()), at(4), &layout, &tokens);
    in_view(&calm);
    // A page that fits does not scroll.
    let mut app = system().0;
    step(&mut app, &tokens, Msg::Scroll(400.0), at(4));
    assert!(app.system.scroll.abs() < 1e-9);
}

/// a wheel's notch glides the page there rather than jumping in one frame;
/// notches in a row add up from where the last was going; a touchpad's step is there
/// at once and ends a glide.
#[test]
fn a_wheel_notch_glides_the_page_and_a_touchpad_follows_at_once() {
    let (mut app, tokens) = system();
    app.system.page = Page::Overlay;
    let small = (960.0, 600.0);
    let layout = Layout::new(&app, small, &tokens);
    let max = layout.system.max_scroll();
    let notch = tokens.layout.row * glint_app::app::WHEEL_ROWS;
    assert!(max > 3.0 * notch, "the page is long enough");
    app.update(Msg::Wheel(notch), at(1000), &layout, &tokens);
    // Nothing jumped; it is on its way.
    assert_eq!(app.system.scroll, 0.0);
    assert!(app.animating(&tokens, at(1000)));
    app.frame(at(1030), &tokens);
    let mid = app.system.scroll;
    assert!(mid > 0.0 && mid < notch, "{mid}");
    // A second notch adds to where the first was going.
    let layout = Layout::new(&app, small, &tokens);
    app.update(Msg::Wheel(notch), at(1030), &layout, &tokens);
    let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
    let mut ms = 1030;
    let mut last = app.system.scroll;
    while ms < 1030 + 3 * tier {
        ms += 8;
        app.frame(at(ms), &tokens);
        // Never back, never past.
        assert!(
            app.system.scroll >= last - 1e-9 && app.system.scroll <= 2.0 * notch + 1e-9,
            "{ms} {last} {} {notch}",
            app.system.scroll
        );
        last = app.system.scroll;
    }
    assert!(
        (app.system.scroll - 2.0 * notch).abs() < 0.5,
        "{}",
        app.system.scroll
    );
    assert!(!app.animating(&tokens, at(ms + 1000)));
    // A touchpad's step is there at once.
    let layout = Layout::new(&app, small, &tokens);
    app.update(Msg::Scroll(-10.0), at(ms + 1000), &layout, &tokens);
    assert!((app.system.scroll - (2.0 * notch - 10.0)).abs() < 1e-9);
    // Reduced motion: a notch is there at once.
    app.reduced = true;
    let layout = Layout::new(&app, small, &tokens);
    app.update(Msg::Wheel(notch), at(ms + 2000), &layout, &tokens);
    assert!((app.system.scroll - (3.0 * notch - 10.0)).abs() < 1e-9);
}

#[test]
fn in_studio_r_turns_m_mirrors_and_l_locks_the_selection_sending_each() {
    let (mut app, tokens) = app();
    app.tab = Tab::Studio;
    app.studio.selected = Some(1);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let sent = |cmds: &[Cmd]| -> Option<glint_core::scene::Transform> {
        cmds.iter().find_map(|c| match c {
            Cmd::Ask(Request::SetProfile(p)) => Some(p.sources()[1].transform),
            _ => None,
        })
    };
    let turned = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Letter('R'), Mods::default()),
        at(1),
    );
    let step_deg = tokens.studio.turn_step as f32;
    assert_eq!(sent(&turned).map(|t| t.rotation), Some(step_deg));
    let back = step(&mut app, &tokens, Msg::Key(Key::Letter('R'), shift), at(2));
    assert_eq!(sent(&back).map(|t| t.rotation), Some(0.0));
    let mirrored = step(&mut app, &tokens, Msg::Key(Key::Letter('M'), shift), at(3));
    assert_eq!(
        sent(&mirrored).map(|t| (t.flip_x, t.flip_y)),
        Some((false, true))
    );
    let locked = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Letter('L'), Mods::default()),
        at(4),
    );
    assert_eq!(sent(&locked).map(|t| t.locked), Some(true));
    // Locked, it does not turn or move, and nothing is sent.
    let held = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Letter('R'), Mods::default()),
        at(5),
    );
    assert_eq!(sent(&held), None);
    let held = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Left, Mods::default()),
        at(6),
    );
    assert_eq!(sent(&held), None);
}

#[test]
fn the_lens_opens_the_selection_s_numbers_and_what_is_typed_or_pressed_there_is_sent() {
    use glint_app::field::Field;
    let (mut app, tokens) = app();
    app.tab = Tab::Studio;
    app.studio.selected = Some(1);
    let center = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let layout = Layout::new(&app, SIZE, &tokens);
    let button = layout
        .studio
        .transform
        .expect("the lens's transform button");
    click(&mut app, &tokens, center(button), at(1));
    assert_eq!(app.popover, Some(glint_app::app::Popover::Transform));
    let sent = |cmds: &[Cmd]| {
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::SetProfile(_))))
    };
    // A place typed below 0, kept with Enter.
    let layout = Layout::new(&app, SIZE, &tokens);
    let pop = layout.studio.popover.expect("open");
    let left = pop
        .fields
        .iter()
        .find(|(f, _)| *f == Field::Left)
        .expect("left")
        .1;
    click(&mut app, &tokens, center(left), at(2));
    assert_eq!(app.typing.as_ref().map(|t| t.field), Some(Field::Left));
    step(&mut app, &tokens, Msg::Text("-40".into()), at(3));
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Enter, Mods::default()),
        at(4),
    );
    assert!(sent(&cmds));
    assert!((app.studio.part(Field::Left) + 40.0).abs() < 0.5);
    // A mirror, then the lock, each pressed where the popover went with its source.
    assert_eq!(
        app.popover,
        Some(glint_app::app::Popover::Transform),
        "still open"
    );
    let pop = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("open");
    let (_, across) = pop.mirrors[0];
    assert!(sent(&click(&mut app, &tokens, center(across), at(5))));
    assert!(app.studio.profile.sources()[1].transform.flip_x);
    let lock = pop.lock.expect("its lock");
    assert!(sent(&click(&mut app, &tokens, center(lock), at(6))));
    assert!(app.studio.locked(1));
    // Without a box there is nothing to hold its picture in: no alignment.
    assert!(pop.aligns.is_empty());
}

// ---- Clips ------------------------------------------------------------------------

fn with_library() -> (App, Tokens) {
    use glint_core::config::TrackRole;
    use glint_core::library::{Entry, Index, Track};
    let (mut app, tokens) = app();
    app.tab = Tab::Clips;
    let mut index = Index::new("C:/Videos/Glint");
    for i in 0..5 {
        let id = format!("Clips/Roblox/2026-12-06_1{i}-00-00.mp4");
        index.entries.push(Entry {
            id: id.clone(),
            game: "Roblox".into(),
            started_unix_ms: 1_000 + i,
            started_local: format!("2026-12-06T1{i}:00:00"),
            duration_ms: 10_000,
            fps: 60,
            tracks: vec![
                Track {
                    role: TrackRole::Game,
                    name: "Roblox".into(),
                    derived: false,
                },
                Track {
                    role: TrackRole::Mic,
                    name: "Mic".into(),
                    derived: false,
                },
            ],
            thumbnail: Some(format!("{id}.thumb.png")),
            ..Entry::default()
        });
    }
    index.sort();
    app.clips.index = index;
    app.clips.today = ("2026-12-06".into(), "2026-12-05".into());
    (app, tokens)
}

/// the keys bring what they come to into view as a wheel's notch does.
/// An arrow's choice of a card under the list's foot, and a card Tab comes to cut
/// by an edge, glide whole into view: nothing jumps, the list is on its way, and it
/// comes to rest with the card whole. With reduced motion, at once.
#[test]
fn the_keys_glide_a_card_they_come_to_whole_into_view() {
    let (mut app, tokens) = with_library();
    let short = (720.0, 300.0);
    let none = Mods::default();
    let go = |app: &mut App, key: Key, ms: u64| {
        let layout = Layout::new(app, short, &tokens);
        app.update(Msg::Key(key, none), at(ms), &layout, &tokens)
    };
    let whole = |app: &App| {
        let l = Layout::new(app, short, &tokens);
        l.clips.reveal(app.clips.scroll).is_none()
    };
    go(&mut app, Key::Right, 1);
    let mut glided = false;
    for k in 1..12u64 {
        let t = k * 5_000;
        let mut calm = app.clone();
        calm.reduced = true;
        let before = app.clips.scroll;
        go(&mut app, Key::Down, t);
        if whole(&app) {
            continue;
        }
        assert_eq!(app.clips.scroll, before, "no jump");
        assert!(app.animating(&tokens, at(t + 1)), "on its way");
        app.frame(at(t + 40), &tokens);
        let mid = app.clips.scroll;
        app.frame(at(t + 3_000), &tokens);
        let rest = app.clips.scroll;
        assert!(
            (mid - before).abs() > 0.0 && (mid - before).abs() < (rest - before).abs(),
            "{before} {mid} {rest}"
        );
        assert!(whole(&app), "shown whole at rest");
        go(&mut calm, Key::Down, t);
        assert!(whole(&calm), "at once with reduced motion");
        glided = true;
        break;
    }
    assert!(glided, "an arrow came to a card under the foot");
    // Tab round the list from the top: every card it comes to is as far in view
    // as the list can bring it once the list rests (whole, or its top in a window
    // too short for it), and the list moved for one cut by an edge.
    app.focus = None;
    let mut moved = false;
    for k in 0..40u64 {
        let t = 100_000 + k * 5_000;
        let before = app.clips.scroll;
        go(&mut app, Key::Tab, t);
        assert_eq!(app.clips.scroll, before, "no jump");
        app.frame(at(t + 3_000), &tokens);
        moved |= (app.clips.scroll - before).abs() > 0.5;
        if let Some(Target::Card(i)) = app.focus {
            let l = Layout::new(&app, short, &tokens);
            let r = l.clips.spot(i).expect("drawn").whole();
            let (s, max) = (app.clips.scroll, l.clips.max_scroll());
            let rest = glint_app::coast::into_view((r.y, r.h), l.clips.clear, s, s, max);
            assert_eq!(rest, None, "{r:?} as far in view as it goes");
        }
    }
    assert!(moved, "a card cut by an edge glided into view");
}

/// One question reaches everything: Ctrl+K turns the Island into a
/// search that takes every key; what is typed finds a setting on another page, a
/// clip out of view and a place, and Enter (or a click) goes there. Over the
/// library, Ctrl+K is the library's own search instead.
#[test]
fn one_question_finds_a_setting_a_clip_and_a_place_and_goes_there() {
    use glint_app::field::Field;
    let (mut app, tokens) = with_library();
    app.tab = Tab::Studio;
    let short = (720.0, 300.0);
    let go = |app: &mut App, msg: Msg, ms: u64| {
        let layout = Layout::new(app, short, &tokens);
        app.update(msg, at(ms), &layout, &tokens)
    };
    let typed = |app: &mut App, text: &str, ms: u64| {
        let layout = Layout::new(app, short, &tokens);
        app.update(Msg::Text(text.into()), at(ms), &layout, &tokens)
    };
    // The oldest clip, named, sits below the short window's foot.
    let last = *app.clips.order().last().expect("clips");
    app.clips.index.entries[last].title = "Clutch".into();
    let id = app.clips.index.entries[last].id.clone();
    assert!(
        Layout::new(&app, short, &tokens).clips.spot(last).is_none(),
        "out of view"
    );

    // A setting on another page: its page shown, scrolled to, the keyboard on it.
    let cmds = go(&mut app, Msg::Key(Key::Letter('K'), ctrl()), 1);
    assert!(app.palette.open);
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    typed(&mut app, "color sp", 2);
    assert!(
        app.clips.query.text.is_empty(),
        "the search took the letters"
    );
    go(&mut app, Msg::Key(Key::Enter, Mods::default()), 3);
    assert!(!app.palette.open);
    assert_eq!((app.tab, app.system.page), (Tab::System, Page::Video));
    assert_eq!(app.focus, Some(Target::Field(Field::ColorSpace)));
    let l = Layout::new(&app, short, &tokens);
    let (r, _) = l
        .order
        .iter()
        .find(|(_, t)| *t == Target::Field(Field::ColorSpace))
        .expect("on the page");
    let view = l.system.view;
    assert!(r.y >= view.y && r.y + r.h <= view.y + view.h, "in view");
    // Closing, it goes back into the Island: still drawn, then gone.
    assert!(app.palette.openness(at(4)) > 0.0);
    assert!(app.animating(&tokens, at(4)));

    // A clip out of view, by its name: selected, the list scrolled to show it.
    go(&mut app, Msg::Key(Key::Letter('K'), ctrl()), 2000);
    typed(&mut app, "clu", 2001);
    let chosen = app.palette.chosen().map(|e| e.goal.clone());
    assert_eq!(chosen, Some(glint_app::palette::Goal::Clip(id.clone())));
    go(&mut app, Msg::Key(Key::Enter, Mods::default()), 2002);
    assert_eq!(app.tab, Tab::Clips);
    assert_eq!(app.clips.selected.as_ref(), Some(&id));
    assert!(app.clips.scroll > 0.0);
    let l = Layout::new(&app, short, &tokens);
    assert_eq!(l.clips.reveal(app.clips.scroll), None, "shown whole");
    assert!(l.clips.spot(last).is_some());

    // Over the library, Ctrl+K is the library's search.
    go(&mut app, Msg::Key(Key::Letter('K'), ctrl()), 3000);
    assert!(!app.palette.open);
    assert_eq!(app.clips.field, Some(glint_app::clips::Field::Search));
    go(&mut app, Msg::Key(Key::Escape, Mods::default()), 3001);
    go(&mut app, Msg::Key(Key::Digit(3), ctrl()), 3002);
    // Escape closes it with nothing done; a place found is gone to by a click.
    go(&mut app, Msg::Key(Key::Letter('K'), ctrl()), 4000);
    typed(&mut app, "stu", 4001);
    go(&mut app, Msg::Key(Key::Escape, Mods::default()), 4002);
    assert!(!app.palette.open);
    assert_eq!(app.tab, Tab::System);
    go(&mut app, Msg::Key(Key::Letter('K'), ctrl()), 6000);
    typed(&mut app, "stu", 6001);
    let l = Layout::new(&app, short, &tokens);
    let row = l.palette.as_ref().expect("open").rows[0];
    let (x, y) = row.center();
    go(&mut app, Msg::Pointer(x, y), 6002);
    go(&mut app, Msg::Press, 6003);
    go(&mut app, Msg::Release, 6003);
    assert_eq!(app.tab, Tab::Studio);
    assert!(!app.palette.open);
}

#[test]
fn the_library_scrolled_fades_under_its_game_s_name_which_keeps_the_pointer() {
    let (mut app, tokens) = with_library();
    let short = (960.0, 420.0);
    let mut fonts = Fonts::embedded();
    // At rest nothing is faded.
    let rest = Layout::new(&app, short, &tokens);
    assert_eq!(rest.clips.edge.strength, 0.0);
    let scene = view(&app, &rest, at(1), &tokens, Theme::Dark, 1.0, &mut fonts);
    assert!(scene.fades.is_empty());
    // Scrolled to the end, the first row passes under its game's name, which keeps
    // its place where the list starts, under the toolbar.
    app.update(Msg::Scroll(1e6), at(1), &rest, &tokens);
    assert!(app.clips.scroll > 0.0, "the list does not scroll");
    let l = Layout::new(&app, short, &tokens);
    let search = l.clips.search;
    let band = |s: &glint_app::clips_view::Spot| l.clips.bands[s.group];
    let under = l
        .clips
        .spots
        .iter()
        .find(|s| s.rect.y < band(s).top)
        .expect("a card under its game's name")
        .clone();
    let edge = band(&under);
    assert_eq!(edge.strength, 1.0);
    assert!(edge.top >= search.y + search.h, "never over the toolbar");
    assert_eq!(edge.alpha(edge.top), 0.0);
    let (_, name, shows) = l
        .clips
        .headings
        .iter()
        .find(|(_, r, _)| (r.y + r.h - edge.top).abs() < 1e-9)
        .expect("the name, kept, its foot where the clips start to fade");
    assert_eq!(*shows, 1.0);
    assert!((name.y - (l.clips.list.y + tokens.space.sm)).abs() < 1e-9);
    // The clips fade toward it; the name and the toolbar are drawn over, whole.
    let scene = view(&app, &l, at(2), &tokens, Theme::Dark, 1.0, &mut fonts);
    assert_eq!(scene.fades.len(), 1);
    let run = scene.fades[0];
    assert_eq!(run.edge, edge);
    let place = |name: &str| {
        scene.items.iter().position(|item| match item {
            Item::Glass { id, .. } => *id == name,
            _ => false,
        })
    };
    let card = place("card").expect("a card");
    let bar = scene
        .items
        .iter()
        .position(|item| item.id() == "search icon")
        .expect("the search");
    let game = scene
        .items
        .iter()
        .position(|item| matches!(item, Item::Text { id: "game", .. }))
        .expect("the name");
    assert!((run.from..run.to).contains(&card));
    assert!(
        game >= run.to,
        "the name is over its clips, outside their fade"
    );
    assert!(
        bar >= run.to,
        "the toolbar is over the list, outside its fade"
    );
    // The toolbar and the name keep the pointer over a card under them; below
    // where it starts to fade, the card has it.
    assert_eq!(l.hit(search.center().0, search.center().1), Target::Search);
    let x = under.rect.x + 10.0;
    assert_ne!(l.hit(x, edge.top - 2.0), Target::Card(under.entry));
    assert_eq!(l.hit(x, edge.top + 10.0), Target::Card(under.entry));
}

/// scrolling on, the next game's name pushes the kept one up and out,
/// fading, and takes its place; its clips start to fade under it only from there,
/// so nothing jumps at the hand-over.
#[test]
fn the_next_game_s_name_pushes_the_kept_one_out_and_takes_its_place() {
    let (mut app, tokens) = with_library();
    for e in app.clips.index.entries.iter_mut().skip(3) {
        e.game = "Halo Infinite".into();
        e.id = e.id.replace("Roblox", "Halo Infinite");
    }
    app.clips.index.sort();
    let short = (960.0, 420.0);
    let names = |app: &App| {
        Layout::new(app, short, &tokens)
            .clips
            .headings
            .iter()
            .map(|(h, r, shows)| {
                let glint_app::clips_view::Heading::Game(name) = h;
                (name.clone(), r.y, *shows)
            })
            .collect::<Vec<_>>()
    };
    let rest = names(&app);
    assert_eq!(rest.len(), 2, "{rest:?}");
    let (first, second) = (rest[0].0.clone(), rest[1].0.clone());
    let list = Layout::new(&app, short, &tokens).clips.list;
    let stick = list.y + tokens.space.sm;
    let hh = tokens.type_.heading * tokens.type_.line + tokens.space.md;
    let gap = tokens.space.sm;
    // Halfway through the push.
    app.clips.scroll = rest[1].1 - stick - (gap + hh) / 2.0;
    let mid = names(&app);
    let kept = mid.iter().find(|n| n.0 == first).expect("the kept name");
    let next = mid.iter().find(|n| n.0 == second).expect("the next name");
    assert!(kept.1 < stick && kept.2 > 0.0 && kept.2 < 1.0, "{kept:?}");
    assert!(
        (next.1 - (stick + (gap + hh) / 2.0)).abs() < 1e-9,
        "{next:?}"
    );
    assert_eq!(next.2, 1.0);
    // The hand-over: the next is where the list starts, the other gone, and its
    // clips not yet fading under it.
    app.clips.scroll = rest[1].1 - stick;
    let over = names(&app);
    assert_eq!(over.len(), 1, "{over:?}");
    assert_eq!(over[0], (second.clone(), stick, 1.0));
    let l = Layout::new(&app, short, &tokens);
    assert_eq!(l.clips.bands[1].strength, 0.0);
    // On: the next is kept and its clips pass under it.
    app.clips.scroll += tokens.space.md;
    let on = names(&app);
    assert_eq!(on, [(second, stick, 1.0)]);
    let l = Layout::new(&app, short, &tokens);
    assert_eq!(l.clips.bands[1].strength, 1.0);
}

/// when the list changes under a game's name (a new clip wraps its row,
/// a delete closes it up), the name glides from where it was with its cards
/// instead of jumping ahead of them.
#[test]
fn a_game_s_name_glides_with_its_cards_when_the_list_changes_under_it() {
    let (mut app, tokens) = with_library();
    let mut halo = app.clips.index.entries[0].clone();
    halo.id = "Clips/Halo Infinite/2026-12-05_10-00-00.mp4".into();
    halo.game = "Halo Infinite".into();
    halo.started_unix_ms = 10;
    halo.started_local = "2026-12-05T10:00:00".into();
    app.clips.index.entries.push(halo);
    app.clips.index.sort();
    app.clips.fresh = true;
    let name = |app: &App, now| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
        scene
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Text { id: "game", y, .. } => Some(*y),
                _ => None,
            })
            .next_back()
            .expect("Halo's name, the last")
    };
    let before = name(&app, at(1));
    // A sixth Roblox clip wraps its row: Halo's name moves down a row, gliding.
    let mut index = app.clips.index.clone();
    let mut new = index.entries[0].clone();
    new.id = "Clips/Roblox/2026-12-06_20-00-00.mp4".into();
    new.started_unix_ms = 9_000;
    new.started_local = "2026-12-06T20:00:00".into();
    index.entries.push(new);
    step(&mut app, &tokens, Msg::Library(Box::new(index)), at(2));
    let glide = tokens.beats(tokens.tiers.common.max_beats);
    let after = name(&app, at(2) + glide * 4);
    assert!(after > before + 1.0, "{before} -> {after}: moved down");
    assert!(
        (name(&app, at(2)) - before).abs() < 1e-6,
        "it sets off from where it was"
    );
    let mid = name(&app, at(2) + glide / 2);
    assert!(mid > before && mid < after, "{before} {mid} {after}");
    // A delete closes the row back up: it glides back.
    app.frame(at(2) + glide * 4, &tokens);
    let layout = Layout::new(&app, SIZE, &tokens);
    let trash = layout.clips.spots[0].clone();
    // Chosen with the keys, so its card carries its lens.
    let id = app.clips.index.entries[trash.entry].id.clone();
    app.clips.choose(&id, true);
    let layout = Layout::new(&app, SIZE, &tokens);
    let lens = layout.clips.lens.as_ref().expect("its lens").trash;
    let gone = at(2) + glide * 4;
    click(&mut app, &tokens, lens.center(), gone);
    assert!(
        (name(&app, gone) - after).abs() < 1e-6,
        "it sets off from where it was"
    );
    assert!(
        (name(&app, gone + glide * 4) - before).abs() < 1e-6,
        "back up a row"
    );
}

fn players(cmds: &[Cmd]) -> Vec<glint_app::app::Playing> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::Player(p) => Some(p.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_library_is_asked_for_when_its_revision_moves_and_thumbnails_once() {
    let (mut app, tokens) = with_library();
    let status = Status {
        library_revision: 3,
        ..Status::default()
    };
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Status(Box::new(status.clone())),
        at(1),
    );
    assert!(cmds.contains(&Cmd::Ask(Request::Library)));
    assert!(
        !step(&mut app, &tokens, Msg::Status(Box::new(status)), at(2))
            .contains(&Cmd::Ask(Request::Library))
    );
    let layout = Layout::new(&app, SIZE, &tokens);
    let loads = app.wants(&layout);
    assert_eq!(loads.len(), 5, "every card in view");
    assert!(
        matches!(&loads[0], Cmd::LoadThumb { path, .. } if path.ends_with("2026-12-06_14-00-00.mp4.thumb.png"))
    );
    assert!(app.wants(&layout).is_empty(), "asked once");
}

#[test]
fn a_card_opens_the_player_playing_and_escape_closes_it_back_into_its_card() {
    let (mut app, tokens) = with_library();
    let layout = Layout::new(&app, SIZE, &tokens);
    let card = layout.clips.spots[0].rect;
    step(
        &mut app,
        &tokens,
        Msg::Pointer(card.x + 5.0, card.y + 5.0),
        at(1),
    );
    let cmds = step(&mut app, &tokens, Msg::Press, at(1));
    let orders = players(&cmds);
    assert!(matches!(
        &orders[0],
        glint_app::app::Playing::Open { tracks: 2, .. }
    ));
    assert!(
        orders
            .iter()
            .any(|o| matches!(o, glint_app::app::Playing::Sync { playing: true, .. }))
    );
    assert!(app.clips.opened.is_some());
    // Space pauses, Right steps one frame on.
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Space, Mods::default()),
        at(501),
    );
    assert!(!app.playback.transport.playing);
    let before = app.playback.transport.position(at(600));
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Right, Mods::default()),
        at(600),
    );
    let after = app.playback.transport.position(at(700));
    assert!(after > before && after - before <= std::time::Duration::from_millis(17));
    // Solo the mic with its number; its gains go to the player.
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Digit(2), Mods::default()),
        at(800),
    );
    assert!(players(&cmds).contains(&glint_app::app::Playing::Gains(vec![0.0, 1.0])));
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Escape, Mods::default()),
        at(900),
    );
    assert!(
        app.clips
            .opened
            .as_ref()
            .is_some_and(|o| o.closing.is_some())
    );
    let cmds = app.frame(at(5_000), &tokens);
    assert!(players(&cmds).contains(&glint_app::app::Playing::Close));
    assert!(app.clips.opened.is_none());
}

#[test]
fn the_keyboard_selects_opens_stars_and_deletes_with_undo() {
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(1));
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(2));
    let second = app.clips.index.entries[1].id.clone();
    assert_eq!(app.clips.selected.as_deref(), Some(second.as_str()));
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Letter('F'), none), at(3));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::EditClip { id, .. }) if *id == second))
    );
    assert!(app.clips.entry(&second).expect("there").favorite);
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Delete, none), at(4));
    assert!(cmds.contains(&Cmd::Ask(Request::DeleteClip(second.clone()))));
    assert!(app.clips.toast.is_some());
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Letter('Z'), ctrl()), at(5));
    assert!(cmds.contains(&Cmd::Ask(Request::UndoDelete(second.clone()))));
    assert!(app.clips.entry(&second).is_some());
    // Enter opens the selection from the keyboard: the fast way.
    step(&mut app, &tokens, Msg::Key(Key::Enter, none), at(6));
    assert!(app.clips.opened.as_ref().is_some_and(|o| o.keyboard));
}

#[test]
fn the_selected_card_carries_a_lens_that_stars_renames_shares_and_deletes() {
    use glint_app::clips::Field;
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    let lens = |app: &App| Layout::new(app, SIZE, &tokens).clips.lens;
    assert!(lens(&app).is_none(), "nothing selected, no lens");
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(1));
    let first = app.clips.selected.clone().expect("selected");
    let l = lens(&app).expect("the lens rides the selected card");
    let layout = Layout::new(&app, SIZE, &tokens);
    let card = layout.clips.spot(l.entry).expect("on screen").rect;
    // It sits in the picture's top right corner, and its buttons win there.
    assert!(l.rect.y > card.y && l.rect.y + l.rect.h < card.y + card.h);
    assert!(l.rect.x > card.x && l.rect.x + l.rect.w < card.x + card.w);
    for (r, target) in l.buttons() {
        assert_eq!(layout.hit(r.center().0, r.center().1), target);
    }
    // Star.
    let cmds = click(&mut app, &tokens, l.star.center(), at(2));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::EditClip { id, .. }) if *id == first))
    );
    assert!(app.clips.entry(&first).expect("there").favorite);
    // Rename: the title is typed in the card's caption and kept for that clip,
    // unopened.
    click(&mut app, &tokens, l.rename.center(), at(3));
    assert_eq!(app.clips.field, Some(Field::Title));
    step(&mut app, &tokens, Msg::Text("Ace".into()), at(4));
    let typed: Vec<_> = words(&app, &tokens, at(4))
        .into_iter()
        .filter(|(id, _)| *id == "caption")
        .map(|(_, w)| w)
        .collect();
    assert!(typed.contains(&"Ace".to_owned()), "typed in the caption");
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Enter, none), at(5));
    assert!(cmds.contains(&Cmd::Ask(Request::EditClip {
        id: first.clone(),
        edit: glint_core::library::ClipEdit::Title("Ace".into()),
    })));
    assert!(app.clips.opened.is_none());
    // F2 does the same from the keyboard.
    step(&mut app, &tokens, Msg::Key(Key::F(2), none), at(6));
    assert_eq!(app.clips.field, Some(Field::Title));
    assert_eq!(app.clips.draft, "Ace");
    step(&mut app, &tokens, Msg::Key(Key::Escape, none), at(7));
    // Under the pointer, another card takes the lens, and keeps it while the
    // pointer is on the lens; off both, it goes back to the selection.
    let other = Layout::new(&app, SIZE, &tokens)
        .clips
        .spots
        .iter()
        .find(|s| app.clips.index.entries[s.entry].id != first)
        .cloned()
        .expect("another card");
    step(
        &mut app,
        &tokens,
        Msg::Pointer(other.rect.center().0, other.rect.center().1),
        at(8),
    );
    let hovered = lens(&app).expect("on the hovered card");
    assert_eq!(hovered.entry, other.entry);
    step(
        &mut app,
        &tokens,
        Msg::Pointer(hovered.star.center().0, hovered.star.center().1),
        at(9),
    );
    assert_eq!(lens(&app).expect("kept").entry, other.entry);
    step(&mut app, &tokens, Msg::Pointer(1.0, SIZE.1 - 1.0), at(10));
    assert_eq!(lens(&app).expect("back").entry, l.entry);
    // Share opens the clip with where it goes to be chosen.
    let l = lens(&app).expect("still selected");
    click(&mut app, &tokens, l.share.center(), at(11));
    assert!(app.clips.opened.as_ref().is_some_and(|o| o.id == first));
    assert!(
        app.editor.as_ref().is_some_and(|e| e.panel),
        "the export panel is open"
    );
    assert!(lens(&app).is_none(), "the lens leaves with the player");
}

/// On the editor as it now is: a lane's mute and solo, drawn smaller
/// than the hit size, take a press just above or below them, each its own.
#[test]
fn a_lane_s_mute_and_solo_take_a_press_beside_them() {
    let (app, tokens, _) = editing(None);
    let layout = Layout::new(&app, SIZE, &tokens);
    let player = layout.clips.player.clone().expect("player");
    let mut seen = 0;
    for (i, t) in player.tracks.iter().enumerate() {
        if t.mute.w <= 0.0 {
            continue;
        }
        seen += 1;
        let reach = (tokens.layout.hit - t.mute.h) / 2.0;
        assert!(reach > 2.0, "drawn smaller than the hit size");
        for (r, target) in [(t.mute, Target::Mute(i)), (t.solo, Target::Solo(i))] {
            let (x, _) = r.center();
            for y in [r.y - reach + 1.0, r.y + r.h + reach - 1.0] {
                assert_eq!(layout.hit(x, y), target, "{target:?} at {y} of {r:?}");
            }
        }
    }
    assert!(seen > 0);
}

/// a bead drawn smaller than the hit size takes a press just outside its
/// edge, over the card's picture, and the card keeps its lens and its lift while
/// the hand is there; a little further out, the card has the press.
#[test]
fn a_bead_takes_a_press_beside_it_and_the_card_keeps_its_lens() {
    let (mut app, tokens) = with_library();
    let layout = Layout::new(&app, SIZE, &tokens);
    let card = layout.clips.spot(0).expect("shown").rect;
    step(
        &mut app,
        &tokens,
        Msg::Pointer(card.center().0, card.center().1),
        at(1),
    );
    let layout = Layout::new(&app, SIZE, &tokens);
    let l = layout.clips.lens.expect("the hand's card's lens");
    let reach = (tokens.layout.hit - l.star.h) / 2.0;
    assert!(reach >= 2.0, "a bead reaches past its edge");
    let (x, below) = (l.star.center().0, l.star.y + l.star.h + reach - 0.5);
    assert_eq!(layout.hit(x, below), Target::CardStar(l.entry));
    assert_eq!(layout.hit(x, below + 1.0), Target::Card(l.entry));
    // The hand there keeps the card's lens, and a press stars it.
    step(&mut app, &tokens, Msg::Pointer(x, below), at(2));
    let layout = Layout::new(&app, SIZE, &tokens);
    assert_eq!(layout.clips.lens.as_ref().map(|l| l.entry), Some(l.entry));
    let id = app.clips.index.entries[l.entry].id.clone();
    click(&mut app, &tokens, (x, below), at(3));
    assert!(app.clips.entry(&id).expect("there").favorite);
}

/// A clip newer than all the others, as a save brings it: it comes first.
fn with_a_save(app: &App) -> glint_core::library::Index {
    let mut index = app.clips.index.clone();
    let mut new = index.entries[0].clone();
    new.id = "Clips/Roblox/2026-12-06_20-00-00.mp4".into();
    new.title.clear();
    new.started_unix_ms = 99_000_000;
    new.started_local = "2026-12-06T20:00:00".into();
    index.entries.push(new);
    index.sort();
    index
}

/// nothing waits on a card at rest. A card the pointer chose (opened,
/// then closed) keeps its accent edge but not its beads once the hand is gone; the
/// keys' choice carries them, and they ride its card where it glides.
#[test]
fn only_the_hand_s_card_or_the_keys_choice_carries_a_lens_and_it_rides_its_card() {
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    let layout = Layout::new(&app, SIZE, &tokens);
    let card = layout.clips.spot(1).expect("shown").rect;
    click(&mut app, &tokens, card.center(), at(1));
    assert!(app.clips.opened.is_some());
    step(&mut app, &tokens, Msg::Key(Key::Escape, none), at(1000));
    step(&mut app, &tokens, Msg::PointerLeft, at(1001));
    app.frame(at(3000), &tokens);
    assert!(app.clips.opened.is_none() && app.clips.selected.is_some());
    assert!(
        Layout::new(&app, SIZE, &tokens).clips.lens.is_none(),
        "no beads at rest"
    );
    // The keys choose the next: its lens is there.
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(3001));
    let chosen = app.clips.selected.clone().expect("chosen");
    let layout = Layout::new(&app, SIZE, &tokens);
    let lens = layout
        .clips
        .lens
        .expect("the keys' choice carries its lens");
    assert_eq!(app.clips.index.entries[lens.entry].id, chosen);
    // A save puts a card before it: its card glides one place on, and its beads
    // with it, never ahead of it.
    let start = layout.clips.spot(lens.entry).expect("shown").rect;
    let index = with_a_save(&app);
    step(&mut app, &tokens, Msg::Library(Box::new(index)), at(3002));
    let layout = Layout::new(&app, SIZE, &tokens);
    let lens = layout.clips.lens.expect("still its lens");
    assert_eq!(app.clips.index.entries[lens.entry].id, chosen);
    let end = layout.clips.spot(lens.entry).expect("shown").rect;
    assert!(end.x > start.x, "one place on");
    let glide = tokens.beats(tokens.tiers.common.max_beats);
    let bead_x = |now| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(&app, SIZE, &tokens);
        let scene = view(&app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
        scene
            .items
            .iter()
            .find_map(|item| match item {
                Item::Glass {
                    id: "card bead",
                    rect,
                    ..
                } => Some(rect.x),
                _ => None,
            })
            .expect("a bead")
    };
    let (rest_from, rest_to) = (lens.star.x - (end.x - start.x), lens.star.x);
    assert!(
        (bead_x(at(3002)) - rest_from).abs() < 1e-6,
        "it sets off with its card"
    );
    let mid = bead_x(at(3002) + glide / 2);
    assert!(
        mid > rest_from + 1.0 && mid < rest_to - 1.0,
        "{rest_from} {mid} {rest_to}"
    );
    assert!((bead_x(at(3002) + glide * 4) - rest_to).abs() < 1e-6);
}

/// a card's control is its clip's, whatever moves among the entries; a
/// still hand is on the card under it after the list moves, which lifts while the
/// one that left settles, its beads waiting for the hand to move.
#[test]
fn a_still_hand_and_the_keys_stay_on_their_clips_when_the_list_moves_under_them() {
    let (mut app, tokens) = with_library();
    let layout = Layout::new(&app, SIZE, &tokens);
    let first = layout.clips.spot(0).expect("shown").rect;
    let under = layout.clips.spots[0].entry;
    let was = app.clips.index.entries[under].id.clone();
    step(
        &mut app,
        &tokens,
        Msg::Pointer(first.center().0, first.center().1),
        at(1),
    );
    assert_eq!(app.hover, Target::Card(under));
    assert!(Layout::new(&app, SIZE, &tokens).clips.lens.is_some());
    // The keyboard on the third card.
    let third = layout.clips.spots[2].entry;
    let focused = app.clips.index.entries[third].id.clone();
    app.focus = Some(Target::Card(third));
    let lifted = |app: &App, id: &String, now| app.lift.at(id, now).unwrap_or(0.0);
    app.frame(at(500), &tokens);
    assert!(lifted(&app, &was, at(500)) > 0.99);
    // A save comes first: every card moves one place on.
    let index = with_a_save(&app);
    step(&mut app, &tokens, Msg::Library(Box::new(index)), at(1000));
    let new = app
        .clips
        .index
        .entries
        .iter()
        .position(|e| e.id.ends_with("20-00-00.mp4"));
    let new = new.expect("the new clip");
    // The keys stay on their clip, wherever it is among the entries now.
    let Some(Target::Card(j)) = app.focus else {
        panic!("the keys left their card: {:?}", app.focus);
    };
    assert_eq!(app.clips.index.entries[j].id, focused);
    // The hand is on the card under it now, the new one: no beads till it moves.
    assert_eq!(app.hover, Target::Card(new));
    assert!(Layout::new(&app, SIZE, &tokens).clips.lens.is_none());
    let new_id = app.clips.index.entries[new].id.clone();
    let later = at(1000) + tokens.beats(tokens.tiers.common.max_beats) * 4;
    app.frame(later, &tokens);
    assert!(
        lifted(&app, &was, later) < 0.01,
        "the card that left settles"
    );
    assert!(
        lifted(&app, &new_id, later) > 0.99,
        "the one under the hand lifts"
    );
    step(
        &mut app,
        &tokens,
        Msg::Pointer(first.center().0 + 1.0, first.center().1),
        later,
    );
    let lens = Layout::new(&app, SIZE, &tokens)
        .clips
        .lens
        .expect("its beads");
    assert_eq!(lens.entry, new);
    // A clip gone takes the keys with it.
    let mut gone = app.clips.index.clone();
    gone.entries.retain(|e| e.id != focused);
    step(&mut app, &tokens, Msg::Library(Box::new(gone)), later);
    assert_eq!(app.focus, None);
}

/// a card's right-click menu is its clip's. A save that lands while it is
/// open moves every card on, and its entries go with their clip, so Star stars the
/// clip it was opened on, never the one that took its place. Its clip gone, the
/// menu goes, from where it was (presence).
#[test]
fn a_card_s_menu_stays_on_its_clip_when_the_list_moves_under_it() {
    use glint_ui::strings as s;
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    let layout = Layout::new(&app, SIZE, &tokens);
    let spot = layout.clips.spots[0].clone();
    let id = app.clips.index.entries[spot.entry].id.clone();
    let stars = |app: &App| -> Vec<(String, bool)> {
        let e = &app.clips.index.entries;
        e.iter().map(|e| (e.id.clone(), e.favorite)).collect()
    };
    right_click(&mut app, &tokens, spot.rect.center(), at(1));
    assert_eq!(entries(&app)[1], s::STAR);
    // A save lands: every card moves one place on, the menu still open.
    let index = with_a_save(&app);
    step(&mut app, &tokens, Msg::Library(Box::new(index)), at(100));
    assert!(app.context.is_some());
    let before = stars(&app);
    let at_now = |app: &App| app.clips.index.entries.iter().position(|e| e.id == id);
    assert_ne!(at_now(&app), Some(spot.entry), "its clip moved");
    // Star, from the keys: the clip it was opened on.
    press_key(&mut app, &tokens, Key::Down, none, 110);
    press_key(&mut app, &tokens, Key::Down, none, 111);
    press_key(&mut app, &tokens, Key::Enter, none, 112);
    let after = stars(&app);
    let changed: Vec<&String> = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a != b)
        .map(|(a, _)| &a.0)
        .collect();
    assert_eq!(changed, [&id], "only its clip is starred");
    // Opened again, then its clip goes: the menu goes with it, from where it was.
    let layout = Layout::new(&app, SIZE, &tokens);
    let j = at_now(&app).expect("still there");
    let r = layout.clips.spot(j).expect("shown").rect;
    right_click(&mut app, &tokens, r.center(), at(2000));
    assert!(app.context.is_some());
    assert!(
        !rects(&app, &tokens, at(3000), "context").is_empty(),
        "drawn"
    );
    let mut gone = app.clips.index.clone();
    gone.entries.retain(|e| e.id != id);
    step(&mut app, &tokens, Msg::Library(Box::new(gone)), at(3000));
    assert!(app.context.is_none(), "it went with its clip");
    assert!(
        app.presence.going(Slot::Context, at(3010)) == 1,
        "from where it was"
    );
}

/// the keyboard is only ever on a control shown. Enter on a card's
/// delete deletes that clip once: the bead went with it, so a second Enter deletes
/// nothing. A focus left on another tab's control is let go of before a key acts,
/// so the arrows never turn a setting that cannot be seen.
#[test]
fn the_keys_never_act_on_a_control_that_is_not_shown() {
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    press_key(&mut app, &tokens, Key::Right, none, 1);
    let layout = Layout::new(&app, SIZE, &tokens);
    let lens = layout
        .clips
        .lens
        .expect("the keys' choice carries its lens");
    app.focus = Some(Target::CardTrash(lens.entry));
    let before = app.clips.index.entries.len();
    press_key(&mut app, &tokens, Key::Enter, none, 2);
    assert_eq!(app.clips.index.entries.len(), before - 1, "one deleted");
    assert_eq!(app.focus, None, "its bead went with it");
    press_key(&mut app, &tokens, Key::Enter, none, 3);
    assert_eq!(app.clips.index.entries.len(), before - 1, "and no other");
    // The keyboard on System's buffer dial, then Clips shown: the arrows move the
    // selection, never the dial left behind.
    let (mut app, tokens) = with_library();
    app.tab = Tab::System;
    place(&mut app, &tokens, Target::Dial(Dial::Buffer, 0.0));
    app.focus = Some(Target::Dial(Dial::Buffer, 0.0));
    let buffer = app.config.buffer.seconds;
    press_key(&mut app, &tokens, Key::Digit(2), ctrl(), 4);
    assert_eq!(app.tab, Tab::Clips);
    press_key(&mut app, &tokens, Key::Left, none, 5);
    press_key(&mut app, &tokens, Key::Enter, none, 6);
    assert_eq!(app.config.buffer.seconds, buffer);
    assert_eq!(app.focus, None);
}

/// Enter on a slider presses nothing: the arrows move it, and a press
/// at its start would set it to its least.
#[test]
fn enter_on_a_slider_leaves_it_where_it_is() {
    let (mut app, tokens) = system();
    place(&mut app, &tokens, Target::Dial(Dial::Buffer, 0.0));
    app.focus = Some(Target::Dial(Dial::Buffer, 0.0));
    let buffer = app.config.buffer.seconds;
    let cmds = press_key(&mut app, &tokens, Key::Enter, Mods::default(), 1);
    assert!(sections(&cmds).is_empty());
    assert_eq!(app.config.buffer.seconds, buffer);
    assert_eq!(
        app.focus,
        Some(Target::Dial(Dial::Buffer, 0.0)),
        "still on it"
    );
}

/// the keyboard on a lens's bead rings that bead; the arrows carry a
/// card's ring with the selection, so the card ringed is the one F, Delete and F2
/// act on; the sort popover opened from the keys shows the keys' line.
#[test]
fn the_keyboard_s_ring_is_on_what_its_keys_act_on() {
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    let mut fonts = Fonts::embedded();
    press_key(&mut app, &tokens, Key::Right, none, 1);
    let layout = Layout::new(&app, SIZE, &tokens);
    let lens = layout
        .clips
        .lens
        .expect("the keys' choice carries its lens");
    app.focus = Some(Target::CardStar(lens.entry));
    let scene = view(
        &app,
        &layout,
        at(2_000),
        &tokens,
        Theme::Dark,
        1.0,
        &mut fonts,
    );
    let s = tokens.space.xs;
    let ringed = scene.items.iter().filter(|i| i.id() == "focus").any(|i| {
        let r = i.bounds();
        (r.x - (lens.star.x - s)).abs() < 1e-6 && (r.w - (lens.star.w + 2.0 * s)).abs() < 1e-6
    });
    assert!(ringed, "the star bead ringed");
    // The ring on the chosen card goes with the arrows.
    let chosen = app.clips.selected.clone().expect("chosen");
    let at_chosen = app.clips.index.entries.iter().position(|e| e.id == chosen);
    app.focus = at_chosen.map(Target::Card);
    press_key(&mut app, &tokens, Key::Right, none, 3);
    let now = app.clips.selected.clone().expect("chosen");
    assert_ne!(now, chosen);
    let Some(Target::Card(i)) = app.focus else {
        panic!("{:?}", app.focus);
    };
    assert_eq!(app.clips.index.entries[i].id, now);
    // Tab to the sort, Enter: its popover, with the keys' line on its first.
    app.focus = Some(Target::Sort);
    press_key(&mut app, &tokens, Key::Enter, none, 4);
    assert!(app.arranger.open);
    let layout = Layout::new(&app, SIZE, &tokens);
    let scene = view(
        &app,
        &layout,
        at(5_000),
        &tokens,
        Theme::Dark,
        1.0,
        &mut fonts,
    );
    assert!(scene.items.iter().any(|i| i.id() == "arrange line"));
}

/// the hand on a card's lens, in the gaps between its beads too, keeps
/// the card lifted, so its beads stay whole; a press there is no bead's. F2 renames
/// the chosen card, and only its caption shows the title typed, whatever card the
/// keyboard has come to.
#[test]
fn a_card_stays_lifted_between_its_beads_and_only_the_chosen_one_is_typed_in() {
    use glint_app::clips::Field;
    let (mut app, tokens) = with_library();
    let spots = Layout::new(&app, SIZE, &tokens).clips.spots;
    let spot = spots.first().cloned().expect("a card");
    let id = app.clips.index.entries[spot.entry].id.clone();
    let (x, y) = spot.rect.center();
    step(&mut app, &tokens, Msg::Pointer(x, y), at(100));
    let l = Layout::new(&app, SIZE, &tokens)
        .clips
        .lens
        .expect("its lens");
    assert_eq!(l.entry, spot.entry);
    // Between two beads: the lens's glass, no bead's.
    let (a, b) = if l.star.x < l.rename.x {
        (l.star, l.rename)
    } else {
        (l.rename, l.star)
    };
    let gap = ((a.x + a.w + b.x) / 2.0, a.center().1);
    assert!(gap.0 > a.x + a.w && gap.0 < b.x, "a gap");
    let layout = Layout::new(&app, SIZE, &tokens);
    assert_eq!(layout.hit(gap.0, gap.1), Target::None);
    step(&mut app, &tokens, Msg::Pointer(gap.0, gap.1), at(2000));
    assert!(
        (app.lift.at(&id, at(4000)).unwrap_or(0.0) - 1.0).abs() < 1e-6,
        "still lifted"
    );
    assert_eq!(
        Layout::new(&app, SIZE, &tokens).clips.lens.map(|l| l.entry),
        Some(spot.entry)
    );
    // Off the lens and the card: it settles.
    step(&mut app, &tokens, Msg::Pointer(1.0, SIZE.1 - 1.0), at(5000));
    assert!(
        app.lift.at(&id, at(8000)).unwrap_or(0.0).abs() < 1e-6,
        "settled"
    );
    // The first card chosen, the keyboard's focus on another, F2: only the chosen
    // caption is typed in.
    let none = Mods::default();
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(9000));
    let chosen = app.clips.selected.clone().expect("chosen");
    let other = spots
        .iter()
        .find(|s| app.clips.index.entries[s.entry].id != chosen)
        .expect("another card");
    app.focus = Some(Target::Card(other.entry));
    step(&mut app, &tokens, Msg::Key(Key::F(2), none), at(9100));
    assert_eq!(app.clips.field, Some(Field::Title));
    step(&mut app, &tokens, Msg::Text("Zed".into()), at(9200));
    let typed = words(&app, &tokens, at(9200))
        .into_iter()
        .filter(|(id, w)| *id == "caption" && w.contains("Zed"))
        .count();
    assert_eq!(typed, 1, "one caption shows the title typed");
}

#[test]
fn the_card_under_the_pointer_or_selected_lends_the_sky_its_hue() {
    use glint_ui::scene::Picture;
    let (mut app, tokens) = with_library();
    let tint = |key: u64, bgra: [u8; 4]| Picture {
        key,
        width: 4,
        height: 4,
        bgra: std::sync::Arc::from([bgra; 16].concat()),
    };
    let ids: Vec<_> = app
        .clips
        .index
        .entries
        .iter()
        .map(|e| e.thumbnail.clone().expect("thumb"))
        .collect();
    app.clips
        .thumbs
        .insert(ids[0].clone(), Some(tint(1, [220, 40, 40, 255])));
    app.clips
        .thumbs
        .insert(ids[1].clone(), Some(tint(2, [40, 220, 40, 255])));
    // Nothing selected or under the pointer: the sky keeps its own lights.
    app.frame(at(1), &tokens);
    assert!(!app.glow.lent());
    // Under the pointer: read at once.
    let layout = Layout::new(&app, SIZE, &tokens);
    let card = |layout: &Layout, i: usize| layout.clips.spot(i).expect("on screen").rect;
    step(
        &mut app,
        &tokens,
        Msg::Pointer(card(&layout, 0).center().0, card(&layout, 0).center().1),
        at(2),
    );
    app.frame(at(3), &tokens);
    assert!(app.glow.lent());
    assert_eq!(app.glow_from, Some(1));
    // Another card: read at once, not on the next beat.
    step(
        &mut app,
        &tokens,
        Msg::Pointer(card(&layout, 1).center().0, card(&layout, 1).center().1),
        at(4),
    );
    app.frame(at(5), &tokens);
    assert_eq!(app.glow_from, Some(2));
    // Off the cards with one selected: the selected one lights it.
    app.clips.selected = Some(app.clips.index.entries[0].id.clone());
    step(&mut app, &tokens, Msg::Pointer(1.0, SIZE.1 - 1.0), at(6));
    app.frame(at(7), &tokens);
    assert_eq!(app.glow_from, Some(1));
    // Nothing: given back.
    app.clips.selected = None;
    app.frame(at(8), &tokens);
    assert!(!app.glow.lent());
    // An open clip lends it the frame playing.
    let from = card(&layout, 0);
    click(&mut app, &tokens, from.center(), at(9));
    assert!(app.clips.opened.is_some());
    app.player_frame = Some(tint(3, [220, 120, 40, 255]));
    app.frame(at(20_000), &tokens);
    assert!(app.glow.lent());
    assert_eq!(app.glow_from, Some(3));
}

#[test]
fn ctrl_f_searches_as_typed_and_a_title_is_typed_and_kept() {
    let (mut app, tokens) = with_library();
    step(&mut app, &tokens, Msg::Key(Key::Letter('F'), ctrl()), at(1));
    step(&mut app, &tokens, Msg::Text("14:00".into()), at(2));
    assert_eq!(app.clips.order().len(), 1);
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Escape, Mods::default()),
        at(3),
    );
    assert_eq!(app.clips.order().len(), 5);
    // In the player: F2 names the clip.
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Right, Mods::default()),
        at(4),
    );
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Enter, Mods::default()),
        at(5),
    );
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::F(2), Mods::default()),
        at(6),
    );
    step(&mut app, &tokens, Msg::Text("Ace".into()), at(7));
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Backspace, Mods::default()),
        at(8),
    );
    step(&mut app, &tokens, Msg::Text("e!".into()), at(9));
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Enter, Mods::default()),
        at(10),
    );
    assert!(cmds.iter().any(|c| matches!(
        c,
        Cmd::Ask(Request::EditClip { edit: glint_core::library::ClipEdit::Title(t), .. }) if t == "Ace!"
    )));
}

// ---- the editor ----------------------------------------------------------------------

/// The first clip open in the player from the keyboard, its companions read:
/// `saved` is the edit list beside it, if any.
fn editing(saved: Option<glint_core::edits::EditList>) -> (App, Tokens, String) {
    let (mut app, tokens) = with_library();
    for e in &mut app.clips.index.entries {
        (e.width, e.height) = (1920, 1080);
    }
    let none = Mods::default();
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(1));
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Enter, none), at(2));
    let id = app.clips.opened.as_ref().expect("open").id.clone();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::LoadEditor { id: i, .. } if *i == id))
    );
    assert!(cmds.iter().any(|c| matches!(c, Cmd::LoadFilm { .. })));
    step(
        &mut app,
        &tokens,
        Msg::EditorLoaded(Box::new(glint_app::editor::Loaded {
            id: id.clone(),
            edits: saved,
            peaks: None,
            webcam: None,
        })),
        at(3),
    );
    // Paused at 3 s.
    step(&mut app, &tokens, Msg::Key(Key::Space, none), at(4));
    app.playback
        .transport
        .seek(std::time::Duration::from_secs(3), at(4));
    (app, tokens, id)
}

fn saved(cmds: &[Cmd]) -> Vec<glint_core::edits::EditList> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::Ask(Request::SaveEdits { edits, .. }) => Some((**edits).clone()),
            _ => None,
        })
        .collect()
}

fn key(app: &mut App, tokens: &Tokens, key: Key, mods: Mods, now: Timestamp) -> Vec<Cmd> {
    step(app, tokens, Msg::Key(key, mods), now)
}

/// The keyboard's ring in the open clip rides what
/// it is round. On the player's own controls it comes in as they do, once the
/// picture has landed; on the timeline's handle it grows with the handle; in the
/// export panel it settles in with the panel's content. At rest it is round the
/// control, whole, under the chrome.
#[test]
fn the_keyboard_s_ring_in_the_open_clip_rides_what_it_is_round() {
    let (opened, tokens, _) = editing(None);
    let none = Mods::default();
    let player = |app: &App| Layout::new(app, SIZE, &tokens).clips.player.expect("open");
    // The player's controls: none of the ring before they land, then whole.
    let mut app = opened.clone();
    app.focus = Some(Target::PlayPause);
    step(&mut app, &tokens, Msg::PointerLeft, at(5));
    let play = ring_round(player(&app).play, &tokens);
    let early = rings(&app, &tokens, at(100));
    assert!(early.iter().all(|(.., o)| *o < 1e-9), "{early:?}");
    let late = rings(&app, &tokens, at(3_000));
    assert_eq!(late.len(), 1, "{late:?}");
    assert!(
        near(late[0].0, play) && (late[0].2 - 1.0).abs() < 1e-9,
        "{late:?}"
    );
    // Under the chrome: drawn before the Island's glass.
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(&app, SIZE, &tokens);
    let scene = view(
        &app,
        &layout,
        at(3_000),
        &tokens,
        Theme::Dark,
        1.0,
        &mut fonts,
    );
    let ring_at = scene.items.iter().position(|i| i.id() == "focus");
    let island_at = scene.items.iter().position(|i| i.id() == "island");
    assert!(
        ring_at.zip(island_at).is_some_and(|(r, i)| r < i),
        "{ring_at:?} under {island_at:?}"
    );

    // The timeline's handle: the ring grows with it.
    let mut app = opened.clone();
    app.focus = Some(Target::Scrub(0.0));
    step(&mut app, &tokens, Msg::PointerLeft, at(5));
    let scrub = ring_round(player(&app).scrub, &tokens);
    let growing = rings(&app, &tokens, at(20));
    assert_eq!(growing.len(), 1, "{growing:?}");
    assert!(growing[0].0.h < scrub.h - 1e-6, "{growing:?} {scrub:?}");
    let grown = rings(&app, &tokens, at(3_000));
    assert!(near(grown[0].0, scrub), "{grown:?} {scrub:?}");

    // The export panel, opened from the keys: its first place's ring settles in
    // with the panel's content, then rests round it.
    let mut app = opened;
    app.focus = Some(Target::ExportPanel);
    step(&mut app, &tokens, Msg::PointerLeft, at(4_000));
    key(&mut app, &tokens, Key::Enter, none, at(5_000));
    key(&mut app, &tokens, Key::Tab, none, at(5_001));
    let Some(Target::RenderTo(n)) = app.focus else {
        panic!("on the panel's tiles: {:?}", app.focus);
    };
    let tile = tile(&player(&app).panel.expect("the panel"), n);
    let coming = rings(&app, &tokens, at(5_010));
    assert!(coming.iter().all(|(.., o)| *o < 1.0), "{coming:?}");
    let settled = rings(&app, &tokens, at(8_000));
    assert!(
        settled
            .iter()
            .any(|(r, radius, o)| near(*r, ring_round(tile, &tokens))
                && (radius - (tokens.shape.radius_md + tokens.space.xs)).abs() < 1e-6
                && (o - 1.0).abs() < 1e-9),
        "{settled:?} round {tile:?}"
    );
}

#[test]
fn the_keys_cut_at_the_playhead_and_undo_and_redo_are_exact_and_saved() {
    let (mut app, tokens, id) = editing(None);
    let none = Mods::default();
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let fresh = app.editor.as_ref().expect("editor").edits().clone();
    let cut = saved(&key(&mut app, &tokens, Key::Letter('C'), none, at(10)));
    assert_eq!(cut.len(), 1, "one save per change");
    assert_eq!(cut[0].pieces.len(), 2);
    assert_eq!(cut[0].pieces[0].to_us, 3_000_000);
    app.playback
        .transport
        .seek(std::time::Duration::from_secs(6), at(11));
    let cut2 = saved(&key(&mut app, &tokens, Key::Letter('C'), none, at(11)));
    assert_eq!(cut2[0].pieces.len(), 3);
    // Delete lifts the piece under the playhead (no longer the clip).
    app.playback
        .transport
        .seek(std::time::Duration::from_secs(4), at(12));
    let cmds = key(&mut app, &tokens, Key::Delete, none, at(12));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::Ask(Request::DeleteClip(_))))
    );
    assert!(cmds.contains(&Cmd::Cue(cue::DELETE)));
    let lifted = saved(&cmds);
    assert_eq!(lifted[0].pieces.len(), 2);
    assert_eq!(lifted[0].pieces[1].gap_us, 3_000_000, "a gap where it was");
    assert_eq!(lifted[0].duration(), 10_000_000);
    // Shift+Delete in the gap closes it.
    let closed = saved(&key(&mut app, &tokens, Key::Delete, shift, at(13)));
    assert_eq!(closed[0].pieces[1].gap_us, 0);
    assert_eq!(closed[0].duration(), 7_000_000);
    // Back, all the way, exactly; then forward again.
    let undo = |app: &mut App, t| saved(&key(app, &tokens, Key::Letter('Z'), ctrl(), at(t)));
    assert_eq!(undo(&mut app, 14), lifted);
    assert_eq!(undo(&mut app, 15), cut2);
    assert_eq!(undo(&mut app, 16), cut);
    assert_eq!(undo(&mut app, 17), vec![fresh]);
    assert!(undo(&mut app, 18).is_empty(), "nothing left to undo");
    let redo_shift = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    assert_eq!(
        saved(&key(
            &mut app,
            &tokens,
            Key::Letter('Z'),
            redo_shift,
            at(19)
        )),
        cut
    );
    assert_eq!(
        saved(&key(&mut app, &tokens, Key::Letter('Y'), ctrl(), at(20))),
        cut2
    );
    // Every save names the open clip.
    let cmds = key(&mut app, &tokens, Key::Letter('M'), none, at(21));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::SaveEdits { id: i, .. }) if *i == id))
    );
    assert!(cmds.contains(&Cmd::Cue(cue::MARKER)));
    // Escape still closes the player.
    key(&mut app, &tokens, Key::Escape, none, at(22));
    assert!(
        app.clips
            .opened
            .as_ref()
            .is_some_and(|o| o.closing.is_some())
    );
}

#[test]
fn in_and_out_trim_the_piece_and_the_playhead_keeps_its_frame() {
    let (mut app, tokens, _) = editing(None);
    let none = Mods::default();
    let trimmed = saved(&key(&mut app, &tokens, Key::Letter('I'), none, at(10)));
    assert_eq!(trimmed[0].pieces[0].from_us, 3_000_000);
    assert_eq!(
        app.playback.transport.position(at(10)),
        std::time::Duration::ZERO,
        "the frame that was under the playhead starts the timeline"
    );
    assert_eq!(
        app.playback.transport.duration,
        std::time::Duration::from_secs(7)
    );
    app.playback
        .transport
        .seek(std::time::Duration::from_secs(5), at(11));
    let out = saved(&key(&mut app, &tokens, Key::Letter('O'), none, at(12)));
    assert_eq!(out[0].pieces[0].to_us, 8_000_000);
    // S turns snapping off and on; it is not an edit.
    let cmds = key(&mut app, &tokens, Key::Letter('S'), none, at(13));
    assert!(saved(&cmds).is_empty());
    assert!(!app.editor.as_ref().expect("editor").snapping);
}

#[test]
fn a_piece_is_selected_trimmed_by_its_edges_and_carried_to_a_new_place() {
    use glint_core::edits::{EditList, Piece};
    let piece = |from: u64, to: u64| Piece {
        gap_us: 0,
        from_us: from * 1_000_000,
        to_us: to * 1_000_000,
        ..Default::default()
    };
    let mut edits = EditList::new("x", 10_000_000, 2);
    edits.pieces = vec![piece(0, 2), piece(2, 6), piece(6, 10)];
    let (mut app, tokens, _) = editing(Some(edits));
    let none = Mods::default();
    app.editor.as_mut().expect("editor").snapping = false;
    let film = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("player")
        .film;
    let x_of = |app: &App, s: f64| {
        app.editor
            .as_ref()
            .expect("editor")
            .x_of((s * 1_000_000.0) as u64, film)
    };
    let y = film.y + film.h / 2.0;
    let selection = |app: &App| app.editor.as_ref().expect("editor").selection();
    // A click on the middle piece selects it, with the select cue; the playhead
    // goes there.
    let x = x_of(&app, 4.0);
    let cmds = click(&mut app, &tokens, (x, y), at(10));
    assert_eq!(selection(&app), Some(1));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    let drag = |app: &mut App, from: f64, to: f64, t: u64| -> Vec<Cmd> {
        step(app, &tokens, Msg::Pointer(from, y), at(t));
        let mut cmds = step(app, &tokens, Msg::Press, at(t));
        cmds.extend(step(
            app,
            &tokens,
            Msg::Pointer((from + to) / 2.0, y),
            at(t + 1),
        ));
        cmds.extend(step(app, &tokens, Msg::Pointer(to, y), at(t + 2)));
        cmds.extend(step(app, &tokens, Msg::Release, at(t + 3)));
        cmds
    };
    // Its right edge a second left: the tail is trimmed and the gap after it
    // takes the second, so the last piece stays put. One save.
    let (from, to) = (x_of(&app, 6.0), x_of(&app, 5.0));
    let trimmed = saved(&drag(&mut app, from, to, 20));
    assert_eq!(trimmed.len(), 1);
    assert_eq!(trimmed[0].pieces[1].to_us, 5_000_000);
    assert_eq!(trimmed[0].pieces[2].gap_us, 1_000_000);
    assert_eq!(trimmed[0].spans()[2].start, 6_000_000);
    // Its left edge a second right: the head, the same way.
    let (from, to) = (x_of(&app, 2.0), x_of(&app, 3.0));
    let headed = saved(&drag(&mut app, from, to, 30));
    assert_eq!(headed[0].pieces[1].from_us, 3_000_000);
    assert_eq!(headed[0].pieces[1].gap_us, 1_000_000);
    assert_eq!(headed[0].spans()[1].end, 5_000_000);
    // One undo step each.
    let undo = saved(&key(&mut app, &tokens, Key::Letter('Z'), ctrl(), at(40)));
    assert_eq!(undo, trimmed);
    saved(&key(&mut app, &tokens, Key::Letter('Z'), ctrl(), at(41)));
    // Carried past the last piece: it lands after it, what it left closes up.
    let (from, to) = (x_of(&app, 4.0), x_of(&app, 9.5));
    let cmds = drag(&mut app, from, to, 50);
    let carried = saved(&cmds);
    assert_eq!(carried.len(), 1);
    let froms: Vec<u64> = carried[0]
        .pieces
        .iter()
        .map(|p| p.from_us / 1_000_000)
        .collect();
    assert_eq!(froms, [0, 6, 2]);
    assert_eq!(carried[0].duration(), 10_000_000);
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(
        selection(&app),
        Some(2),
        "it stays selected where it landed"
    );
    // Pressed and let go where it was: not a move; the playhead goes there.
    let x = x_of(&app, 8.0);
    assert!(saved(&drag(&mut app, x, x + 1.0, 60)).is_empty());
    assert_eq!(
        app.playback.transport.position(at(64)),
        std::time::Duration::from_secs(8)
    );
    // Alt+Left carries it back a place; Delete takes the selection, not the
    // piece at the playhead.
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    let back = saved(&key(&mut app, &tokens, Key::Left, alt, at(70)));
    let froms: Vec<u64> = back[0]
        .pieces
        .iter()
        .map(|p| p.from_us / 1_000_000)
        .collect();
    assert_eq!(froms, [0, 2, 6]);
    assert_eq!(selection(&app), Some(1));
    app.playback
        .transport
        .seek(std::time::Duration::from_millis(500), at(71));
    let lifted = saved(&key(&mut app, &tokens, Key::Delete, none, at(72)));
    assert_eq!(lifted[0].pieces[0].from_us, 0, "the first piece stays");
    assert_eq!(lifted[0].pieces.len(), 2);
    assert_eq!(selection(&app), None);
    // Escape lets go of a selection before it closes the player.
    let x = x_of(&app, 1.0);
    click(&mut app, &tokens, (x, y), at(80));
    assert_eq!(selection(&app), Some(0));
    key(&mut app, &tokens, Key::Escape, none, at(81));
    assert_eq!(selection(&app), None);
    assert!(
        app.clips
            .opened
            .as_ref()
            .is_some_and(|o| o.closing.is_none())
    );
}

#[test]
fn the_player_plays_the_timeline_jumping_at_cuts_and_waiting_in_gaps() {
    use glint_app::app::Playing;
    use glint_core::edits::{EditList, Piece};
    use std::time::Duration;
    let mut edits = EditList::new("x", 10_000_000, 2);
    edits.pieces = vec![
        Piece {
            gap_us: 0,
            from_us: 0,
            to_us: 2_000_000,
            ..Default::default()
        },
        Piece {
            gap_us: 1_000_000,
            from_us: 5_000_000,
            to_us: 7_000_000,
            ..Default::default()
        },
    ];
    let (mut app, tokens, _) = editing(Some(edits));
    assert_eq!(app.playback.transport.duration, Duration::from_secs(5));
    app.playback.transport.seek(Duration::ZERO, at(100));
    let cmds = key(&mut app, &tokens, Key::Space, Mods::default(), at(100));
    assert!(players(&cmds).contains(&Playing::Sync {
        position: Duration::ZERO,
        playing: true,
        speed: 1.0,
        tape: 1.0,
    }));
    assert!(
        app.frame(at(1_600), &tokens).is_empty(),
        "within a piece the decoder runs on"
    );
    // The gap: the decoder waits on the piece's last frame; the picture is black.
    let gap = players(&app.frame(at(2_300), &tokens));
    assert!(
        matches!(gap[..], [Playing::Sync { playing: false, position, .. }] if position < Duration::from_secs(2) && position > Duration::from_millis(1_950)),
        "{gap:?}"
    );
    assert!(app.in_gap(at(2_300)));
    assert!(app.frame(at(2_600), &tokens).is_empty(), "told once");
    // After it, the clip plays on from 5 s.
    let jump = players(&app.frame(at(3_200), &tokens));
    assert!(
        matches!(jump[..], [Playing::Sync { playing: true, position, .. }] if position.abs_diff(Duration::from_millis(5_100)) < Duration::from_millis(2)),
        "{jump:?}"
    );
    assert_eq!(
        app.source_position(at(3_500)),
        Duration::from_millis(5_400),
        "the shell's decoder runs in clip time"
    );
    // At the end it stops, on the last piece's last picture: the end is no gap.
    let end = players(&app.frame(at(5_200), &tokens));
    assert!(
        end.iter()
            .any(|p| matches!(p, Playing::Sync { playing: false, position, .. } if position.abs_diff(Duration::from_millis(7_000)) < Duration::from_millis(40)))
        , "{end:?}"
    );
    assert!(!app.in_gap(at(5_200)), "the last picture holds");
    assert!(!app.playback.transport.playing);
}

/// a clip's derived mix (track 1, everything mixed) repeats the tracks
/// after it, so the player neither shows nor plays it; they are heard instead.
#[test]
fn a_derived_mix_has_no_lane_and_is_not_heard() {
    let (mut app, tokens) = with_library();
    for e in &mut app.clips.index.entries {
        (e.width, e.height) = (1920, 1080);
        e.tracks.insert(
            0,
            glint_core::library::Track {
                role: glint_core::config::TrackRole::Mix,
                name: "Roblox + Mic".into(),
                derived: true,
            },
        );
    }
    let none = Mods::default();
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(1));
    step(&mut app, &tokens, Msg::Key(Key::Enter, none), at(2));
    let layout = Layout::new(&app, SIZE, &tokens);
    let player = layout.clips.player.clone().expect("player");
    assert_eq!(player.lanes.len(), 3);
    assert_eq!(player.lanes[0], Rect::default());
    assert!(player.lanes[1].h > 0.0 && player.lanes[2].y > player.lanes[1].y);
    let targets: Vec<Target> = layout
        .clips
        .targets(&app.clips)
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    assert!(!targets.contains(&Target::Mute(0)));
    assert!(targets.contains(&Target::Mute(1)) && targets.contains(&Target::Mute(2)));
    let mix = &app.playback.mix;
    assert_eq!((mix.gain(0), mix.gain(1), mix.gain(2)), (0.0, 1.0, 1.0));
}

/// a card the pointer rests on reads its moments once; then the hand's
/// place across it picks the moment shown, an accent line runs along its foot as
/// far as the hand, and a click opens the clip at the moment shown. A sweep across
/// the list reads nothing.
#[test]
fn a_card_rested_on_shows_its_moments_under_the_hand_and_opens_at_the_one_shown() {
    use glint_ui::scene::{Item, Picture};
    let (mut app, tokens) = with_library();
    let layout = Layout::new(&app, SIZE, &tokens);
    let (first, second) = (layout.clips.spots[0].clone(), layout.clips.spots[1].clone());
    let id = app.clips.index.entries[first.entry].id.clone();
    let r = first.rect;
    let (x, y) = (r.x + r.w * 0.75, r.y + r.h / 2.0);
    let dwell = tokens.beats(tokens.motion.library.scrub_dwell_beats);
    let asked = |cmds: &[Cmd]| {
        cmds.iter().find_map(|c| match c {
            Cmd::LoadMoments { id, video, fit } => Some((id.clone(), video.clone(), *fit)),
            _ => None,
        })
    };
    // Passing over a card reads nothing.
    let s = second.rect;
    step(&mut app, &tokens, Msg::Pointer(s.x + 4.0, s.y + 4.0), at(0));
    step(&mut app, &tokens, Msg::Pointer(x, y), at(0) + dwell / 2);
    assert_eq!(
        asked(&app.frame(at(0) + dwell, &tokens)),
        None,
        "passed over"
    );
    // Resting on it: frames keep coming until it is asked for, once.
    let came = at(0) + dwell / 2;
    assert!(app.animating(&tokens, came + dwell / 4));
    let (asked_id, video, fit) = asked(&app.frame(came + dwell, &tokens)).expect("asked");
    assert_eq!(asked_id, id);
    assert_eq!(fit, (r.w, r.h));
    assert!(video.ends_with(std::path::Path::new(&id)), "{video:?}");
    assert_eq!(asked(&app.frame(came + dwell * 2, &tokens)), None, "once");
    // Its moments arrive, in any order: 0 s, 8 s, 5 s.
    let picture = |key| Picture {
        key,
        width: 2,
        height: 2,
        bgra: std::sync::Arc::from(vec![0u8; 16]),
    };
    let later = came + dwell * 2;
    for (at_us, key) in [(0, 70), (8_000_000, 78), (5_000_000, 75)] {
        step(
            &mut app,
            &tokens,
            Msg::Moment(id.clone(), at_us, picture(key)),
            later,
        );
    }
    // Three quarters along a 10 s clip: the 5 s moment, and the line that far.
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(&app, SIZE, &tokens);
    let scene = view(&app, &layout, later, &tokens, Theme::Dark, 1.0, &mut fonts);
    let shown: Vec<u64> = scene
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Image {
                id: "thumb",
                picture,
                ..
            } if picture.key >= 70 && picture.key <= 78 => Some(picture.key),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [75]);
    let line = scene
        .items
        .iter()
        .find_map(|item| match item {
            Item::Fill {
                id: "moment line",
                rect,
                ..
            } => Some(*rect),
            _ => None,
        })
        .expect("the line");
    let inner = r.w - 2.0 * tokens.layout.hairline;
    assert!(line.w > 0.6 * inner && line.w < 0.75 * inner, "{line:?}");
    // A click opens it at the moment shown.
    click(&mut app, &tokens, (x, y), later);
    assert!(app.clips.opened.is_some());
    assert_eq!(
        app.playback.transport.position(later),
        std::time::Duration::from_secs(5)
    );
}

#[test]
fn the_open_clip_takes_the_stage_with_its_controls_in_view_in_a_small_window() {
    let (mut app, tokens, id) = editing(None);
    // Three more tracks (apps'), as a clip with Discord's voices and music has.
    let entry = app
        .clips
        .index
        .entries
        .iter_mut()
        .find(|e| e.id == id)
        .expect("entry");
    for name in ["Discord", "Spotify", "Chrome"] {
        entry.tracks.push(glint_core::library::Track {
            role: glint_core::config::TrackRole::App,
            name: name.into(),
            derived: false,
        });
    }
    for size in [(960.0, 600.0), SIZE] {
        let layout = Layout::new(&app, size, &tokens);
        let player = layout.clips.player.clone().expect("player");
        // Head row over the picture, the handle under it; export in the head
        // row, before close, and nothing over the picture.
        assert!(player.title.y + player.title.h <= player.video.y);
        assert!(player.video.y + player.video.h <= player.handle.y);
        let b = player.export_button;
        assert!(
            b.y + b.h <= player.video.y && b.x + b.w <= player.close.x,
            "{size:?}: export {b:?} in the head row"
        );
        assert!(player.crop.is_none(), "the crop shows only with the panel");
        // Every control is in the window and none covers another: each takes
        // the pointer at its middle.
        let inside = |r: &glint_ui::scene::Rect| {
            r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= size.0 && r.y + r.h <= size.1
        };
        for (r, target) in &layout.order {
            assert!(inside(r), "{size:?}: {target:?} at {r:?}");
            let (x, y) = r.center();
            assert!(
                layout.hit(x, y).same(*target),
                "{size:?}: {target:?} at {r:?} is covered by {:?}",
                layout.hit(x, y)
            );
        }
        // A lane's head sits level with its lane, left of the timeline.
        for (spot, lane) in player.tracks.iter().zip(&player.lanes) {
            assert!((spot.row.y - lane.y).abs() < 1e-9);
            assert!(spot.row.x + spot.row.w <= player.scrub.x);
        }
        // The panel, open: in the window, under its button, every control of it
        // taking the pointer at its middle and the keyboard kept in it; its glass
        // takes a press, and anywhere else closes it.
        let mut open = app.clone();
        open.editor.as_mut().expect("editor").panel = true;
        let layout = Layout::new(&open, size, &tokens);
        let player = layout.clips.player.clone().expect("player");
        let panel = player.panel.clone().expect("panel");
        assert!(inside(&panel.rect), "{size:?}: the panel {:?}", panel.rect);
        assert!(panel.rect.y >= player.export_button.y + player.export_button.h);
        assert_eq!(layout.order.len(), 1 + panel.targets().len());
        for (r, target) in &layout.order {
            let (x, y) = r.center();
            assert!(
                layout.hit(x, y).same(*target),
                "{size:?}: {target:?} at {r:?} is covered by {:?}",
                layout.hit(x, y)
            );
        }
        let glass = (panel.rect.x + 2.0, panel.rect.y + panel.rect.h / 2.0);
        assert_eq!(layout.hit(glass.0, glass.1), Target::None);
        assert_eq!(layout.hit(2.0, size.1 - 2.0), Target::Dismiss);
    }
}

#[test]
fn mute_and_volume_are_the_exports_and_a_volume_drag_is_one_step() {
    use glint_app::app::Playing;
    let (mut app, tokens, _) = editing(None);
    let layout = Layout::new(&app, SIZE, &tokens);
    let player = layout.clips.player.expect("player");
    let mute = player.tracks[1].mute.center();
    let cmds = click(&mut app, &tokens, mute, at(10));
    let off = saved(&cmds);
    assert_eq!(off.len(), 1);
    assert!(!off[0].track(1).on);
    assert!(players(&cmds).contains(&Playing::Gains(vec![1.0, 0.0])));
    // Solo only listens: nothing is saved.
    let solo = player.tracks[0].solo.center();
    assert!(saved(&click(&mut app, &tokens, solo, at(11))).is_empty());
    click(&mut app, &tokens, solo, at(12));
    // A volume drag: heard as it moves, saved once when let go, undone at once.
    let slider = player.tracks[0].volume;
    let y = slider.y + slider.h / 2.0;
    step(
        &mut app,
        &tokens,
        Msg::Pointer(slider.x + slider.w * 0.8, y),
        at(20),
    );
    let mut cmds = step(&mut app, &tokens, Msg::Press, at(20));
    for f in [0.6, 0.4, 0.5] {
        cmds.extend(step(
            &mut app,
            &tokens,
            Msg::Pointer(slider.x + slider.w * f, y),
            at(21),
        ));
    }
    assert!(saved(&cmds).is_empty(), "nothing saved mid-drag");
    let released = saved(&step(&mut app, &tokens, Msg::Release, at(22)));
    assert_eq!(released.len(), 1);
    assert!((released[0].track(0).volume - 0.5).abs() < 0.01);
    let back = saved(&key(&mut app, &tokens, Key::Letter('Z'), ctrl(), at(23)));
    assert_eq!(back[0].track(0).volume, 1.0, "the whole drag is one step");
    assert!(!back[0].track(1).on, "the mute before it stays");
}

#[test]
fn a_crop_shape_and_its_drag_are_saved_once_each() {
    use glint_core::edits::Aspect;
    let (mut app, tokens, _) = editing(None);
    open_panel(&mut app, &tokens, at(9));
    let layout = Layout::new(&app, SIZE, &tokens);
    let player = layout.clips.player.expect("player");
    let tall = player
        .panel
        .as_ref()
        .and_then(|m| m.shapes.iter().find(|(a, _)| *a == Some(Aspect::Tall)))
        .expect("tall")
        .1;
    let cropped = saved(&click(&mut app, &tokens, tall.center(), at(10)));
    let crop = cropped[0].crop().expect("crop");
    assert!((crop.center().0 - 0.5).abs() < 1e-9);
    assert!((crop.w * 1920.0 / (crop.h * 1080.0) - 9.0 / 16.0).abs() < 1e-6);
    let layout = Layout::new(&app, SIZE, &tokens);
    let on = layout
        .clips
        .player
        .as_ref()
        .and_then(|p| p.crop)
        .expect("on the picture");
    let (cx, cy) = on.center();
    step(&mut app, &tokens, Msg::Pointer(cx, cy), at(20));
    step(&mut app, &tokens, Msg::Press, at(20));
    for dx in [20.0, 60.0, 100.0] {
        assert!(saved(&step(&mut app, &tokens, Msg::Pointer(cx + dx, cy), at(21))).is_empty());
    }
    let moved = saved(&step(&mut app, &tokens, Msg::Release, at(22)));
    assert_eq!(moved.len(), 1);
    assert!(moved[0].crop().expect("crop").center().0 > 0.55);
    // The wheel over the picture zooms the crop.
    let zoomed = saved(&step(&mut app, &tokens, Msg::Scroll(-60.0), at(23)));
    let frame = app.editor.as_ref().expect("editor").frame();
    assert!(zoomed[0].crop().expect("crop").zoom(frame) > 1.0);
}

#[test]
fn the_open_clips_title_is_typed_in_place_kept_on_enter_or_a_press_elsewhere_and_escape_cancels() {
    use glint_app::clips::Field;
    let (mut app, tokens, id) = editing(None);
    let none = Mods::default();
    let title = |app: &App| {
        Layout::new(app, SIZE, &tokens)
            .clips
            .player
            .as_ref()
            .expect("player")
            .title
    };
    let renamed = |cmds: &[Cmd], to: &str| {
        cmds.contains(&Cmd::Ask(Request::EditClip {
            id: id.clone(),
            edit: glint_core::library::ClipEdit::Title(to.into()),
        }))
    };
    // Under the pointer it is the title's; a press types in it, Enter keeps it.
    let at_px = title(&app).center();
    step(&mut app, &tokens, Msg::Pointer(at_px.0, at_px.1), at(1));
    assert_eq!(app.hover, Target::Title);
    click(&mut app, &tokens, at_px, at(2));
    assert_eq!(app.clips.field, Some(Field::Title));
    step(&mut app, &tokens, Msg::Text("Ace".into()), at(3));
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Enter, none), at(4));
    assert!(renamed(&cmds, "Ace"), "{cmds:?}");
    assert_eq!(app.clips.field, None);
    // Escape lets a draft go.
    click(&mut app, &tokens, at_px, at(5));
    step(&mut app, &tokens, Msg::Text(" clutch".into()), at(6));
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Escape, none), at(7));
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::Ask(Request::EditClip { .. })))
    );
    assert_eq!(app.clips.field, None);
    assert!(
        app.editor.is_some(),
        "Escape leaves the field, not the clip"
    );
    // A press elsewhere keeps what was typed.
    click(&mut app, &tokens, at_px, at(8));
    step(&mut app, &tokens, Msg::Text("!".into()), at(9));
    let picture = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .as_ref()
        .expect("player")
        .picture
        .center();
    let cmds = click(&mut app, &tokens, picture, at(10));
    assert!(renamed(&cmds, "Ace!"), "{cmds:?}");
    // From the keyboard: it is first in the order, and F2 types in it.
    let layout = Layout::new(&app, SIZE, &tokens);
    assert_eq!(layout.order.first().map(|(_, t)| *t), Some(Target::Title));
    step(&mut app, &tokens, Msg::Key(Key::F(2), none), at(11));
    assert_eq!(app.clips.field, Some(Field::Title));
    assert_eq!(app.clips.draft, "Ace!");
}

#[test]
fn in_the_export_panel_up_and_down_go_a_row_and_left_and_right_walk_round() {
    let (mut app, tokens, _) = editing(None);
    let none = Mods::default();
    let press = |app: &mut App, k: Key| {
        key(app, &tokens, k, none, at(10));
        app.focus.expect("focus")
    };
    // Enter on its button opens it from the keyboard, on the chosen place: with
    // none chosen, the first.
    app.focus = Some(Target::ExportPanel);
    assert_eq!(press(&mut app, Key::Enter), Target::RenderTo(1));
    // Down: its size caps under it, then the shapes; then on to export.
    assert!(matches!(press(&mut app, Key::Down), Target::Cap(_)));
    let mut steps = 0;
    while press(&mut app, Key::Down) != Target::Export {
        steps += 1;
        assert!(steps < 5, "export is the bottom row");
    }
    assert_eq!(press(&mut app, Key::Down), Target::Export, "it stays");
    // Up: from export, across its middle, a shape; then a destination; then the
    // button, where it stays.
    while !matches!(press(&mut app, Key::Up), Target::Aspect(_) | Target::Uncrop) {
        steps += 1;
        assert!(steps < 8);
    }
    while !matches!(press(&mut app, Key::Up), Target::RenderTo(_)) {
        steps += 1;
        assert!(steps < 10);
    }
    assert_eq!(press(&mut app, Key::Up), Target::ExportPanel);
    assert_eq!(press(&mut app, Key::Up), Target::ExportPanel, "it stays");
    // Left and Right walk the order round.
    assert_eq!(press(&mut app, Key::Right), Target::RenderTo(1));
    assert_eq!(press(&mut app, Key::Right), Target::RenderTo(2));
    assert_eq!(press(&mut app, Key::Left), Target::RenderTo(1));
    assert_eq!(press(&mut app, Key::Left), Target::ExportPanel);
}

#[test]
fn the_export_panel_springs_from_its_button_keeps_the_keyboard_and_closes_on_a_press_outside() {
    use glint_core::edits::Aspect;
    let (mut app, tokens, _) = editing(None);
    let panel = |app: &App| app.editor.as_ref().expect("editor").panel;
    let shapes = |app: &App| {
        let layout = Layout::new(app, SIZE, &tokens);
        layout
            .clips
            .player
            .as_ref()
            .and_then(|p| p.panel.clone())
            .expect("panel")
            .shapes
    };
    let shape = |app: &App, a: Option<Aspect>| {
        shapes(app)
            .into_iter()
            .find(|(s, _)| *s == a)
            .expect("offered")
            .1
            .center()
    };
    let pick = |app: &mut App, a: Option<Aspect>, now: Timestamp| {
        let at_px = shape(app, a);
        click(app, &tokens, at_px, now)
    };
    // Closed, nothing of it is on screen and the picture has no crop to move.
    let layout = Layout::new(&app, SIZE, &tokens);
    let player = layout.clips.player.clone().expect("player");
    assert!(player.crop.is_none());
    assert!(
        !layout
            .order
            .iter()
            .any(|(_, t)| matches!(t, Target::RenderTo(_) | Target::Export))
    );
    // Its button opens it on its spring, with the select cue.
    open_panel(&mut app, &tokens, at(10));
    let opening = app.editor.as_ref().expect("editor").panel_motion;
    assert!(opening.moving(at(11)), "it springs open");
    let k = opening.value(true, at(11));
    assert!(k > 0.0 && k < 1.0, "{k}");
    // Tab walks only its controls and its button, round and round.
    let layout = Layout::new(&app, SIZE, &tokens);
    let order: Vec<Target> = layout.order.iter().map(|(_, t)| *t).collect();
    for _ in 0..order.len() + 2 {
        key(&mut app, &tokens, Key::Tab, Mods::default(), at(400));
        let focus = app.focus.expect("focus");
        assert!(order.iter().any(|t| t.same(focus)), "{focus:?} outside it");
    }
    // A shape, then the whole picture again: each one save.
    let tall = saved(&pick(&mut app, Some(Aspect::Tall), at(500)));
    assert!(tall[0].crop().is_some());
    // With a crop, a press on the picture just off its frame takes hold of it.
    let layout = Layout::new(&app, SIZE, &tokens);
    let player = layout.clips.player.clone().expect("player");
    let (frame, picture) = (player.crop.expect("shown"), player.picture);
    assert!(frame.x > picture.x + 4.0, "the tall crop leaves the sides");
    assert_eq!(
        layout.hit(picture.x + 2.0, picture.center().1),
        Target::Crop
    );
    let whole = saved(&pick(&mut app, None, at(510)));
    assert!(whole[0].crop().is_none());
    assert!(
        saved(&pick(&mut app, None, at(520))).is_empty(),
        "already whole"
    );
    // Shorts holds the picture upright: choosing it crops, and another shape
    // is refused until another destination is chosen.
    let cmds = choose(&mut app, &tokens, 2, at(530));
    assert_eq!(app.render_to, Some(1));
    let held = saved(&cmds)[0].crop().expect("upright");
    let frame = app.editor.as_ref().expect("editor").frame();
    assert_eq!(Aspect::of(&held, frame), Some(Aspect::Tall));
    for refused in [Some(Aspect::Square), None] {
        let cmds = pick(&mut app, refused, at(540));
        assert_eq!(cmds, vec![Cmd::Cue(cue::FAILED)], "{refused:?}");
    }
    // A file holds no shape: on the export page the whole picture is had again.
    choose(&mut app, &tokens, 0, at(550));
    let whole = page_press(
        &mut app,
        &tokens,
        |p| p.shapes.iter().find(|(s, _)| s.is_none()).map(|(_, r)| *r),
        at(560),
    );
    assert!(!saved(&whole).is_empty());
    // A press outside closes it, and the crop leaves the picture with it.
    open_panel(&mut app, &tokens, at(590));
    click(&mut app, &tokens, (2.0, SIZE.1 - 2.0), at(600));
    assert!(!panel(&app));
    let layout = Layout::new(&app, SIZE, &tokens);
    assert!(layout.clips.player.as_ref().expect("player").crop.is_none());
    // Another place closes it, as it does any popover; the clip waits open.
    open_panel(&mut app, &tokens, at(700));
    key(&mut app, &tokens, Key::Digit(1), ctrl(), at(800));
    assert_eq!(app.tab, Tab::Studio);
    key(&mut app, &tokens, Key::Digit(2), ctrl(), at(900));
    assert_eq!(app.tab, Tab::Clips);
    assert!(app.editor.is_some() && !panel(&app));
    // Ctrl+E opens the export page and renders; the page, a place
    // and not a popover, waits open across another tab as the clip does.
    let cmds = key(&mut app, &tokens, Key::Letter('E'), ctrl(), at(1_000));
    let page = |app: &App| app.editor.as_ref().expect("editor").page;
    assert!(page(&app) && !panel(&app));
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Ask(_))), "{cmds:?}");
    key(&mut app, &tokens, Key::Digit(1), ctrl(), at(1_100));
    key(&mut app, &tokens, Key::Digit(2), ctrl(), at(1_200));
    assert!(page(&app));
}

#[test]
fn an_export_follows_its_job_settles_once_with_its_cue_and_a_refusal_ends_it() {
    use glint_core::ipc::{ExportState, ExportStatus, Failure, Response};
    let (mut app, tokens, id) = editing(None);
    // An earlier export of this clip is still in the status.
    let mut status = Status {
        export: Some(ExportStatus {
            job: 4,
            clip: id.clone(),
            state: ExportState::Done("Exports/Roblox/old-edit.mp4".into()),
            preset: String::new(),
            attempt: 0,
        }),
        ..Status::default()
    };
    step(
        &mut app,
        &tokens,
        Msg::Status(Box::new(status.clone())),
        at(5),
    );
    let cmds = key(&mut app, &tokens, Key::Letter('E'), ctrl(), at(10));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::Export { id: i, .. }) if *i == id))
    );
    let news = |app: &mut App, status: &Status, t| {
        step(app, &tokens, Msg::Status(Box::new(status.clone())), at(t))
    };
    assert!(
        !news(&mut app, &status, 11).contains(&Cmd::Cue("saved")),
        "the old job is not this one"
    );
    status.export = Some(ExportStatus {
        job: 5,
        clip: id.clone(),
        state: ExportState::Running(0.4),
        preset: String::new(),
        attempt: 0,
    });
    news(&mut app, &status, 12);
    let x = app.editor.as_ref().and_then(|e| e.export).expect("export");
    assert_eq!((x.job, x.share), (Some(5), 0.4));
    status.export = Some(ExportStatus {
        job: 5,
        clip: id,
        state: ExportState::Done("Exports/Roblox/new-edit.mp4".into()),
        preset: String::new(),
        attempt: 0,
    });
    assert!(news(&mut app, &status, 13).contains(&Cmd::Cue("saved")));
    assert!(app.animating(&tokens, at(100)), "it settles");
    assert!(!app.animating(&tokens, at(2_000)));
    assert!(
        !news(&mut app, &status, 14).contains(&Cmd::Cue("saved")),
        "once"
    );
    // A change, back in the editor: the button stands for the new edit again.
    key(&mut app, &tokens, Key::Escape, Mods::default(), at(15));
    key(&mut app, &tokens, Key::Letter('C'), Mods::default(), at(15));
    assert!(app.editor.as_ref().expect("editor").export.is_none());
    // Refused (one is running elsewhere): it ends with the failed cue.
    key(&mut app, &tokens, Key::Letter('E'), ctrl(), at(16));
    let cmds = step(
        &mut app,
        &tokens,
        Msg::ExportAnswer(Response::Failed(Failure::Busy)),
        at(17),
    );
    assert!(cmds.contains(&Cmd::Cue(cue::FAILED)));
    assert!(app.editor.as_ref().expect("editor").export.is_none());
    // Running, a second press stops it.
    key(&mut app, &tokens, Key::Letter('E'), ctrl(), at(18));
    let cmds = key(&mut app, &tokens, Key::Letter('E'), ctrl(), at(19));
    assert!(cmds.contains(&Cmd::Ask(Request::CancelExport)));
}

/// Opens the export panel with its button, when it is closed.
fn open_panel(app: &mut App, tokens: &Tokens, now: Timestamp) {
    if app.editor.as_ref().is_some_and(|e| e.panel) {
        return;
    }
    // From the export page, back to the editor first.
    if app.editor.as_ref().is_some_and(|e| e.page) {
        key(app, tokens, Key::Escape, Mods::default(), now);
    }
    let layout = Layout::new(app, SIZE, tokens);
    let button = layout.clips.player.as_ref().expect("player").share;
    assert!(click(app, tokens, button.center(), now).contains(&Cmd::Cue(cue::SELECT)));
    assert!(app.editor.as_ref().expect("editor").panel, "it opened");
}

/// Opens the export page from the head row's export button.
fn open_page(app: &mut App, tokens: &Tokens, now: Timestamp) {
    if app.editor.as_ref().is_some_and(|e| e.page) {
        return;
    }
    // An open share panel takes a press outside it to close: Escape it first.
    if app.editor.as_ref().is_some_and(|e| e.panel) {
        key(app, tokens, Key::Escape, Mods::default(), now);
    }
    let layout = Layout::new(app, SIZE, tokens);
    let button = layout.clips.player.as_ref().expect("player").export_button;
    assert!(click(app, tokens, button.center(), now).contains(&Cmd::Cue(cue::SELECT)));
    assert!(app.editor.as_ref().expect("editor").page, "it opened");
}

/// Destination `n`'s tile in `panel` (0 a file, `n + 1` a preset).
fn tile(panel: &glint_app::clips_view::ExportPanel, n: usize) -> glint_ui::scene::Rect {
    panel
        .tiles
        .iter()
        .find(|(m, _)| *m == n)
        .map(|(_, r)| *r)
        .expect("offered")
}

/// Clicks destination `n` (0 a file, `n + 1` a preset): a file on the export
/// page, a preset in the share panel, opening it first.
fn choose(app: &mut App, tokens: &Tokens, n: usize, now: Timestamp) -> Vec<Cmd> {
    let layout = if n == 0 {
        open_page(app, tokens, now);
        Layout::new(app, SIZE, tokens)
    } else {
        open_panel(app, tokens, now);
        Layout::new(app, SIZE, tokens)
    };
    let player = layout.clips.player.as_ref().expect("player");
    let panel = if n == 0 {
        player.page.as_ref().map(|g| g.panel.clone())
    } else {
        player.panel.clone()
    };
    let r = tile(&panel.expect("the panel"), n);
    assert_eq!(layout.hit(r.center().0, r.center().1), Target::RenderTo(n));
    click(app, tokens, r.center(), now)
}

/// Clicks the export page's control `pick` finds, opening the page first.
fn page_press(
    app: &mut App,
    tokens: &Tokens,
    pick: impl Fn(&glint_app::clips_view::ExportPanel) -> Option<glint_ui::scene::Rect>,
    now: Timestamp,
) -> Vec<Cmd> {
    open_page(app, tokens, now);
    let layout = Layout::new(app, SIZE, tokens);
    let page = layout.clips.player.as_ref().and_then(|p| p.page.clone());
    let r = pick(&page.expect("the page").panel).expect("on screen");
    let (x, y) = r.center();
    assert!(layout.hit(x, y) != Target::None, "{r:?} takes the pointer");
    click(app, tokens, (x, y), now)
}

/// Clicks the export panel's control `pick` finds, opening the panel first.
fn press(
    app: &mut App,
    tokens: &Tokens,
    pick: impl Fn(&glint_app::clips_view::ExportPanel) -> Option<glint_ui::scene::Rect>,
    now: Timestamp,
) -> Vec<Cmd> {
    open_panel(app, tokens, now);
    let layout = Layout::new(app, SIZE, tokens);
    let panel = layout.clips.player.as_ref().and_then(|p| p.panel.clone());
    let at_px = pick(&panel.expect("the panel"))
        .expect("on screen")
        .center();
    click(app, tokens, at_px, now)
}

/// the export button's light under the hand comes and goes on the hover's
/// spring, as every wash does, rather than blinking on and off.
#[test]
fn the_export_button_s_light_fades_in_and_out_under_the_hand() {
    let (mut app, tokens, _) = editing(None);
    open_panel(&mut app, &tokens, at(10));
    let layout = Layout::new(&app, SIZE, &tokens);
    let panel = layout.clips.player.as_ref().and_then(|p| p.panel.clone());
    let (x, y) = panel.expect("the panel").export.center();
    // Drawn as the shell draws: each scene's washes kept for when the hand leaves.
    let lit = |app: &mut App, now: Timestamp| -> f64 {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
        let hover = app.hover;
        app.touch
            .keep(&scene.items, layout.regions(), hover, now, &tokens);
        scene
            .items
            .iter()
            .find_map(|item| match item {
                Item::Fill {
                    id: "export hover",
                    opacity,
                    ..
                } => Some(*opacity),
                _ => None,
            })
            .unwrap_or(0.0)
    };
    step(&mut app, &tokens, Msg::Pointer(x, y), at(2000));
    let (start, mid, whole) = (
        lit(&mut app, at(2000)),
        lit(&mut app, at(2030)),
        lit(&mut app, at(2600)),
    );
    assert!(start < mid && mid < whole, "{start} {mid} {whole}");
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(3000));
    let going = lit(&mut app, at(3030));
    assert!(going > 0.0 && going < whole, "it fades out: {going}");
    // Over the button's accent, not under it, where it would not show.
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(&app, SIZE, &tokens);
    let scene = view(
        &app,
        &layout,
        at(3030),
        &tokens,
        Theme::Dark,
        1.0,
        &mut fonts,
    );
    let place = |id: &str| scene.items.iter().position(|i| i.id() == id);
    assert!(
        place("export hover") > place("export"),
        "drawn over the accent"
    );
    assert!(lit(&mut app, at(4000)) <= 1e-9, "gone");
}

/// a well's wash under the hand (here an export destination's
/// tile) is a wash like any other, coming and going on the hover's spring rather
/// than blinking.
#[test]
fn a_well_s_wash_fades_in_and_out_under_the_hand() {
    let (mut app, tokens, _) = editing(None);
    open_panel(&mut app, &tokens, at(10));
    let layout = Layout::new(&app, SIZE, &tokens);
    let panel = layout.clips.player.as_ref().and_then(|p| p.panel.clone());
    let (x, y) = tile(&panel.expect("the panel"), 2).center();
    assert_eq!(layout.hit(x, y), Target::RenderTo(2));
    let lit = |app: &mut App, now: Timestamp| -> f64 {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
        let hover = app.hover;
        app.touch
            .keep(&scene.items, layout.regions(), hover, now, &tokens);
        scene
            .items
            .iter()
            .find_map(|item| match item {
                Item::Fill {
                    id: "ground hover",
                    opacity,
                    ..
                } => Some(*opacity),
                _ => None,
            })
            .unwrap_or(0.0)
    };
    assert_eq!(lit(&mut app, at(1000)), 0.0, "not under the hand yet");
    step(&mut app, &tokens, Msg::Pointer(x, y), at(2000));
    let (start, mid, whole) = (
        lit(&mut app, at(2000)),
        lit(&mut app, at(2030)),
        lit(&mut app, at(2600)),
    );
    assert!(start < mid && mid < whole, "{start} {mid} {whole}");
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(3000));
    let going = lit(&mut app, at(3030));
    assert!(going > 0.0 && going < whole, "it fades out: {going}");
    assert!(lit(&mut app, at(4000)) <= 1e-9, "gone");
}

/// Studio's lens grows out of the source chosen; the same source moved
/// forward or back keeps its lens as it is, and another source chosen grows it
/// again.
#[test]
fn studio_s_lens_stays_when_its_source_moves_and_grows_for_another() {
    let (mut app, tokens) = app();
    assert_eq!(app.tab, Tab::Studio);
    assert!(app.studio.profile.sources().len() >= 2, "two sources");
    app.studio.selected = Some(1);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(100));
    assert!(app.presence.coming(Slot::Lens, at(110)), "it grows");
    assert!(!app.presence.coming(Slot::Lens, at(2000)));
    assert_ne!(app.studio.reorder(false), glint_app::studio::Edit::None);
    assert_eq!(app.studio.selected, Some(0));
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(2100));
    assert!(
        !app.presence.coming(Slot::Lens, at(2110)),
        "the same source: it stays"
    );
    app.studio.selected = Some(1);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(3000));
    assert!(
        app.presence.coming(Slot::Lens, at(3010)),
        "another source: it grows again"
    );
}

/// the lens is its source's place, not its look. Another
/// source chosen that looks exactly like the first (a copy of it) is still another
/// source: the first's lens and box go, and the new one's grow, rather than sliding
/// across. Moved along the list by its row, the same source keeps them.
#[test]
fn a_lens_grows_again_for_a_source_that_only_looks_the_same() {
    let (mut app, tokens) = app();
    let copy = app.studio.profile.sources()[0].clone();
    app.studio.profile.sources_mut()[1] = copy;
    app.studio.selected = Some(0);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(100));
    assert!(!rects(&app, &tokens, at(2000), "lens").is_empty(), "drawn");
    app.studio.selected = Some(1);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(2100));
    assert!(
        app.presence.coming(Slot::Lens, at(2110)),
        "another source: it grows"
    );
    assert_eq!(
        app.presence.going(Slot::Lens, at(2110)),
        1,
        "the first goes"
    );
    assert!(app.presence.coming(Slot::Selection, at(2110)));
    // Carried down the list by its row: the same source, its lens kept.
    assert!(!app.presence.coming(Slot::Lens, at(4000)));
    app.studio.lift(1);
    assert!(app.studio.lift_to(0));
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(4100));
    assert!(!app.presence.coming(Slot::Lens, at(4110)), "it stays");
    assert_eq!(app.presence.going(Slot::Lens, at(4110)), 0);
}

/// an export the service refuses leaves its button warm (the ember), which
/// keeps the frames coming while it arrives; the next export puts it out.
#[test]
fn a_failed_export_leaves_an_ember_until_the_next() {
    use glint_core::ipc::{Failure, Response};
    let (mut app, tokens, _) = editing(None);
    press(&mut app, &tokens, |p| Some(p.export), at(10));
    assert!(app.editor.as_ref().expect("editor").exporting());
    let cmds = step(
        &mut app,
        &tokens,
        Msg::ExportAnswer(Response::Failed(Failure::Busy)),
        at(11),
    );
    assert_eq!(cmds, [Cmd::Cue(cue::FAILED)]);
    assert_eq!(app.editor.as_ref().expect("editor").ember, Some(at(11)));
    assert!(app.animating(&tokens, at(11)));
    press(&mut app, &tokens, |p| Some(p.export), at(20));
    let e = app.editor.as_ref().expect("editor");
    assert!(e.exporting());
    assert_eq!(e.ember, None);
}

/// a place whose cap is too small for the clip can still be chosen when a
/// larger cap it offers takes it; its render waits for that cap to be picked, and a
/// cap too small refuses.
#[test]
fn a_larger_cap_is_never_hidden_behind_a_small_one() {
    let (mut app, tokens, _) = editing(None);
    let discord = &mut app.presets.presets[0];
    discord.size_mb = 0.01;
    discord.caps = vec![0.01, 50.0, 500.0];
    assert!(app.destination_open(1), "a larger cap takes the clip");
    assert!(!app.destination_fits(1), "its own cap does not");
    choose(&mut app, &tokens, 1, at(10));
    assert_eq!(app.render_to, Some(0));
    assert!(!app.cap_fits(0, 0) && app.cap_fits(0, 1));
    // Export as set: refused.
    let cmds = press(&mut app, &tokens, |p| Some(p.export), at(11));
    assert_eq!(cmds, [Cmd::Cue(cue::FAILED)]);
    // The cap too small refuses; 50 MB is picked and renders.
    let cmds = press(
        &mut app,
        &tokens,
        |p| p.caps.first().map(|(_, r)| *r),
        at(12),
    );
    assert_eq!(cmds, [Cmd::Cue(cue::FAILED)]);
    let cmds = press(
        &mut app,
        &tokens,
        |p| p.caps.get(1).map(|(_, r)| *r),
        at(13),
    );
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)), "{cmds:?}");
    assert!(app.destination_fits(1));
    let cmds = press(&mut app, &tokens, |p| Some(p.export), at(14));
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            Cmd::Ask(Request::Share { preset, .. }) if preset.size_mb == 50.0
        )),
        "{cmds:?}"
    );
}

/// a place that offers more than one size cap (Discord: 10, 50, 500 MB)
/// shows them in the export panel once it is chosen; choosing one sets it at once,
/// asks for it to be kept in `presets.toml`, and the share asks for that cap. A
/// place with one cap shows none.
#[test]
fn discord_s_cap_is_chosen_in_the_panel_and_kept() {
    let (mut app, tokens, _) = editing(None);
    // The export as edited: no caps.
    choose(&mut app, &tokens, 0, at(10));
    let caps = |app: &App| {
        Layout::new(app, SIZE, &tokens)
            .clips
            .player
            .as_ref()
            .and_then(|p| p.panel.clone())
            .expect("the panel")
            .caps
    };
    assert!(caps(&app).is_empty());
    // Discord: its three.
    choose(&mut app, &tokens, 1, at(11));
    assert_eq!(app.render_to, Some(0));
    let offered: Vec<f64> = caps(&app).iter().map(|(c, _)| *c).collect();
    assert_eq!(offered, [10.0, 50.0, 500.0]);
    let cmds = press(
        &mut app,
        &tokens,
        |p| p.caps.get(1).map(|(_, r)| *r),
        at(12),
    );
    assert_eq!(
        cmds,
        [
            Cmd::SetCap {
                preset: "Discord".into(),
                size_mb: 50.0
            },
            Cmd::Cue(cue::SELECT)
        ]
    );
    assert_eq!(app.presets.presets[0].size_mb, 50.0);
    // Chosen again: nothing to do.
    assert!(
        press(
            &mut app,
            &tokens,
            |p| p.caps.get(1).map(|(_, r)| *r),
            at(13)
        )
        .is_empty()
    );
    // X has one cap: none shown. Back on Discord, its cap is the one chosen.
    choose(&mut app, &tokens, 3, at(14));
    assert!(caps(&app).is_empty());
    choose(&mut app, &tokens, 1, at(15));
    assert_eq!(caps(&app).len(), 3);
    // The share carries it.
    let cmds = press(&mut app, &tokens, |p| Some(p.export), at(16));
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            Cmd::Ask(Request::Share { preset, .. }) if preset.size_mb == 50.0
        )),
        "{cmds:?}"
    );
}

#[test]
fn a_share_asks_for_its_preset_lands_on_the_clipboard_and_can_be_revealed_and_sent() {
    use glint_core::ipc::{ExportState, ExportStatus, Failure, Response};
    let (mut app, tokens, id) = editing(None);
    step(&mut app, &tokens, Msg::Webhook(true), at(5));
    // Too long for its preset: refused here, with the failed cue.
    let mut presets = glint_core::presets::Presets::default();
    presets.presets[1].max_seconds = 1.0;
    step(
        &mut app,
        &tokens,
        Msg::Presets(Box::new(presets.clone())),
        at(6),
    );
    let cmds = choose(&mut app, &tokens, 2, at(7));
    assert!(cmds.contains(&Cmd::Cue(cue::FAILED)));
    assert!(!cmds.iter().any(|c| matches!(c, Cmd::Ask(_))));
    assert_eq!(
        app.render_to,
        Some(0),
        "not chosen: the first, opened on, stays"
    );
    assert!(
        app.editor.as_ref().expect("editor").panel,
        "the panel stays open"
    );
    key(&mut app, &tokens, Key::Escape, Mods::default(), at(7));
    assert!(
        !app.editor.as_ref().expect("editor").panel,
        "Escape closes it"
    );
    assert_eq!(app.focus, Some(Target::ExportPanel), "back on its button");
    // The first preset: chosen, then rendered to, as the file says.
    let cmds = choose(&mut app, &tokens, 1, at(8));
    assert_eq!(app.render_to, Some(0));
    assert!(
        !cmds.iter().any(|c| matches!(c, Cmd::Ask(_))),
        "a choice renders nothing"
    );
    let cmds = press(&mut app, &tokens, |p| Some(p.export), at(8));
    let asked = cmds.iter().find_map(|c| match c {
        Cmd::Ask(Request::Share {
            id: i,
            preset,
            ladder,
            ..
        }) => Some((i.clone(), preset.clone(), ladder.clone())),
        _ => None,
    });
    let (asked_id, preset, ladder) = asked.expect("a share asked for");
    assert_eq!(asked_id, id);
    assert_eq!(*preset, presets.presets[0]);
    assert_eq!(*ladder, presets.ladder);
    // While it runs, where renders go is held: another place refuses a press.
    assert_eq!(
        press(&mut app, &tokens, |p| p.tiles.get(2).map(|t| t.1), at(10)),
        [Cmd::Cue(cue::FAILED)]
    );
    assert_eq!(app.render_to, Some(0));
    let mut status = Status::default();
    let news = |app: &mut App, status: &Status, t| {
        step(app, &tokens, Msg::Status(Box::new(status.clone())), at(t))
    };
    status.export = Some(ExportStatus {
        job: 1,
        clip: id,
        state: ExportState::Running(0.5),
        preset: "Discord".into(),
        attempt: 2,
    });
    news(&mut app, &status, 11);
    let x = app.editor.as_ref().and_then(|e| e.export).expect("share");
    assert_eq!((x.preset, x.attempt, x.share), (Some(0), 2, 0.5));
    // Done: on the clipboard at once, and copy, reveal and send appear.
    let made = "Exports/Roblox/2026-12-06_10-00-00-discord.mp4";
    status.export = Some(ExportStatus {
        state: ExportState::Done(made.into()),
        ..status.export.clone().expect("share")
    });
    let cmds = news(&mut app, &status, 12);
    assert!(cmds.contains(&Cmd::Cue("saved")));
    let path = cmds.iter().find_map(|c| match c {
        Cmd::CopyFile(path) => Some(path.clone()),
        _ => None,
    });
    let path = path.expect("copied");
    assert!(
        path.ends_with("Exports/Roblox/2026-12-06_10-00-00-discord.mp4"),
        "{path:?}"
    );
    let reveal = press(&mut app, &tokens, |p| p.reveal, at(20));
    assert!(reveal.contains(&Cmd::Reveal(path.clone())));
    let copy = press(&mut app, &tokens, |p| p.copy, at(21));
    assert!(copy.contains(&Cmd::CopyFile(path.clone())));
    let send = press(&mut app, &tokens, |p| p.send, at(22));
    assert!(send.contains(&Cmd::Send(path)));
    assert_eq!(
        press(&mut app, &tokens, |p| p.send, at(23)),
        [Cmd::Cue(cue::FAILED)],
        "once while it is on its way"
    );
    assert!(step(&mut app, &tokens, Msg::Sent(true), at(24)).contains(&Cmd::Cue("saved")));
    // A failed copy says so.
    assert_eq!(
        step(&mut app, &tokens, Msg::Copied(false), at(25)),
        vec![Cmd::Cue(cue::FAILED)]
    );
    // A share the service refuses ends with the failed cue; running, a second
    // press on the render button, or Ctrl+E, stops it.
    key(&mut app, &tokens, Key::Letter('C'), Mods::default(), at(26));
    press(&mut app, &tokens, |p| Some(p.export), at(27));
    let cmds = step(
        &mut app,
        &tokens,
        Msg::ExportAnswer(Response::Failed(Failure::Busy)),
        at(28),
    );
    assert!(cmds.contains(&Cmd::Cue(cue::FAILED)));
    // From the keyboard: Escape closes the panel onto its button, Enter opens
    // it onto the chosen destination, the arrows walk to X, the last, passing
    // by a place that cannot take the edits, and Enter chooses it.
    key(&mut app, &tokens, Key::Escape, Mods::default(), at(29));
    assert!(!app.editor.as_ref().expect("editor").panel);
    key(&mut app, &tokens, Key::Enter, Mods::default(), at(29));
    assert!(app.editor.as_ref().expect("editor").panel);
    assert_eq!(app.focus, Some(Target::RenderTo(1)));
    let closed: Vec<usize> = (2..3).filter(|n| !app.destination_open(*n)).collect();
    assert!(!closed.is_empty(), "a place too small for the edits");
    for _ in 0..2 - closed.len() {
        key(&mut app, &tokens, Key::Right, Mods::default(), at(29));
        assert!(
            !matches!(app.focus, Some(Target::RenderTo(n)) if closed.contains(&n)),
            "{:?}",
            app.focus
        );
    }
    assert_eq!(app.focus, Some(Target::RenderTo(3)));
    key(&mut app, &tokens, Key::Enter, Mods::default(), at(29));
    assert_eq!(app.render_to, Some(2));
    let cmds = key(&mut app, &tokens, Key::Letter('E'), ctrl(), at(29));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::Share { .. })))
    );
    let cmds = key(&mut app, &tokens, Key::Letter('E'), ctrl(), at(30));
    assert!(cmds.contains(&Cmd::Ask(Request::CancelExport)));
    // A file is the export page's first place: in the clip's own format it is
    // the export as edited.
    choose(&mut app, &tokens, 0, at(31));
    assert_eq!(app.render_to, None);
    let cmds = page_press(&mut app, &tokens, |p| Some(p.export), at(32));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::Export { .. })))
    );
}

#[test]
fn the_webcam_pictures_reopen_the_player_and_their_filmstrip() {
    use glint_app::app::Playing;
    let (mut app, tokens) = with_library();
    for e in &mut app.clips.index.entries {
        e.webcam = true;
    }
    let none = Mods::default();
    step(&mut app, &tokens, Msg::Key(Key::Right, none), at(1));
    step(&mut app, &tokens, Msg::Key(Key::Enter, none), at(2));
    let id = app.clips.opened.as_ref().expect("open").id.clone();
    let mut edits = glint_core::edits::EditList::new(&id, 10_000_000, 2);
    edits.webcam = true;
    let cmds = step(
        &mut app,
        &tokens,
        Msg::EditorLoaded(Box::new(glint_app::editor::Loaded {
            id,
            edits: Some(edits),
            peaks: None,
            webcam: Some((640, 480)),
        })),
        at(3),
    );
    let reopened = players(&cmds);
    assert!(
        matches!(&reopened[0], Playing::Open { pictures: Some(p), path, .. } if p.to_string_lossy().ends_with(".webcam.mp4") && path.to_string_lossy().ends_with(".mp4") && !path.to_string_lossy().ends_with(".webcam.mp4")),
        "{reopened:?}"
    );
    let film = cmds
        .iter()
        .find_map(|c| match c {
            Cmd::LoadFilm { video } => Some(video.clone()),
            _ => None,
        })
        .expect("filmstrip");
    assert!(film.to_string_lossy().ends_with(".webcam.mp4"));
    // Pictures of the clip's own file, read before the switch, are not shown.
    let picture = |key| glint_ui::scene::Picture {
        key,
        width: 1,
        height: 1,
        bgra: std::sync::Arc::from(vec![0u8; 4]),
    };
    let clip = film.with_file_name(
        film.file_name()
            .expect("name")
            .to_string_lossy()
            .replace(".webcam", ""),
    );
    step(&mut app, &tokens, Msg::Film(clip, 0, picture(1)), at(4));
    step(&mut app, &tokens, Msg::Film(film, 0, picture(2)), at(5));
    let shown: Vec<u64> = app
        .editor
        .as_ref()
        .expect("editor")
        .film
        .iter()
        .map(|(_, p)| p.key)
        .collect();
    assert_eq!(shown, vec![2]);
    // The export panel's camera switches back: one undo step, the clip's
    // pictures again.
    let cmds = press(&mut app, &tokens, |p| p.webcam, at(6));
    assert!(!saved(&cmds)[0].webcam);
    assert!(
        players(&cmds)
            .iter()
            .any(|p| matches!(p, Playing::Open { pictures: None, .. }))
    );
}

#[test]
fn the_title_bar_works_from_every_tab() {
    let (mut app, tokens) = app();
    let centre = |r: glint_ui::scene::Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let bar = |app: &App| Layout::new(app, SIZE, &tokens);
    for from in Tab::ALL {
        for to in Tab::ALL {
            app.tab = from;
            // The idle Island opens on a press; then the place is chosen, and it closes.
            let l = bar(&app);
            let (x, y) = centre(l.chrome.nav);
            assert_eq!(l.hit(x, y), Target::Island);
            click(&mut app, &tokens, (x, y), at(0));
            assert!(app.island.open);
            let l = bar(&app);
            let i = Tab::ALL.iter().position(|t| *t == to).expect("tab");
            click(&mut app, &tokens, centre(l.chrome.tabs[i]), at(0));
            assert_eq!(app.tab, to, "from {from:?} to {to:?}");
            assert!(!app.island.open, "closed by the choice");
        }
        app.tab = from;
        let l = bar(&app);
        let cmds = click(&mut app, &tokens, centre(l.chrome.minimize), at(0));
        assert!(
            cmds.contains(&Cmd::Minimize),
            "minimize on {from:?}: {cmds:?}"
        );
        let cmds = click(&mut app, &tokens, centre(l.chrome.close), at(0));
        assert!(cmds.contains(&Cmd::Close), "close on {from:?}: {cmds:?}");
        let empty = (
            l.chrome.close.x - 200.0,
            l.chrome.close.y + l.chrome.close.h / 2.0,
        );
        let cmds = click(&mut app, &tokens, empty, at(0));
        assert!(
            cmds.contains(&Cmd::DragWindow),
            "drag on {from:?}: {cmds:?}"
        );
    }
}

#[test]
fn the_sky_drifts_only_while_the_window_has_focus() {
    let (mut app, tokens) = app();
    let frame = 1.0 / tokens.sky.ambient_fps;
    let ms = |s: f64| at((s * 1000.0).round() as u64);
    app.frame(ms(0.0), &tokens);
    app.frame(ms(frame), &tokens);
    let one = app.sky;
    assert!((one - frame).abs() < 1e-3, "{one}");

    // Away (in a game): no frames are wanted and the clock stands still.
    step(&mut app, &tokens, Msg::Focused(false), ms(1.0));
    assert!(!app.ambient());
    app.frame(ms(5.0), &tokens);
    assert_eq!(app.sky, one);

    // Back after a long while: it picks up where it stood, with no jump.
    step(&mut app, &tokens, Msg::Focused(true), ms(60.0));
    app.frame(ms(60.0), &tokens);
    app.frame(ms(60.0 + frame), &tokens);
    assert!((app.sky - (one + frame)).abs() < 1e-3, "{}", app.sky);

    // Reduced motion: the sky holds still.
    app.reduced = true;
    assert!(!app.ambient());
    app.frame(ms(61.0), &tokens);
    app.frame(ms(62.0), &tokens);
    assert!((app.sky - (one + frame)).abs() < 1e-3);
}

/// Profiles that have seen Halo (most recent) and Roblox.
fn seen() -> Profiles {
    let mut profiles = Profiles::default();
    profiles.saw("RobloxPlayerBeta.exe", "Roblox");
    profiles.saw("halo.exe", "Halo Infinite");
    profiles
}

fn profile_sent(cmds: &[Cmd]) -> Option<glint_core::profiles::Profile> {
    cmds.iter().find_map(|c| match c {
        Cmd::Ask(Request::SetProfile(p)) => Some((**p).clone()),
        _ => None,
    })
}

#[test]
fn with_no_game_running_studio_edits_the_game_last_seen_with_its_picture() {
    // Studio opened with no game running used to show the default profile
    // with no picture.
    let mut app = App::new(Some(Status::default()), None, false, Timestamp::ZERO);
    let tokens = Tokens::builtin();
    let cmds = step(&mut app, &tokens, Msg::Profiles(Box::new(seen())), at(1));
    assert_eq!(app.editing_exe(), "halo.exe");
    assert_eq!(app.editing_name(), "Halo Infinite");
    assert_eq!(app.studio.profile.exe, "halo.exe");
    assert!(
        cmds.contains(&Cmd::LoadReference("halo.exe".into())),
        "{cmds:?}"
    );
    assert!(!app.live());
    // Its reference frame sets the canvas's aspect.
    let picture = glint_ui::icons::picture(glint_ui::icons::Icon::Image, 40, [255; 4]);
    step(
        &mut app,
        &tokens,
        Msg::Reference("halo.exe".into(), picture),
        at(2),
    );
    assert!(app.reference.as_ref().is_some_and(|(_, p)| p.is_some()));
    assert_eq!(app.studio.game, (1080, 1080));
    // A late answer for another game is dropped.
    step(
        &mut app,
        &tokens,
        Msg::Reference("other.exe".into(), None),
        at(3),
    );
    assert!(app.reference.as_ref().is_some_and(|(e, _)| e == "halo.exe"));
}

#[test]
fn the_chooser_offers_every_game_and_a_new_game_takes_studio_over() {
    let (mut app, tokens) = app();
    step(&mut app, &tokens, Msg::Profiles(Box::new(seen())), at(0));
    assert!(app.live());
    let l = Layout::new(&app, SIZE, &tokens);
    click(&mut app, &tokens, l.studio.chooser.center(), at(1));
    assert_eq!(app.popover, Some(glint_app::app::Popover::Games));
    let names: Vec<String> = app.studio_games().into_iter().map(|g| g.name).collect();
    assert_eq!(
        names,
        ["Roblox", "Halo Infinite", ""],
        "the live game, the seen, the default"
    );

    // Halo: its own profile and picture; the running game's frames are not shown.
    let l = Layout::new(&app, SIZE, &tokens);
    let games = l.studio.popover.expect("games").games;
    assert_eq!(games.len(), 3);
    let cmds = click(&mut app, &tokens, games[1].1.center(), at(2));
    assert_eq!(app.popover, None);
    assert_eq!(app.editing_exe(), "halo.exe");
    assert!(cmds.contains(&Cmd::LoadReference("halo.exe".into())));
    assert!(!app.live());
    let frame = glint_core::ipc::Image {
        width: 4,
        height: 2,
        bgra: vec![0; 32],
    };
    let preview = glint_core::ipc::Preview {
        game: Some(frame),
        webcam: None,
        captures: Vec::new(),
    };
    step(
        &mut app,
        &tokens,
        Msg::Preview(Box::new(preview.clone())),
        at(3),
    );
    assert!(app.game_frame.is_none());

    // An edit goes to Halo's profile.
    let l = Layout::new(&app, SIZE, &tokens);
    let game_row = l
        .studio
        .rows
        .iter()
        .find(|r| r.index == 0)
        .expect("game row");
    let cmds = click(&mut app, &tokens, game_row.eye.center(), at(4));
    assert_eq!(
        profile_sent(&cmds).map(|p| p.exe),
        Some("halo.exe".to_owned())
    );

    // The default profile.
    let l = Layout::new(&app, SIZE, &tokens);
    click(&mut app, &tokens, l.studio.chooser.center(), at(5));
    let games = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("games")
        .games;
    click(&mut app, &tokens, games[2].1.center(), at(6));
    assert_eq!(app.editing_exe(), "");
    assert_eq!(app.studio.profile.exe, "");

    // A game that starts takes Studio over, live.
    let status = Status {
        target: Some(Game {
            name: "Aniimo".into(),
            exe: "Aniimo.exe".into(),
            pid: 2,
        }),
        ..Status::default()
    };
    let cmds = step(&mut app, &tokens, Msg::Status(Box::new(status)), at(7));
    assert_eq!(app.editing_exe(), "Aniimo.exe");
    assert!(app.live());
    assert!(cmds.contains(&Cmd::LoadReference("Aniimo.exe".into())));
    step(&mut app, &tokens, Msg::Preview(Box::new(preview)), at(8));
    assert!(app.game_frame.is_some());
}

#[test]
fn every_source_can_be_added_moved_hidden_and_removed_from_the_list_and_its_lens() {
    let (mut app, tokens) = app();
    let row = |app: &App, index: usize| {
        Layout::new(app, SIZE, &tokens)
            .studio
            .rows
            .into_iter()
            .find(|r| r.index == index)
            .expect("row")
    };
    let tools = |app: &App| Layout::new(app, SIZE, &tokens).studio.tools;
    let kinds = |app: &App| {
        app.studio
            .profile
            .sources()
            .iter()
            .map(|s| s.kind)
            .collect::<Vec<_>>()
    };
    // Nothing selected, no lens; selecting the camera's row brings it.
    assert!(tools(&app).is_none());
    let cam = row(&app, 1).row.center();
    click(&mut app, &tokens, cam, at(0));
    assert_eq!(app.studio.selected, Some(1));
    let [_, back, remove] = tools(&app).expect("lens");

    // Back a layer, then forward again.
    let cmds = click(&mut app, &tokens, back.center(), at(1));
    assert_eq!(kinds(&app), [Kind::Webcam, Kind::Game]);
    assert!(profile_sent(&cmds).is_some());
    let [fwd, ..] = tools(&app).expect("still selected");
    click(&mut app, &tokens, fwd.center(), at(2));
    assert_eq!(kinds(&app), [Kind::Game, Kind::Webcam]);

    // Hide and show.
    let eye = row(&app, 1).eye.center();
    click(&mut app, &tokens, eye, at(3));
    assert!(!app.studio.profile.sources()[1].visible);
    click(&mut app, &tokens, eye, at(4));
    assert!(app.studio.profile.sources()[1].visible);

    // Remove the camera: the lens goes with the selection, and the camera is
    // offered again, added on top.
    let [_, _, remove2] = tools(&app).expect("lens");
    assert_eq!(remove, remove2, "the lens stays with the camera");
    let cmds = click(&mut app, &tokens, remove.center(), at(5));
    assert!(cmds.contains(&Cmd::Cue(cue::DELETE)));
    assert_eq!(kinds(&app), [Kind::Game]);
    assert!(tools(&app).is_none());
    let adds = |app: &mut App, ms: u64| {
        let plus = Layout::new(app, SIZE, &tokens).studio.plus.expect("plus");
        assert_eq!(
            click(app, &tokens, plus.center(), at(ms)),
            [Cmd::Cue(cue::SELECT)]
        );
        assert_eq!(app.popover, Some(glint_app::app::Popover::Add));
        Layout::new(app, SIZE, &tokens)
            .studio
            .popover
            .expect("adds")
            .adds
    };
    let offered = adds(&mut app, 6);
    let kinds_offered: Vec<Kind> = offered.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        kinds_offered,
        [
            Kind::Image,
            Kind::Slideshow,
            Kind::Video,
            Kind::Text,
            Kind::Color,
            Kind::Display,
            Kind::Webcam
        ]
    );
    let cmds = click(&mut app, &tokens, offered[6].1.center(), at(7));
    assert_eq!(kinds(&app), [Kind::Game, Kind::Webcam]);
    assert!(profile_sent(&cmds).is_some());
    assert_eq!(app.popover, None);

    // Remove the game; added back, it goes behind everything.
    let game = row(&app, 0).row.center();
    click(&mut app, &tokens, game, at(8));
    let [_, _, remove] = tools(&app).expect("lens");
    click(&mut app, &tokens, remove.center(), at(9));
    assert_eq!(kinds(&app), [Kind::Webcam]);
    let offered = adds(&mut app, 10);
    let game = offered
        .iter()
        .find(|(k, _)| *k == Kind::Game)
        .expect("the game offered");
    click(&mut app, &tokens, game.1.center(), at(11));
    assert_eq!(kinds(&app), [Kind::Game, Kind::Webcam]);

    // An image asks for its file.
    let offered = adds(&mut app, 12);
    let cmds = click(&mut app, &tokens, offered[0].1.center(), at(13));
    assert!(cmds.contains(&Cmd::PickImage));
}

#[test]
fn each_display_can_be_added_once_and_shows_its_newest_frame() {
    let (mut app, tokens) = app();
    let display = |name: &str, primary| glint_core::ipc::Display {
        name: name.into(),
        width: 2560,
        height: 1440,
        primary,
        ..glint_core::ipc::Display::default()
    };
    let mut status = app.status.clone().expect("status");
    status.displays = vec![
        display(r"\\.\DISPLAY1", true),
        display(r"\\.\DISPLAY2", false),
    ];
    step(&mut app, &tokens, Msg::Status(Box::new(status)), at(1));
    let add_display = |app: &mut App, ms: u64| {
        let plus = Layout::new(app, SIZE, &tokens).studio.plus.expect("plus");
        click(app, &tokens, plus.center(), at(ms));
        let offered = Layout::new(app, SIZE, &tokens)
            .studio
            .popover
            .expect("adds")
            .adds;
        let display = offered.iter().find(|(k, _)| *k == Kind::Display)?;
        Some(click(app, &tokens, display.1.center(), at(ms + 1)))
    };
    let targets = |app: &App| {
        app.studio
            .profile
            .sources()
            .iter()
            .filter(|s| s.kind == Kind::Display)
            .map(|s| s.target.clone())
            .collect::<Vec<_>>()
    };

    // The main display first, named by nothing; then the other; then none is left.
    let cmds = add_display(&mut app, 2).expect("offered");
    assert!(profile_sent(&cmds).is_some());
    assert_eq!(targets(&app), [""]);
    add_display(&mut app, 4).expect("offered again");
    assert_eq!(targets(&app), ["", r"\\.\DISPLAY2"]);
    assert!(add_display(&mut app, 6).is_none(), "every display shown");
    app.popover = None;

    // Placed by the display's own shape: 16:9 here, filling the frame's height.
    let layers = app.studio.layers();
    let last = layers.last().expect("the second display");
    assert!((last.dest.w / last.dest.h - 16.0 / 9.0).abs() < 0.01);

    // The service's frames show by the source's name for the display.
    let image = glint_core::ipc::Image {
        width: 4,
        height: 2,
        bgra: vec![9; 32],
    };
    let preview = glint_core::ipc::Preview {
        game: None,
        webcam: None,
        captures: vec![
            ("display:".into(), image.clone()),
            (r"display:\\.\DISPLAY2".into(), image),
        ],
    };
    step(&mut app, &tokens, Msg::Preview(Box::new(preview)), at(8));
    assert_eq!(app.capture_frames.len(), 2);
    assert!(app.capture_frames.contains_key("display:"));
    let empty = glint_core::ipc::Preview::default();
    step(&mut app, &tokens, Msg::Preview(Box::new(empty)), at(9));
    assert!(
        app.capture_frames.is_empty(),
        "a display no longer captured goes"
    );
}

#[test]
fn an_app_s_window_is_added_from_its_list_and_named_by_its_app() {
    let (mut app, tokens) = app();
    let window = |exe: &str, name: &str| glint_core::ipc::AppWindow {
        exe: exe.into(),
        name: name.into(),
    };
    let mut status = app.status.clone().expect("status");
    status.windows = vec![window("Discord.exe", "Discord"), window("obs64.exe", "OBS")];
    step(&mut app, &tokens, Msg::Status(Box::new(status)), at(1));
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(2));
    let adds = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds")
        .adds;
    let window_add = adds
        .iter()
        .find(|(k, _)| *k == Kind::Window)
        .expect("offered");
    // Window opens the apps' list in its place.
    assert_eq!(
        click(&mut app, &tokens, window_add.1.center(), at(3)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert_eq!(app.popover, Some(glint_app::app::Popover::Windows));
    let rows = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("apps")
        .windows;
    assert_eq!(rows.len(), 2);
    let cmds = click(&mut app, &tokens, rows[0].1.center(), at(4));
    assert!(profile_sent(&cmds).is_some());
    assert_eq!(app.popover, None);
    let added = app.studio.profile.sources().last().expect("added");
    assert_eq!(
        (added.kind, added.target.as_str()),
        (Kind::Window, "Discord.exe")
    );
    // Listed once: only OBS is left to add.
    let left: Vec<&str> = app
        .studio
        .addable_windows()
        .iter()
        .map(|w| w.exe.as_str())
        .collect();
    assert_eq!(left, ["obs64.exe"]);
    // Its frames arrive by its key; its shape follows them.
    let image = glint_core::ipc::Image {
        width: 4,
        height: 4,
        bgra: vec![9; 64],
    };
    let preview = glint_core::ipc::Preview {
        captures: vec![("window:discord.exe".into(), image)],
        ..glint_core::ipc::Preview::default()
    };
    step(&mut app, &tokens, Msg::Preview(Box::new(preview)), at(5));
    assert!(app.capture_frames.contains_key("window:discord.exe"));
    let layers = app.studio.layers();
    let last = layers.last().expect("its layer");
    assert!(
        (last.dest.w - last.dest.h).abs() < 0.5,
        "square, as its frames"
    );
}

#[test]
fn the_lens_sits_beside_its_source_on_the_canvas_and_steps_aside_for_a_drag() {
    let (mut app, tokens) = app();
    let l = Layout::new(&app, SIZE, &tokens);
    // Select the camera on the canvas.
    let cam = l.to_screen(app.studio.layers()[1].dest);
    click(&mut app, &tokens, cam.center(), at(0));
    assert_eq!(app.studio.selected, Some(1));
    let l = Layout::new(&app, SIZE, &tokens);
    let lens = l.studio.lens.expect("lens");
    let inside = |r: Rect, c: Rect| {
        r.x >= c.x - 1e-6
            && r.y >= c.y - 1e-6
            && r.x + r.w <= c.x + c.w + 1e-6
            && r.y + r.h <= c.y + c.h + 1e-6
    };
    assert!(inside(lens, l.canvas), "{lens:?} {:?}", l.canvas);
    // Beside the camera, not over it: the camera sits at the canvas's foot, so the
    // lens is above it.
    assert!(lens.y + lens.h <= cam.y, "{lens:?} {cam:?}");
    // A press on its glass does nothing; on a shape, sets it.
    let (gx, gy) = (lens.x + 1.0, lens.y + lens.h / 2.0);
    assert_eq!(l.hit(gx, gy), Target::None);
    let (shape, r) = l.studio.masks[2];
    let cmds = click(&mut app, &tokens, r.center(), at(1));
    assert_eq!(app.studio.profile.sources()[1].mask.shape, shape);
    assert!(profile_sent(&cmds).is_some());
    assert_eq!(app.studio.selected, Some(1));
    // The opacity follows the slider.
    let l = Layout::new(&app, SIZE, &tokens);
    let slider = l.studio.slider.expect("slider");
    click(
        &mut app,
        &tokens,
        (slider.x + slider.w / 2.0, slider.y + slider.h / 2.0),
        at(2),
    );
    assert!((app.studio.profile.sources()[1].opacity - 0.5).abs() < 0.02);
    // Dragged, the source moves without it; let go, it is back beside it.
    let l = Layout::new(&app, SIZE, &tokens);
    let cam = l.to_screen(app.studio.layers()[1].dest);
    let (x, y) = cam.center();
    step(&mut app, &tokens, Msg::Pointer(x, y), at(3));
    step(&mut app, &tokens, Msg::Press, at(4));
    step(&mut app, &tokens, Msg::Pointer(x - 120.0, y - 80.0), at(5));
    assert!(app.studio.dragging());
    assert!(Layout::new(&app, SIZE, &tokens).studio.lens.is_none());
    step(&mut app, &tokens, Msg::Release, at(6));
    let l = Layout::new(&app, SIZE, &tokens);
    let moved = l.to_screen(app.studio.layers()[1].dest);
    let lens = l.studio.lens.expect("back");
    assert!(lens.y + lens.h <= moved.y || lens.y >= moved.y + moved.h);
}

#[test]
fn a_tall_studio_list_scrolls_and_only_what_shows_takes_the_pointer() {
    let (mut app, tokens) = app();
    for i in 0..16 {
        app.studio.add(glint_core::scene::Source::image(format!(
            "C:\\art\\{i}.png"
        )));
    }
    app.studio.selected = None;
    let small = (960.0, 600.0);
    let l = Layout::new(&app, small, &tokens);
    assert!(l.studio.max_scroll() > 0.0);
    // The mic, last, is below what shows.
    let mic = l.studio.strips.last().expect("mic").mute;
    assert!(
        mic.y > l.studio.view.y + l.studio.view.h,
        "the mic is below"
    );
    assert_eq!(l.hit(mic.center().0, mic.center().1), Target::None);
    let (x, y) = l.studio.list.expect("list").center();
    app.update(Msg::Pointer(x, y), at(0), &l, &tokens);
    app.update(Msg::Scroll(10_000.0), at(1), &l, &tokens);
    let l = Layout::new(&app, small, &tokens);
    let strip = *l.studio.strips.last().expect("mic");
    let mic = strip.mute;
    assert!(mic.y + mic.h <= l.studio.view.y + l.studio.view.h + 1e-6);
    assert_eq!(
        l.hit(mic.center().0, mic.center().1),
        Target::StripMute(strip.index)
    );
    // The canvas keeps at least half the room.
    assert!(l.studio.list.expect("list").h <= l.chrome.content.h / 2.0 + 1e-6);
}

#[test]
fn every_arrangement_keeps_every_control_reachable_and_inside_the_window() {
    use glint_app::app::Popover;
    use glint_core::config::{Arrangement, Panel, Window};
    use glint_core::mixer::Source;
    let inside = |r: Rect, c: Rect| {
        r.x >= c.x - 1e-6
            && r.y >= c.y - 1e-6
            && r.x + r.w <= c.x + c.w + 1e-6
            && r.y + r.h <= c.y + c.h + 1e-6
    };
    let apart = |a: Rect, b: Rect| {
        a.x + a.w <= b.x + 1e-6
            || b.x + b.w <= a.x + 1e-6
            || a.y + a.h <= b.y + 1e-6
            || b.y + b.h <= a.y + 1e-6
    };
    let hidden_sets = [vec![], Panel::ALL.to_vec()];
    for arrangement in Arrangement::ALL {
        for hidden in &hidden_sets {
            for size in [SIZE, (960.0, 600.0)] {
                let (mut app, tokens) = app();
                app.studio.selected = Some(0);
                app.config.window = Window {
                    arrangement,
                    hidden: hidden.clone(),
                    ..Window::default()
                };
                // Idle, the Island takes the press that opens it; open, its places.
                if arrangement == Arrangement::Island {
                    let idle = Layout::new(&app, size, &tokens);
                    let (x, y) = idle.chrome.nav.center();
                    assert_eq!(idle.hit(x, y), Target::Island);
                    assert!(inside(idle.chrome.nav, Rect::new(0.0, 0.0, size.0, size.1)));
                    app.island.open = true;
                }
                let l = Layout::new(&app, size, &tokens);
                let window = Rect::new(0.0, 0.0, size.0, size.1);
                let case = format!("{arrangement:?} {hidden:?} {size:?}");
                let hit = |r: Rect| l.hit(r.center().0, r.center().1);
                for (r, tab) in l.chrome.tabs.iter().zip(Tab::ALL) {
                    assert!(inside(*r, window), "{case}");
                    assert_eq!(hit(*r), Target::Tab(tab), "{case}");
                }
                assert_eq!(hit(l.chrome.ring), Target::Ring, "{case}");
                assert_eq!(hit(l.chrome.close), Target::Close, "{case}");
                assert!(apart(l.chrome.nav, l.chrome.content) || l.chrome.nav.y == 0.0);
                // The list shows as set, inside the content and clear of the canvas.
                let s = &l.studio;
                let shown = !hidden.contains(&Panel::Sources);
                assert_eq!(s.list.is_some(), shown, "{case}");
                if let Some(list) = s.list {
                    assert!(inside(list, l.chrome.content), "{case}: {list:?}");
                    assert!(apart(list, l.area), "{case}: {list:?} {:?}", l.area);
                }
                assert!(inside(l.canvas, l.area), "{case}");
                // What shows takes the pointer: the game's line, apart.
                if let Some(list) = s.list {
                    let video = s.video.expect("video");
                    let plus = s.plus.expect("plus");
                    assert_eq!(hit(s.chooser), Target::Chooser, "{case}");
                    assert_eq!(hit(video), Target::Video, "{case}");
                    assert_eq!(hit(plus), Target::Plus, "{case}");
                    assert_eq!(hit(s.fold), Target::Shown(Panel::Sources), "{case}");
                    let line = [s.chooser, video, s.fold, plus];
                    for (i, a) in line.iter().enumerate() {
                        assert!(inside(*a, list), "{case}: {a:?}");
                        for b in line.iter().skip(i + 1) {
                            assert!(apart(*a, *b), "{case}: {a:?} {b:?}");
                        }
                    }
                    // Each picture source: its row and its eye.
                    assert_eq!(s.rows.len(), 2, "{case}");
                    for row in &s.rows {
                        assert!(inside(row.row, list), "{case}");
                        assert_eq!(
                            hit(Rect::new(
                                row.row.x,
                                row.row.y,
                                row.row.w - row.eye.w,
                                row.row.h
                            )),
                            Target::Source(row.index),
                            "{case}"
                        );
                        assert_eq!(hit(row.eye), Target::Eye(row.index), "{case}");
                    }
                    // Each sound: its controls apart, inside the list, taking the
                    // pointer; the game's on its picture's row, the mic on its own.
                    assert_eq!(s.strips.len(), 2, "{case}");
                    let game = s.rows.iter().find(|r| r.index == 0).expect("game");
                    assert_eq!(s.strips[0].name, None, "{case}");
                    assert!((s.strips[0].row.y - game.row.y).abs() < 1e-6, "{case}");
                    assert!(s.strips[1].name.is_some(), "{case}");
                    for strip in &s.strips {
                        let parts: Vec<Rect> = strip
                            .name
                            .into_iter()
                            .chain([strip.axis, strip.mute, strip.settings])
                            .chain(strip.tracks.into_iter().filter(|r| r.w > 0.0))
                            .collect();
                        for r in &parts {
                            assert!(inside(*r, list), "{case}: {r:?}");
                        }
                        for (i, a) in parts.iter().enumerate() {
                            for b in parts.iter().skip(i + 1) {
                                assert!(apart(*a, *b), "{case}: {a:?} {b:?}");
                            }
                        }
                        // Clear of the picture's part of its row.
                        for row in &s.rows {
                            assert!(apart(row.row, strip.axis), "{case}");
                        }
                        let least = 4.0 * tokens.layout.row;
                        assert!(strip.axis.w >= least - 1e-6, "{case}: {:?}", strip.axis);
                        assert_eq!(hit(strip.mute), Target::StripMute(strip.index), "{case}");
                        assert_eq!(hit(strip.settings), Target::Strip(strip.index), "{case}");
                        assert_eq!(
                            hit(strip.tracks[0]),
                            Target::Route(strip.index, 1),
                            "{case}"
                        );
                        assert!(
                            matches!(hit(strip.axis), Target::Fader(i, _) if i == strip.index),
                            "{case}"
                        );
                    }
                } else {
                    // Closed: the handle on the canvas's foot takes the pointer, its
                    // glyph and meter inside it; no row of the folded list does.
                    let b = s.button;
                    assert!(inside(b, l.chrome.content), "{case}: {b:?}");
                    let foot = l.canvas.y + l.canvas.h;
                    assert!(b.y < foot && b.y + b.h > foot, "{case}: {b:?}");
                    assert_eq!(hit(b), Target::Shown(Panel::Sources), "{case}");
                    for r in [s.glyph, s.meter] {
                        assert!(inside(r, b), "{case}: {r:?}");
                    }
                    assert!(apart(s.glyph, s.meter), "{case}");
                    for strip in &s.strips {
                        assert!(!matches!(hit(strip.mute), Target::StripMute(_)), "{case}");
                    }
                }
                // Both of the canvas's rooms fit the content; open, it is clear of
                // the list.
                let [closed, open] = s.areas;
                assert!(inside(closed, l.chrome.content) && inside(open, l.chrome.content));
                assert!(apart(open, s.sheet), "{case}");
                // The lens: on the canvas, beside the selected game (which fills
                // it, so inside its foot), clear of the handle, its controls apart
                // and taking the pointer.
                let lens = s.lens.expect("lens");
                assert!(
                    inside(lens, l.canvas) || inside(lens, l.area),
                    "{case}: {lens:?}"
                );
                if s.list.is_none() {
                    assert!(apart(lens, s.button), "{case}: {lens:?}");
                }
                let [forward, back, remove] = s.tools.expect("tools");
                let mut parts: Vec<Rect> = s.masks.iter().map(|(_, r)| *r).collect();
                parts.extend([s.slider.expect("slider"), forward, back, remove]);
                for (i, a) in parts.iter().enumerate() {
                    assert!(inside(*a, lens), "{case}: {a:?}");
                    for b in parts.iter().skip(i + 1) {
                        assert!(apart(*a, *b), "{case}: {a:?} {b:?}");
                    }
                }
                for (shape, r) in &s.masks {
                    assert_eq!(hit(*r), Target::Mask(*shape), "{case}");
                }
                assert_eq!(hit(remove), Target::Remove, "{case}");
                assert_eq!(hit(forward), Target::Reorder(true), "{case}");
                // Each popover opens inside the content wherever its button shows,
                // its controls over what is under it; anywhere else closes it.
                for open in [
                    Popover::Games,
                    Popover::Add,
                    Popover::Video,
                    Popover::Strip(Source::Mic),
                    Popover::Scene,
                ] {
                    let mut app = app.clone();
                    app.popover = Some(open.clone());
                    let l = Layout::new(&app, size, &tokens);
                    // A scene's opens from its segment, in the handle too.
                    let shows = s.list.is_some() || open == Popover::Scene;
                    let case = format!("{case} {open:?}");
                    assert_eq!(l.studio.popover.is_some(), shows, "{case}");
                    let Some(pop) = &l.studio.popover else {
                        continue;
                    };
                    assert!(inside(pop.rect, l.chrome.content), "{case}: {pop:?}");
                    let regions = pop.regions();
                    assert!(!regions.is_empty(), "{case}");
                    for (r, target) in regions {
                        assert!(inside(r, pop.rect), "{case}: {r:?}");
                        let (x, y) = r.center();
                        assert!(l.hit(x, y).same(target), "{case}: {target:?}");
                    }
                    assert_eq!(l.hit(1.0, 1.0), Target::Dismiss, "{case}");
                }
            }
        }
    }
}

// ---- Studio's stage --------------------------------------------------------------

#[test]
fn studio_opens_on_its_stage_with_its_sources_folded_into_a_handle() {
    let (app, tokens) = closed();
    let l = Layout::new(&app, SIZE, &tokens);
    let (c, s) = (l.chrome.content, &l.studio);
    assert!(s.list.is_none());
    // The canvas takes its stage: a 16:9 frame in a 16:10 window fills the share
    // across, with even borders, and no more of the height.
    let share = tokens.studio.stage;
    assert!((l.canvas.w - c.w * share).abs() < 1e-6, "{:?}", l.canvas);
    assert!(l.canvas.h <= c.h * share + 1e-6, "{:?}", l.canvas);
    let (left, right) = (l.canvas.x - c.x, c.x + c.w - l.canvas.x - l.canvas.w);
    assert!((left - right).abs() < 1e-6);
    let (top, bottom) = (l.canvas.y - c.y, c.y + c.h - l.canvas.y - l.canvas.h);
    assert!((top - bottom).abs() < 1e-6, "{top} {bottom}");
    // The handle sits on the canvas's foot, half on it, under its middle: a row
    // tall, not the Island's size, and inside the content. Its glyph and meter open
    // the sources; the one scene follows, numbered, then the button that adds one.
    let b = s.button;
    let row = tokens.layout.row;
    assert_eq!((s.opener.w, b.h), (tokens.studio.handle, row));
    assert_eq!(
        s.scenes[0].segments,
        [(0, Rect::new(b.x + tokens.studio.handle, b.y, row, row))]
    );
    assert_eq!(b.w, tokens.studio.handle + row + tokens.space.xs + row);
    assert_eq!(
        s.scenes[0].add,
        Some(Rect::new(b.x + b.w - row, b.y, row, row))
    );
    assert_ne!((b.w, b.h), (l.chrome.idle.w, l.chrome.idle.h));
    assert!((b.center().1 - (l.canvas.y + l.canvas.h)).abs() < 1e-6);
    assert!((b.center().0 - l.canvas.center().0).abs() < 1e-6);
    assert!(b.y + b.h <= c.y + c.h);
}

// ---- Scenes in the handle --------------------------------------------------------

/// A closed app whose profile has a second scene, "Break", with the camera alone.
fn two_scenes() -> (App, Tokens) {
    let (mut app, tokens) = closed();
    let profile = &mut app.studio.profile;
    let camera = profile
        .sources()
        .iter()
        .filter(|s| s.kind == Kind::Webcam)
        .cloned()
        .collect();
    profile.scenes.push(glint_core::profiles::Scene {
        id: 2,
        name: "Break".into(),
        sources: camera,
    });
    (app, tokens)
}

/// The pill's rects at `now`: its fill and its edge, each where it is.
fn pill_at(app: &App, tokens: &Tokens, now: Timestamp) -> Rect {
    let found = rects(app, tokens, now, "scene shown");
    assert!(
        !found.is_empty() && found.iter().all(|r| *r == found[0]),
        "{found:?}"
    );
    found[0]
}

#[test]
fn a_scene_is_shown_from_the_handle_and_the_pill_glides_to_it() {
    let (mut app, tokens) = two_scenes();
    app.studio.selected = Some(0);
    let l = Layout::new(&app, SIZE, &tokens);
    let s = &l.studio;
    let [(0, one), (1, other)] = s.scenes[0].segments[..] else {
        panic!("{:?}", s.scenes[0]);
    };
    assert_eq!((one.w, other.w), (tokens.layout.row, tokens.studio.scene));
    assert_eq!(one.x, s.opener.x + s.opener.w, "after the meter");
    assert_eq!(l.hit(other.center().0, other.center().1), Target::Scene(1));
    // The first shows: the pill rests on it.
    assert_eq!(pill_at(&app, &tokens, at(0)), one);
    let cmds = click(&mut app, &tokens, other.center(), at(1000));
    let sent = profile_sent(&cmds).expect("sent");
    assert_eq!(sent.scene, 2);
    assert_eq!(sent.sources(), app.studio.profile.scenes[1].sources);
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(
        app.studio.selected, None,
        "the selection was the other scene's"
    );
    // On its way it is between the two; it lands on Break and the frames stop.
    assert!(app.animating(&tokens, at(1050)));
    let mid = pill_at(&app, &tokens, at(1050));
    assert!(mid.x > one.x && mid.x < other.x, "{mid:?}");
    app.frame(at(3000), &tokens);
    assert!(!app.animating(&tokens, at(3000)));
    // There, lifted toward the hand still on it.
    assert!(lifted(pill_at(&app, &tokens, at(3000)), other, &tokens));
    // The scene shown, pressed again, opens its popover and sends nothing.
    assert_eq!(
        profile_sent(&click(&mut app, &tokens, other.center(), at(4000))),
        None
    );
    assert_eq!(app.popover, Some(glint_app::app::Popover::Scene));
    key(&mut app, &tokens, Key::Escape, Mods::default(), at(4100));
    assert_eq!(app.popover, None);
    // With reduced motion it fades across: no travel.
    app.reduced = true;
    click(&mut app, &tokens, one.center(), at(5000));
    let both = rects(&app, &tokens, at(5010), "scene shown");
    assert!(both.contains(&one) && both.contains(&other), "{both:?}");
    app.frame(at(6000), &tokens);
    assert_eq!(pill_at(&app, &tokens, at(6000)), one);
}

#[test]
fn a_scene_added_is_a_copy_of_the_one_shown_after_it_and_undo_takes_it_back() {
    let (mut app, tokens) = two_scenes();
    let l = Layout::new(&app, SIZE, &tokens);
    let add = l.studio.scenes[0].add.expect("one can be added");
    assert_eq!(l.hit(add.center().0, add.center().1), Target::AddScene);
    let cmds = click(&mut app, &tokens, add.center(), at(1000));
    let p = &app.studio.profile;
    assert_eq!(p.scenes.len(), 3);
    let new = &p.scenes[1];
    assert_eq!((new.id, new.name.as_str()), (3, ""));
    assert_eq!(
        new.sources, p.scenes[0].sources,
        "the picture does not change"
    );
    assert_eq!(p.scene, 3);
    assert_eq!(profile_sent(&cmds).map(|p| p.scene), Some(3));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    let l = Layout::new(&app, SIZE, &tokens);
    let order: Vec<usize> = l.studio.scenes[0]
        .segments
        .iter()
        .map(|(i, _)| *i)
        .collect();
    assert_eq!(order, [0, 1, 2]);
    // Undo takes it away, and the scene that showed before shows again.
    let cmds = key(&mut app, &tokens, Key::Letter('Z'), ctrl(), at(2000));
    assert_eq!(app.studio.profile.scenes.len(), 2);
    assert_eq!(app.studio.profile.shown_index(), Some(0));
    assert_eq!(profile_sent(&cmds).map(|p| p.scene), Some(1));
}

#[test]
fn the_shown_scene_s_popover_names_it_in_place() {
    use glint_app::app::Popover;
    let (mut app, tokens) = two_scenes();
    let one = Layout::new(&app, SIZE, &tokens).studio.scenes[0].segments[0].1;
    let cmds = click(&mut app, &tokens, one.center(), at(1000));
    assert_eq!(app.popover, Some(Popover::Scene));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    let l = Layout::new(&app, SIZE, &tokens);
    let pop = l
        .studio
        .popover
        .as_ref()
        .expect("its popover shows in the handle");
    assert!(
        pop.rect.y + pop.rect.h <= one.y,
        "over its segment: {pop:?}"
    );
    let name = pop.scene_name.expect("its name");
    assert_eq!(l.hit(name.center().0, name.center().1), Target::SceneName);
    // Its number shows chosen; the first key replaces it, live in the segment.
    assert!(app.scene_name.as_ref().is_some_and(|d| d.fresh));
    step(&mut app, &tokens, Msg::Text("Intro".into()), at(1100));
    assert_eq!(app.studio.profile.scenes[0].name, "Intro");
    let cmds = key(&mut app, &tokens, Key::Enter, Mods::default(), at(1200));
    assert_eq!(app.popover, None);
    let sent = profile_sent(&cmds).expect("kept and sent");
    assert_eq!(sent.scenes[0].name, "Intro");
    // Escape puts back what was there.
    click(&mut app, &tokens, one.center(), at(2000));
    step(&mut app, &tokens, Msg::Text("Oops".into()), at(2100));
    key(&mut app, &tokens, Key::Escape, Mods::default(), at(2200));
    assert_eq!(app.studio.profile.scenes[0].name, "Intro");
    // Typed away to nothing, it shows its number again; one step to undo.
    let one = Layout::new(&app, SIZE, &tokens).studio.scenes[0].segments[0].1;
    click(&mut app, &tokens, one.center(), at(3000));
    key(&mut app, &tokens, Key::Backspace, Mods::default(), at(3100));
    let cmds = key(&mut app, &tokens, Key::Enter, Mods::default(), at(3200));
    assert_eq!(
        profile_sent(&cmds).map(|p| p.scenes[0].name.clone()),
        Some(String::new())
    );
    key(&mut app, &tokens, Key::Letter('Z'), ctrl(), at(4000));
    assert_eq!(app.studio.profile.scenes[0].name, "Intro");
}

#[test]
fn the_shown_scene_moves_and_is_removed_from_its_popover() {
    use glint_app::app::Popover;
    let (mut app, tokens) = two_scenes();
    let other = Layout::new(&app, SIZE, &tokens).studio.scenes[0].segments[1].1;
    click(&mut app, &tokens, other.center(), at(1000));
    click(&mut app, &tokens, other.center(), at(2000));
    assert_eq!(app.popover, Some(Popover::Scene));
    let tools = |app: &App| {
        let l = Layout::new(app, SIZE, &tokens);
        l.studio
            .popover
            .as_ref()
            .and_then(|p| p.scene_tools)
            .expect("tools")
    };
    let [earlier, later, _] = tools(&app);
    // Later goes nowhere: Break is last.
    assert_eq!(
        profile_sent(&click(&mut app, &tokens, later.center(), at(2100))),
        None
    );
    // Earlier: Break goes first, still showing, its popover still open on it.
    let cmds = click(&mut app, &tokens, earlier.center(), at(2200));
    let names: Vec<String> = profile_sent(&cmds)
        .expect("sent")
        .scenes
        .iter()
        .map(|s| s.name.clone())
        .collect();
    assert_eq!(names, ["Break", ""]);
    assert_eq!(app.studio.profile.shown_index(), Some(0));
    assert_eq!(app.popover, Some(Popover::Scene));
    assert!(app.animating(&tokens, at(2250)), "the pill goes with it");
    // Removed: the one after it shows, and the popover closes.
    let [_, _, remove] = tools(&app);
    let cmds = click(&mut app, &tokens, remove.center(), at(3000));
    let sent = profile_sent(&cmds).expect("sent");
    assert_eq!((sent.scenes.len(), sent.scene), (1, 1));
    assert_eq!(app.popover, None);
    // The last scene cannot be removed.
    let one = Layout::new(&app, SIZE, &tokens).studio.scenes[0].segments[0].1;
    click(&mut app, &tokens, one.center(), at(4000));
    let [_, _, remove] = tools(&app);
    assert_eq!(
        profile_sent(&click(&mut app, &tokens, remove.center(), at(4100))),
        None
    );
    assert_eq!(app.studio.profile.scenes.len(), 1);
}

#[test]
fn a_scene_stepped_to_by_a_hotkey_glides_there_faster_than_a_press() {
    let (pressed, tokens) = two_scenes();
    let mut pressed = pressed;
    let mut stepped = pressed.clone();
    let l = Layout::new(&pressed, SIZE, &tokens);
    let [(0, one), (1, other)] = l.studio.scenes[0].segments[..] else {
        panic!("two scenes");
    };
    click(&mut pressed, &tokens, other.center(), at(1000));
    // The service's copy, after a hotkey stepped to Break.
    let mut profile = stepped.studio.profile.clone();
    profile.scene = 2;
    let profiles = Profiles {
        games: vec![profile],
        ..Profiles::default()
    };
    step(
        &mut stepped,
        &tokens,
        Msg::Profiles(Box::new(profiles)),
        at(1000),
    );
    assert_eq!(stepped.studio.profile.scene, 2);
    let (a, b) = (
        pill_at(&pressed, &tokens, at(1040)),
        pill_at(&stepped, &tokens, at(1040)),
    );
    assert!(b.x > a.x && a.x > one.x, "{a:?} {b:?}");
    stepped.frame(at(3000), &tokens);
    assert_eq!(pill_at(&stepped, &tokens, at(3000)), other);
}

#[test]
fn the_scenes_that_fit_are_a_run_round_the_one_shown() {
    use glint_app::studio_view::scene_run;
    let w = [32.0, 72.0, 72.0, 32.0, 32.0];
    assert_eq!(scene_run(&w, 0, 1000.0), 0..5, "all fit");
    assert_eq!(scene_run(&w, 3, 140.0), 2..5, "after it, then before");
    assert_eq!(scene_run(&w, 4, 140.0), 2..5);
    assert_eq!(scene_run(&w, 1, 10.0), 1..2, "the shown one, always");
    assert_eq!(scene_run(&[], 0, 100.0), 0..0);
}

#[test]
fn with_the_sources_open_the_scenes_follow_the_fold_on_the_first_line() {
    let (mut app, tokens) = two_scenes();
    app.config.window.hidden.clear();
    let l = Layout::new(&app, SIZE, &tokens);
    let s = &l.studio;
    let line = &s.scenes[1];
    let [(0, one), (1, other)] = line.segments[..] else {
        panic!("{line:?}");
    };
    let (row, xs) = (tokens.layout.row, tokens.space.xs);
    assert_eq!(one, Rect::new(s.fold.x + row + xs, s.fold.y, row, row));
    assert_eq!(other.x, one.x + one.w);
    let add = line.add.expect("add");
    assert_eq!(add.x, other.x + other.w + xs);
    let list = s.list.expect("open");
    assert!(add.x + add.w <= list.x + list.w);
    // The group sits clear of the chooser, its video and the plus.
    let video = s.video.expect("video");
    let plus = s.plus.expect("plus");
    assert!(s.fold.x >= video.x + video.w && add.x + add.w <= plus.x);
    assert_eq!(l.hit(other.center().0, other.center().1), Target::Scene(1));
    assert_eq!(l.hit(add.center().0, add.center().1), Target::AddScene);
    let cmds = click(&mut app, &tokens, other.center(), at(1000));
    assert_eq!(profile_sent(&cmds).map(|p| p.scene), Some(2));
}

#[test]
fn the_handle_grows_into_the_list_as_the_canvas_makes_room_and_folds_back() {
    let (mut app, tokens) = closed();
    app.studio.selected = Some(0);
    let before = Layout::new(&app, SIZE, &tokens);
    let button = before.studio.button;
    let cmds = click(&mut app, &tokens, button.center(), at(1000));
    // Open, written, with the select cue.
    assert!(app.config.window.shows(Panel::Sources));
    assert_eq!(
        sections(&cmds),
        [Section::Window(app.config.window.clone())]
    );
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    let after = Layout::new(&app, SIZE, &tokens);
    let list = after.studio.list.expect("open");
    assert!(after.canvas.w < before.canvas.w, "the canvas makes room");
    // It starts as the button.
    assert_eq!(rects(&app, &tokens, at(1000), "sources"), [button]);
    // On its way, one spring carries the glass, the canvas and the lens on it.
    assert!(app.animating(&tokens, at(1050)));
    let open = app.sources_open(at(1050));
    assert!(open > 0.0 && open < 1.0, "{open}");
    let glass = rects(&app, &tokens, at(1050), "sources")[0];
    assert!(glass.w > button.w && glass.w < list.w, "{glass:?}");
    let canvas = rects(&app, &tokens, at(1050), "canvas")[0];
    assert!(
        canvas.w < before.canvas.w && canvas.w > after.canvas.w,
        "{canvas:?}"
    );
    let lens = rects(&app, &tokens, at(1050), "lens")[0];
    let (from, to) = (
        before.studio.lens.expect("lens"),
        after.studio.lens.expect("lens"),
    );
    assert!(lens.y < from.y && lens.y > to.y, "{lens:?} {from:?} {to:?}");
    // It lands as the list, and the frames stop.
    app.frame(at(3000), &tokens);
    assert!(!app.animating(&tokens, at(3000)));
    assert_eq!(rects(&app, &tokens, at(3000), "sources"), [list]);
    // The glyph lit on its first line folds it back.
    let lit = rects(&app, &tokens, at(3000), "fold");
    assert!(!lit.is_empty() && lit.iter().all(|r| lifted(*r, after.studio.fold, &tokens)));
    let cmds = click(&mut app, &tokens, after.studio.fold.center(), at(4000));
    assert!(!app.config.window.shows(Panel::Sources));
    assert_eq!(
        sections(&cmds),
        [Section::Window(app.config.window.clone())]
    );
    let glass = rects(&app, &tokens, at(4050), "sources")[0];
    assert!(glass.w < list.w && glass.w > button.w, "{glass:?}");
    app.frame(at(6000), &tokens);
    assert_eq!(rects(&app, &tokens, at(6000), "sources"), [button]);
    // With reduced motion it is there at once.
    app.reduced = true;
    click(&mut app, &tokens, button.center(), at(8000));
    assert!(!app.animating(&tokens, at(8000)));
    assert_eq!(app.sources_open(at(8000)), 1.0);
}

#[test]
fn the_handle_s_meter_shows_what_the_clip_hears_and_rests_while_the_window_is_away() {
    use glint_core::ipc::SourceLevel;
    use glint_core::mixer::Level;
    let (mut app, tokens) = closed();
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(app.wants_levels(&l), "closed, the button still meters");
    let levels = vec![SourceLevel {
        source: "game".into(),
        level: Level {
            peak: [0.5; 2],
            rms: [0.2; 2],
        },
    }];
    step(&mut app, &tokens, Msg::Levels(levels), at(0));
    // Both sides, inside the button.
    let bars = rects(&app, &tokens, at(100), "meter rms");
    assert_eq!(bars.len(), 2, "both sides");
    let b = l.studio.button;
    for r in &bars {
        assert!(r.x >= b.x && r.x + r.w <= b.x + b.w && r.y >= b.y && r.y + r.h <= b.y + b.h);
    }
    assert!(app.animating(&tokens, at(100)));
    // Alt-tabbed away, it rests with the others: once the canvas has frosted over,
    // nothing is redrawn.
    step(&mut app, &tokens, Msg::Focused(false), at(200));
    let frosted = 200 + tokens.beats(tokens.studio.frost_in_beats).as_millis() as u64;
    assert!(!app.animating(&tokens, at(frosted)));
    for id in ["meter rms", "meter peak", "meter hold"] {
        assert!(rects(&app, &tokens, at(300), id).is_empty(), "{id}");
    }
}

#[test]
fn the_arrangement_switches_live_from_system_and_panels_hide_and_show() {
    use glint_core::config::{Arrangement, Panel, Window};
    let (mut app, tokens) = app();
    app.tab = Tab::System;
    let floating = Layout::new(&app, SIZE, &tokens).chrome;
    for arrangement in [Arrangement::Rail, Arrangement::Docks, Arrangement::Island] {
        let at_px = place(&mut app, &tokens, Target::Arrange(arrangement));
        let cmds = click(&mut app, &tokens, at_px, at(0));
        let window = Window {
            arrangement,
            hidden: Vec::new(),
            ..Window::default()
        };
        assert_eq!(sections(&cmds), [Section::Window(window)]);
        assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
        // Live: the next layout is the new arrangement's.
        let chrome = Layout::new(&app, SIZE, &tokens).chrome;
        assert_eq!(chrome.arrangement, arrangement);
        assert_eq!(chrome == floating, arrangement == Arrangement::Island);
    }
    // Choosing the arrangement in place writes nothing.
    let at_px = place(&mut app, &tokens, Target::Arrange(Arrangement::Island));
    assert!(click(&mut app, &tokens, at_px, at(1)).is_empty());

    let at_px = place(&mut app, &tokens, Target::Shown(Panel::Sources));
    let cmds = click(&mut app, &tokens, at_px, at(2));
    assert_eq!(app.config.window.hidden, [Panel::Sources]);
    assert_eq!(
        sections(&cmds),
        [Section::Window(app.config.window.clone())]
    );
    app.tab = Tab::Studio;
    let l = Layout::new(&app, SIZE, &tokens);
    let (x, y) = l.studio.button.center();
    assert!(l.studio.list.is_none());
    assert_eq!(l.hit(x, y), Target::Shown(Panel::Sources));
    app.tab = Tab::System;
    click(&mut app, &tokens, at_px, at(3));
    assert!(app.config.window.hidden.is_empty());
}

// ---- The Island -----------------------------------------------------------------

#[test]
fn the_island_opens_when_the_pointer_rests_on_it_and_closes_when_it_has_gone() {
    let (mut app, tokens) = app();
    app.config.window.island = glint_core::config::IslandOpens::Hover;
    let l = Layout::new(&app, SIZE, &tokens);
    // At the top center, in a strip the content starts under.
    let k = &tokens.island;
    assert_eq!(l.chrome.nav.y, k.top);
    assert!((l.chrome.nav.center().0 - SIZE.0 / 2.0).abs() < 1e-9);
    assert_eq!(l.chrome.content.y, k.strip());
    let (x, y) = l.chrome.nav.center();
    step(&mut app, &tokens, Msg::Pointer(x, y), at(0));
    ticks(&mut app, &tokens, 0, 240, 16);
    assert!(!app.island.open, "half a beat first");
    ticks(&mut app, &tokens, 256, 256, 1);
    assert!(app.island.open);
    // Open, it is wider and its places take the pointer.
    let open = Layout::new(&app, SIZE, &tokens);
    assert!(open.chrome.nav.w > l.chrome.nav.w);
    let (cx, cy) = open.chrome.tabs[1].center();
    assert_eq!(open.hit(cx, cy), Target::Tab(Tab::Clips));
    // Away: three quarters of a beat later it closes; back sooner, it stays.
    step(&mut app, &tokens, Msg::Pointer(x, 400.0), at(300));
    step(&mut app, &tokens, Msg::Pointer(cx, cy), at(500));
    ticks(&mut app, &tokens, 500, 900, 16);
    assert!(app.island.open);
    step(&mut app, &tokens, Msg::PointerLeft, at(1000));
    ticks(&mut app, &tokens, 1000, 1368, 16);
    assert!(app.island.open);
    ticks(&mut app, &tokens, 1376, 1376, 1);
    assert!(!app.island.open);
    ticks(&mut app, &tokens, 1376, 3000, 16);
    assert!(!app.animating(&tokens, at(3000)));
}

#[test]
fn a_press_opens_the_island_to_stay_and_escape_or_a_press_elsewhere_closes_it() {
    let (mut app, tokens) = app();
    let l = Layout::new(&app, SIZE, &tokens);
    let island = l.chrome.nav.center();
    assert_eq!(
        click(&mut app, &tokens, island, at(0)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert!(app.island.open && app.island.held);
    // Held: the pointer going away does not close it.
    step(&mut app, &tokens, Msg::PointerLeft, at(10));
    ticks(&mut app, &tokens, 10, 2000, 16);
    assert!(app.island.open);
    assert!(
        step(
            &mut app,
            &tokens,
            Msg::Key(Key::Escape, Mods::default()),
            at(2000)
        )
        .is_empty()
    );
    assert!(!app.island.open);
    // A press elsewhere closes it and still does what it does there.
    click(&mut app, &tokens, island, at(2100));
    let canvas = Layout::new(&app, SIZE, &tokens).area.center();
    click(&mut app, &tokens, canvas, at(2200));
    assert!(!app.island.open);
    assert_eq!(app.studio.selected, Some(0), "the press reached the canvas");
}

#[test]
fn choosing_a_place_sends_the_comet_round_and_its_name_inks_in_from_the_left() {
    let (mut app, tokens) = app();
    let l = Layout::new(&app, SIZE, &tokens);
    click(&mut app, &tokens, l.chrome.nav.center(), at(0));
    let open = Layout::new(&app, SIZE, &tokens);
    let cmds = click(&mut app, &tokens, open.chrome.tabs[2].center(), at(1000));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(app.tab, Tab::System);
    assert!(!app.island.open);
    let rim = |app: &App, now: Timestamp| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts)
            .items
            .into_iter()
            .find_map(|i| match i {
                Item::Rim {
                    id,
                    comet,
                    comet_intensity,
                    ..
                } if id != "canvas edge" => Some((comet, comet_intensity)),
                _ => None,
            })
            .expect("a rim")
    };
    // The comet starts at the left end and runs clockwise, lit while it travels;
    // once round, it is gone.
    let (head, light) = rim(&app, at(1100));
    let travel = (head - island_from()).rem_euclid(1.0);
    assert!(travel > 0.25 && light > 0.0, "{head} {light}");
    let round = tokens.beats(tokens.island.comet_beats).as_millis() as u64;
    assert_eq!(rim(&app, at(1000 + round)).1, 0.0);
    // The name inks in letter by letter: the first lit before the last.
    let letters = |now: Timestamp| {
        let (items, _) = drawn(&app, &tokens, now);
        items
            .into_iter()
            .filter(|(id, _)| id == "island place")
            .map(|(_, o)| o)
            .collect::<Vec<_>>()
    };
    let inking = (1000..1600)
        .step_by(16)
        .map(|ms| letters(at(ms)))
        .find(|l| l.len() > 1 && l[0] > *l.last().expect("letters"));
    assert!(inking.is_some(), "never inked from the left");
    assert_eq!(letters(at(3000)), [1.0], "whole once inked");
    // By the keyboard: no comet.
    let cmds = step(&mut app, &tokens, Msg::Key(Key::Digit(1), ctrl()), at(5000));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(rim(&app, at(5050)).1, 0.0);
}

fn island_from() -> f64 {
    glint_app::island::COMET_FROM
}

#[test]
fn a_layer_row_dragged_over_another_takes_its_layer_in_one_undo_step() {
    let (mut app, tokens) = app();
    app.studio
        .add(glint_core::scene::Source::image(r"C:\art\logo.png"));
    let kinds = |app: &App| {
        app.studio
            .profile
            .sources()
            .iter()
            .map(|s| s.kind)
            .collect::<Vec<_>>()
    };
    let before = kinds(&app);
    assert_eq!(before, [Kind::Game, Kind::Webcam, Kind::Image]);
    // Rows are front first: drag the back row (the game) onto the front row.
    let l = Layout::new(&app, SIZE, &tokens);
    let back = l.studio.rows.last().expect("rows").row.center();
    let front = l.studio.rows[0].row.center();
    step(&mut app, &tokens, Msg::Pointer(back.0, back.1), at(0));
    step(&mut app, &tokens, Msg::Press, at(0));
    assert_eq!(app.studio.selected, Some(0));
    // Past the middle row, then above the first: it goes as far as the front.
    let middle = l.studio.rows[1].row.center();
    step(&mut app, &tokens, Msg::Pointer(middle.0, middle.1), at(10));
    assert_eq!(kinds(&app), [Kind::Webcam, Kind::Game, Kind::Image]);
    step(
        &mut app,
        &tokens,
        Msg::Pointer(front.0, front.1 - 400.0),
        at(20),
    );
    assert_eq!(kinds(&app), [Kind::Webcam, Kind::Image, Kind::Game]);
    assert_eq!(app.studio.selected, Some(2), "the selection follows");
    let cmds = step(&mut app, &tokens, Msg::Release, at(30));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::SetProfile(_)))),
        "{cmds:?}"
    );
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Letter('Z'), ctrl()),
        at(40),
    );
    assert_eq!(kinds(&app), before, "one undo for the whole drag");

    // The keyboard does the same a layer at a time: Ctrl+Up forward, Ctrl+Down back.
    app.studio.selected = Some(0);
    step(&mut app, &tokens, Msg::Key(Key::Up, ctrl()), at(50));
    assert_eq!(kinds(&app), [Kind::Webcam, Kind::Game, Kind::Image]);
    step(&mut app, &tokens, Msg::Key(Key::Down, ctrl()), at(60));
    assert_eq!(kinds(&app), before);
}

#[test]
fn the_buffer_ring_saves_the_hotkey_s_length_from_any_tab() {
    for tab in Tab::ALL {
        let (mut app, tokens) = app();
        app.tab = tab;
        let l = Layout::new(&app, SIZE, &tokens);
        let cmds = click(&mut app, &tokens, l.chrome.ring.center(), at(0));
        assert_eq!(cmds, [Cmd::Ask(Request::Save { seconds: 0 })], "{tab:?}");
    }
}

/// the selection is a drop whose front leads; turned on its
/// way, both ends carry on from where they are, without a jump.
#[test]
fn a_switch_during_a_switch_glides_on_from_where_the_selection_is() {
    let (mut app, tokens) = app();
    assert_eq!(app.tab_span(&tokens, at(0)), (0.0, 0.0), "at rest, one tab");
    step(&mut app, &tokens, Msg::Key(Key::Digit(3), ctrl()), at(1000));
    let mid = at(1000 + wipe_length(&tokens, true).as_millis() as u64 / 3);
    let (back, front) = app.tab_span(&tokens, mid);
    assert!(back > 0.0 && front > back && front <= 2.0, "{back} {front}");
    assert!(front - back <= tokens.motion.liquid.reach + 1e-9);
    step(&mut app, &tokens, Msg::Key(Key::Digit(2), ctrl()), mid);
    assert_eq!(app.tab_span(&tokens, mid), (back, front), "no jump");
    let end = mid + wipe_length(&tokens, true);
    assert_eq!(app.tab_span(&tokens, end), (1.0, 1.0));
    assert_eq!(app.tab_glide(&tokens, end).1, 1.0);
}

/// Every item's name in the scene at `now`, with its opacity.
fn drawn(app: &App, tokens: &Tokens, now: Timestamp) -> (Vec<(String, f64)>, glint_ui::sky::Sky) {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
    let items = scene
        .items
        .iter()
        .chain(&scene.backdrop)
        .map(|item| {
            let id = serde_json::to_value(item)
                .ok()
                .and_then(|v| v.get("id").and_then(|i| i.as_str()).map(String::from))
                .unwrap_or_default();
            (id, item.opacity())
        })
        .collect();
    (items, scene.sky)
}

/// Frame ticks every `every` ms from `from` to `to`, and the cues they played.
fn ticks(
    app: &mut App,
    tokens: &Tokens,
    from: u64,
    to: u64,
    every: u64,
) -> Vec<(u64, &'static str)> {
    let mut cues = Vec::new();
    let mut ms = from;
    while ms <= to {
        for cmd in app.frame(at(ms), tokens) {
            if let Cmd::Cue(name) = cmd {
                cues.push((ms, name));
            }
        }
        ms += every;
    }
    cues
}

#[test]
fn the_intro_strikes_the_mark_on_its_cue_holds_while_loading_and_hands_over_on_the_first_answer() {
    use glint_ui::motions::intro_frames;
    let (mut app, tokens) = app();
    app.begin_intro();
    // It starts on its first frame: here, 1 s after the app was made.
    ticks(&mut app, &tokens, 1000, 1000, 1);
    let (items, _) = drawn(&app, &tokens, at(1000));
    assert_eq!(
        items,
        vec![("intro ground".to_string(), 1.0)],
        "only the night over the app, which is not drawn under it"
    );

    // Input before the app is ready does nothing.
    let layout = Layout::new(&app, SIZE, &tokens);
    let clips = layout.chrome.tabs[1].center();
    step(&mut app, &tokens, Msg::Pointer(clips.0, clips.1), at(1100));
    assert!(step(&mut app, &tokens, Msg::Press, at(1100)).is_empty());
    assert!(step(&mut app, &tokens, Msg::Key(Key::Tab, ctrl()), at(1100)).is_empty());
    assert!(app.intro.is_some() && app.tab == Tab::Studio);

    // One cue, on the first frame at or past its start; the strike lands on its impact.
    let cues = ticks(&mut app, &tokens, 1016, 3000, 16);
    let start = intro_frames::cue_start(&tokens, false).as_millis() as u64;
    let first = 1000 + start.div_ceil(16) * 16;
    assert_eq!(cues, vec![(first, cue::INTRO)]);
    let impact = glint_ui::motions::cue_impact(&tokens, cue::INTRO);
    let kick = intro_frames::keyframe(&tokens, false);
    assert_eq!(
        app.intro_frame(&tokens, at(first) + impact),
        intro_frames::frame(&tokens, kick, None, false)
    );

    // Struck, it holds: the mark and its halo over the night, the app not there yet.
    assert!(!app.intro_ready(&tokens, at(3000)));
    let held = app.intro_frame(&tokens, at(3000));
    assert!(held.mark.is_some_and(|m| m.going == 0.0 && m.glint > 0.99));
    assert!(held.greeting.is_none() && held.covers());
    let (items, _) = drawn(&app, &tokens, at(3000));
    let ids: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["intro ground", "intro halo", "intro mark"]);

    // The service answers: the mark goes as the greeting is written, still over the
    // night.
    step(&mut app, &tokens, Msg::Status(Box::default()), at(3000));
    assert!(app.intro_ready(&tokens, at(3000)));
    ticks(&mut app, &tokens, 3016, 3600, 16);
    let (items, _) = drawn(&app, &tokens, at(3600));
    let has = |items: &[(String, f64)], id: &str| items.iter().any(|(i, _)| i == id);
    assert!(has(&items, "intro greeting") && has(&items, "intro writing"));
    assert!(!has(&items, "intro mark") && !has(&items, "island"));

    // Then its last stroke carries on to the Island as the app comes up.
    ticks(&mut app, &tokens, 3616, 5300, 16);
    let (items, _) = drawn(&app, &tokens, at(5300));
    assert!(has(&items, "island") && has(&items, "intro lift") && has(&items, "intro lift head"));
    let handing = app.intro_frame(&tokens, at(5300));
    assert!(handing.night > 0.0 && handing.night < 1.0, "{handing:?}");
    ticks(&mut app, &tokens, 5316, 6200, 16);
    assert!(app.intro.is_none());
    let (items, _) = drawn(&app, &tokens, at(6200));
    assert!(!items.iter().any(|(id, _)| id.starts_with("intro")));
}

/// the pointer is a light on the glass. It is drawn where the pointer is,
/// comes as it enters and goes once it leaves, and keeps no frames coming at rest.
#[test]
fn the_pointer_lights_the_glass_where_it_is_and_goes_when_it_leaves() {
    let (mut app, tokens) = app();
    let scene = |app: &App, now| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts).pointer
    };
    assert_eq!(scene(&app, at(0)), None, "no pointer yet");
    step(&mut app, &tokens, Msg::Pointer(300.0, 200.0), at(10));
    assert!(app.animating(&tokens, at(20)), "it comes");
    let fade = tokens.beats(tokens.glass.pointer.fade_beats);
    let lit = scene(&app, at(10) + fade).expect("lit");
    assert_eq!((lit.x, lit.y, lit.strength), (300.0, 200.0, 1.0));
    // The source it is on is outlined as hover lights, a little after;
    // then nothing moves.
    assert_eq!(app.pointed, Some(0), "on a source");
    assert!(!app.animating(&tokens, at(1000)), "at rest");
    // It follows the pointer exactly: no lag.
    step(&mut app, &tokens, Msg::Pointer(320.0, 180.0), at(10) + fade);
    let moved = scene(&app, at(10) + fade).expect("lit");
    assert_eq!((moved.x, moved.y), (320.0, 180.0));
    let gone = at(10) + fade;
    step(&mut app, &tokens, Msg::PointerLeft, gone);
    assert!(scene(&app, gone + fade / 2).is_some_and(|p| p.strength < 1.0));
    assert_eq!(scene(&app, gone + fade), None);
}

#[test]
fn once_ready_any_key_or_press_skips_the_intro_and_does_nothing_else() {
    for by_key in [false, true] {
        let (mut app, tokens) = app();
        app.begin_intro();
        ticks(&mut app, &tokens, 0, 0, 1);
        step(&mut app, &tokens, Msg::Status(Box::default()), at(50));
        ticks(&mut app, &tokens, 16, 400, 16);
        let layout = Layout::new(&app, SIZE, &tokens);
        let island = layout.chrome.nav.center();
        step(&mut app, &tokens, Msg::Pointer(island.0, island.1), at(400));
        let msg = if by_key {
            Msg::Key(Key::Tab, ctrl())
        } else {
            Msg::Press
        };
        assert!(step(&mut app, &tokens, msg, at(400)).is_empty());
        assert!(app.intro.is_none(), "skipped");
        assert_eq!(app.tab, Tab::Studio, "the skip did nothing else");
        assert!(!app.island.open);
        // Only the pointer resting on the Island is under way; away, nothing is.
        step(&mut app, &tokens, Msg::PointerLeft, at(400));
        assert!(!app.animating(&tokens, at(400)));
    }
}

#[test]
fn with_no_answer_the_intro_opens_by_itself_after_its_longest_hold() {
    use glint_ui::motions::intro_frames;
    let (mut app, tokens) = app();
    app.begin_intro();
    let cap = intro_frames::cap(&tokens, false).as_millis() as u64;
    ticks(&mut app, &tokens, 0, cap - 16, 16);
    assert!(app.intro.is_some() && !app.intro_ready(&tokens, at(cap - 16)));
    let open = intro_frames::length(&tokens, false, intro_frames::cap(&tokens, false));
    ticks(&mut app, &tokens, cap, open.as_millis() as u64 + 32, 16);
    assert!(app.intro.is_none());
}

#[test]
fn with_reduced_motion_the_intro_fades_with_its_cue_and_nothing_travels() {
    use glint_ui::motions::intro_frames;
    let (mut app, tokens) = app();
    app.reduced = true;
    app.begin_intro();
    step(&mut app, &tokens, Msg::Status(Box::default()), at(0));
    let mut cues = Vec::new();
    for ms in (0..=1300).step_by(10) {
        let cmds = app.frame(at(ms), &tokens);
        cues.extend(cmds.into_iter().filter(|c| matches!(c, Cmd::Cue(_))));
        let f = app.intro_frame(&tokens, at(ms));
        assert!(
            f.streak.is_none() && f.lift.is_none() && f.outline.is_none(),
            "{ms}"
        );
        assert!(
            f.mark
                .is_none_or(|m| m.written == 1.0 && m.going == 0.0 && !m.pen),
            "{ms}"
        );
        assert!(
            f.greeting
                .is_none_or(|g| g.written == 1.0 && g.pen.is_none()),
            "{ms}"
        );
    }
    assert_eq!(cues, vec![Cmd::Cue(cue::INTRO)]);
    assert!(app.intro.is_none());
    assert!(intro_frames::length(&tokens, true, std::time::Duration::ZERO).as_millis() <= 1300);
}

#[test]
fn the_game_s_video_is_its_own_only_where_it_differs_from_system_s() {
    let (mut app, _) = app();
    app.config.encode.fps = 60;
    app.config.encode.height = 0;
    // Nothing set, and a copy of System's rate (a profile starts as the default's).
    assert!(!app.own_video());
    app.studio.profile.output.fps = 60;
    assert!(!app.own_video());
    app.studio.profile.output.fps = 30;
    assert!(app.own_video());
    app.studio.profile.output.fps = 0;
    // A size: its own unless it is System's.
    app.studio.profile.output.height = 720;
    assert!(app.own_video());
    app.config.encode.height = 720;
    assert!(!app.own_video());
}

#[test]
fn studio_s_size_and_rate_are_fields_whose_menus_write_the_game_s_profile() {
    use glint_app::app::Popover;
    use glint_app::field::Field;
    let (mut app, tokens) = app();
    // They wait behind the button beside the game's name.
    let layout = Layout::new(&app, SIZE, &tokens);
    assert!(layout.studio.field(Field::OutputHeight).is_none());
    let video = layout.studio.video.expect("video button").center();
    assert_eq!(
        click(&mut app, &tokens, video, at(0)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert_eq!(app.popover, Some(Popover::Video));
    let layout = Layout::new(&app, SIZE, &tokens);
    let size = layout
        .studio
        .field(Field::OutputHeight)
        .expect("size field");
    // The chevron opens the menu; 720p is the fourth entry, after System's.
    let chevron = (size.x + size.w - size.h / 2.0, size.y + size.h / 2.0);
    assert_eq!(
        click(&mut app, &tokens, chevron, at(1)),
        [Cmd::Cue(cue::SELECT)]
    );
    let menu = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    let cmds = click(&mut app, &tokens, menu.items[3].center(), at(2));
    let sent: Vec<_> = cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::Ask(Request::SetProfile(p)) => Some(p.output),
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "{cmds:?}");
    assert_eq!((sent[0].width, sent[0].height), (0, 720));
    assert!(app.menu.is_none());
    // The menu closed; the popover stays for the next.
    // A rate is typed: digits, then Enter.
    let rate = Layout::new(&app, SIZE, &tokens)
        .studio
        .field(Field::OutputFps)
        .expect("rate field");
    click(&mut app, &tokens, rate.center(), at(3));
    step(&mut app, &tokens, Msg::Text("144".into()), at(4));
    let cmds = press_key(&mut app, &tokens, Key::Enter, Mods::default(), 5);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::SetProfile(p)) if p.output.fps == 144)),
        "{cmds:?}"
    );
    // Escape closes it; so does a press anywhere else, which does nothing more.
    assert_eq!(app.popover, Some(Popover::Video));
    press_key(&mut app, &tokens, Key::Escape, Mods::default(), 6);
    assert_eq!(app.popover, None);
    let layout = Layout::new(&app, SIZE, &tokens);
    click(
        &mut app,
        &tokens,
        layout.studio.video.expect("video").center(),
        at(7),
    );
    let selected = app.studio.selected;
    let canvas = layout.canvas.center();
    assert!(click(&mut app, &tokens, canvas, at(8)).is_empty());
    assert_eq!((app.popover.clone(), app.studio.selected), (None, selected));
}

#[test]
fn studio_s_preview_is_a_setting_from_the_light_default_to_the_output_s_own() {
    use glint_app::studio::PREVIEWS;
    let (mut app, tokens) = app();
    // The default is the old fixed preview.
    let plan = app.preview_plan();
    assert_eq!(plan.size, (1620, 540));
    assert_eq!(plan.every, std::time::Duration::from_secs_f64(1.0 / 15.0));
    assert_eq!(app.preview_choice(), Some(0));

    // A chip in the video's popover writes [studio] and the plan follows.
    app.popover = Some(glint_app::app::Popover::Video);
    let layout = Layout::new(&app, SIZE, &tokens);
    let sixty = layout.studio.popover.expect("popover").previews[2]
        .1
        .center();
    let cmds = click(&mut app, &tokens, sixty, at(10));
    let written: Vec<_> = cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::SetSection(s) => Some(s.table()),
            _ => None,
        })
        .collect();
    assert_eq!(written, vec!["studio"], "{cmds:?}");
    assert_eq!(app.preview_choice(), Some(2));
    assert_eq!(app.preview_plan().size, (3240, 1080));

    // Native follows the output: its rate and size, else the encoder's rate and the
    // picture's own size.
    app.config.studio.preview_fps = PREVIEWS[3].0;
    app.config.studio.preview_height = PREVIEWS[3].1;
    app.studio.profile.output.fps = 0;
    app.studio.profile.output.height = 0;
    app.studio.config_fps = 144;
    let native = app.preview_plan();
    assert_eq!(
        native.every,
        std::time::Duration::from_secs_f64(1.0 / 144.0)
    );
    assert_eq!(native.size.1, glint_core::profiles::MAX_SIDE);
    app.studio.profile.output.fps = 60;
    app.studio.profile.output.height = 1440;
    let native = app.preview_plan();
    assert_eq!(native.every, std::time::Duration::from_secs_f64(1.0 / 60.0));
    assert_eq!(native.size, (4320, 1440));
}

fn profiles_sent(cmds: &[Cmd]) -> Vec<glint_core::profiles::Profile> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::Ask(Request::SetProfile(p)) => Some((**p).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_strip_s_settings_open_from_its_button_over_the_selection() {
    use glint_app::app::Popover;
    use glint_app::field::Field;
    use glint_core::mixer::Source;
    let (mut lone, _) = app();
    let (mut app, tokens) = app();
    app.studio.selected = Some(0);
    let l = Layout::new(&app, SIZE, &tokens);
    assert_eq!(l.studio.strips.len(), 2, "the game and the mic");
    // The name is only a name; the button opens the settings.
    assert_eq!(
        click(
            &mut app,
            &tokens,
            l.studio.strips[1].name.expect("the mic's name").center(),
            at(0)
        ),
        []
    );
    assert_eq!(app.popover, None);
    let cmds = click(
        &mut app,
        &tokens,
        l.studio.strips[1].settings.center(),
        at(1),
    );
    assert_eq!(app.popover, Some(Popover::Strip(Source::Mic)));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    // Over the canvas's selection, which keeps its lens under them.
    let l = Layout::new(&app, SIZE, &tokens);
    let s = &l.studio;
    assert_eq!(app.studio.selected, Some(0));
    assert!(!s.masks.is_empty());
    let pop = s.popover.as_ref().expect("popover");
    assert!(pop.mono.is_some() && pop.balance.is_some());
    assert!(s.field(Field::Delay).is_some());
    assert_eq!(pop.links.len(), 2, "a game's strips can be its own");
    // Studio's keys wait while it is open: nothing under it goes.
    let sources = app.studio.profile.sources().len();
    press_key(&mut app, &tokens, Key::Delete, Mods::default(), 2);
    assert_eq!(app.studio.profile.sources().len(), sources);
    // A press outside closes it and does nothing more.
    let tracks = app.config.audio.game.tracks.clone();
    let last = *s.strips[0]
        .tracks
        .iter()
        .rev()
        .find(|r| r.w > 0.0)
        .expect("a track in use");
    let ((x, y), r) = (last.center(), pop.rect);
    assert!(x >= r.x + r.w || y >= r.y + r.h, "clear of the popover");
    assert!(click(&mut app, &tokens, last.center(), at(3)).is_empty());
    assert_eq!(app.popover, None);
    assert_eq!(app.config.audio.game.tracks, tracks);
    // The default profile's strips are the shared ones: no choice to make.
    lone.status = None;
    lone.chosen = Some(String::new());
    lone.studio.profile = glint_core::profiles::Profile::default();
    lone.popover = Some(Popover::Strip(Source::Game));
    let l = Layout::new(&lone, SIZE, &tokens);
    let pop = l.studio.popover.expect("popover");
    assert!(pop.links.is_empty() && pop.mono.is_some());
}

#[test]
fn a_shared_fader_follows_the_pointer_and_is_written_to_the_config_once() {
    let (mut app, tokens) = app();
    let l = Layout::new(&app, SIZE, &tokens);
    let game = l.studio.strips[0].axis;
    let y = game.center().1;
    step(
        &mut app,
        &tokens,
        Msg::Pointer(game.x + game.w * 0.5, y),
        at(0),
    );
    assert!(step(&mut app, &tokens, Msg::Press, at(0)).is_empty());
    // Halfway along -60 to +12 dB is -24 dB.
    let g = app.config.audio.game.gain;
    assert!((g - 0.063).abs() < 0.001, "{g}");
    // Past the left end: off. Nothing is written while it moves.
    let moved = step(&mut app, &tokens, Msg::Pointer(game.x - 40.0, y), at(1));
    assert!(moved.is_empty());
    assert_eq!(app.config.audio.game.gain, 0.0);
    // Back near 0 dB, it lands on it.
    let unity = glint_ui::meter::fader_fraction(1.0, &tokens);
    let near = game.x + game.w * unity + 1.0;
    step(&mut app, &tokens, Msg::Pointer(near, y), at(2));
    assert_eq!(app.config.audio.game.gain, 1.0);
    step(&mut app, &tokens, Msg::Pointer(game.x - 40.0, y), at(3));
    let cmds = step(&mut app, &tokens, Msg::Release, at(4));
    assert_eq!(sections(&cmds), [Section::Audio(app.config.audio.clone())]);
    assert!(profiles_sent(&cmds).is_empty());
    // Mute and a track: written at once, to the config.
    let l = Layout::new(&app, SIZE, &tokens);
    let mic = l.studio.strips[1];
    let cmds = click(&mut app, &tokens, mic.mute.center(), at(5));
    assert!(app.config.audio.mic.muted);
    assert_eq!(sections(&cmds), [Section::Audio(app.config.audio.clone())]);
    // A track in use, from its row; one not yet in use, from the strip's settings,
    // which show all six.
    assert_eq!(
        mic.tracks[5].w, 0.0,
        "track 6 is not in use: not on the row"
    );
    click(&mut app, &tokens, mic.tracks[0].center(), at(6));
    assert_eq!(app.config.audio.mic.tracks, [3]);
    click(&mut app, &tokens, mic.tracks[0].center(), at(7));
    click(&mut app, &tokens, mic.settings.center(), at(8));
    let l = Layout::new(&app, SIZE, &tokens);
    let pop = l.studio.popover.expect("popover");
    assert_eq!(pop.routes.len(), 6);
    let six = pop.routes.iter().find(|(_, k, _)| *k == 6).expect("six").2;
    click(&mut app, &tokens, six.center(), at(9));
    assert_eq!(app.config.audio.mic.tracks, [1, 3, 6]);
    // In use now, it is on every row.
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(l.studio.strips.iter().all(|s| s.tracks[5].w > 0.0));
}

#[test]
fn a_game_s_own_strip_is_sent_in_its_profile_and_linking_again_drops_it() {
    use glint_app::field::Field;
    use glint_core::mixer::{Own, Source};
    let (mut app, tokens) = app();
    let none = Mods::default();
    let l = Layout::new(&app, SIZE, &tokens);
    let settings = l.studio.strips[1].settings.center();
    click(&mut app, &tokens, settings, at(0));
    let shared = app.config.audio.mic.strip();
    let l = Layout::new(&app, SIZE, &tokens);
    let pop = l.studio.popover.clone().expect("popover");
    let link = |own: bool| pop.links.iter().find(|(o, _)| *o == own).expect("link").1;
    let unlink = link(true);
    let cmds = click(&mut app, &tokens, unlink.center(), at(1));
    assert!(app.owns(&Source::Mic));
    let own = Own {
        source: "mic".into(),
        strip: shared.clone(),
    };
    assert_eq!(profiles_sent(&cmds)[0].mixer, std::slice::from_ref(&own));
    assert_eq!(app.studio.profile.mixer, [own]);
    // Now the mic's controls change the game's strip; the config is left alone.
    let cmds = click(&mut app, &tokens, pop.mono.expect("mono").center(), at(2));
    assert!(sections(&cmds).is_empty());
    assert_eq!(profiles_sent(&cmds).len(), 1);
    // The balance follows the pointer and is sent where it is let go.
    let balance = pop.balance.expect("balance");
    let y = balance.center().1;
    step(&mut app, &tokens, Msg::Pointer(balance.x, y), at(5));
    step(&mut app, &tokens, Msg::Press, at(5));
    step(&mut app, &tokens, Msg::Pointer(balance.x - 50.0, y), at(6));
    let cmds = step(&mut app, &tokens, Msg::Release, at(7));
    assert_eq!(profiles_sent(&cmds).len(), 1);
    // The delay is typed.
    let delay = l.studio.field(Field::Delay).expect("delay");
    click(&mut app, &tokens, delay.center(), at(8));
    step(&mut app, &tokens, Msg::Text("120".into()), at(9));
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, 10);
    assert_eq!(profiles_sent(&cmds).len(), 1);
    // A track not yet in use, from the settings' six.
    let five = pop.routes.iter().find(|(_, k, _)| *k == 5).expect("five").2;
    let cmds = click(&mut app, &tokens, five.center(), at(10));
    assert_eq!(profiles_sent(&cmds).len(), 1);
    // Closed, the strip's row writes there too.
    press_key(&mut app, &tokens, Key::Escape, none, 10);
    let l = Layout::new(&app, SIZE, &tokens);
    let mic = l.studio.strips[1];
    let cmds = click(&mut app, &tokens, mic.mute.center(), at(10));
    assert!(sections(&cmds).is_empty());
    assert_eq!(profiles_sent(&cmds).len(), 1);
    let strip = &app.studio.profile.mixer[0].strip;
    assert!(strip.muted && strip.mono);
    assert_eq!(
        (strip.tracks.as_slice(), strip.balance),
        ([1, 3, 5].as_slice(), -1.0)
    );
    assert_eq!(strip.offset_ms, 120);
    assert_eq!(app.config.audio.mic.strip(), shared);
    // Following every game again drops the game's strip. Track 5 in use moved the
    // row's buttons: they are found again.
    let l = Layout::new(&app, SIZE, &tokens);
    click(
        &mut app,
        &tokens,
        l.studio.strips[1].settings.center(),
        at(11),
    );
    let l = Layout::new(&app, SIZE, &tokens);
    let pop = l.studio.popover.expect("popover");
    let relink = pop.links.iter().find(|(o, _)| !*o).expect("link").1;
    let cmds = click(&mut app, &tokens, relink.center(), at(11));
    assert!(app.studio.profile.mixer.is_empty());
    assert!(profiles_sent(&cmds)[0].mixer.is_empty());
    assert_eq!(app.strips()[1].1, shared);
}

#[test]
fn levels_light_the_meters_and_keep_frames_coming_until_they_fall() {
    use glint_core::ipc::SourceLevel;
    use glint_core::mixer::Level;
    let (mut app, tokens) = app();
    assert!(!app.animating(&tokens, at(0)));
    let levels = vec![SourceLevel {
        source: "game".into(),
        level: Level {
            peak: [0.5; 2],
            rms: [0.2; 2],
        },
    }];
    step(&mut app, &tokens, Msg::Levels(levels), at(0));
    assert!(app.animating(&tokens, at(100)));
    assert_eq!(
        find(&app, &tokens, at(100), "meter rms").len(),
        2,
        "both sides"
    );
    assert!(find(&app, &tokens, at(100), "meter rms over").is_empty());
    // Long after, it has fallen away and the frames stop.
    assert!(!app.animating(&tokens, at(60_000)));
    assert!(find(&app, &tokens, at(60_000), "meter rms").is_empty());
}

#[test]
fn the_meters_rest_while_the_window_is_away() {
    use glint_core::ipc::SourceLevel;
    use glint_core::mixer::Level;
    let (mut app, tokens) = app();
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(
        app.wants_levels(&l),
        "Studio, a sound to meter, someone here"
    );
    let levels = vec![SourceLevel {
        source: "game".into(),
        level: Level {
            peak: [0.5; 2],
            rms: [0.2; 2],
        },
    }];
    step(&mut app, &tokens, Msg::Levels(levels.clone()), at(0));
    assert_eq!(find(&app, &tokens, at(100), "meter rms").len(), 2);
    // Alt-tabbed away: no level is asked for, drawn, or redrawn for.
    step(&mut app, &tokens, Msg::Focused(false), at(200));
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(!app.wants_levels(&l));
    // Once the canvas has frosted over, nothing is redrawn.
    let frosted = 200 + tokens.beats(tokens.studio.frost_in_beats).as_millis() as u64;
    assert!(!app.animating(&tokens, at(frosted)));
    for id in ["meter rms", "meter peak", "meter hold"] {
        assert!(find(&app, &tokens, at(300), id).is_empty(), "{id}");
    }
    // Back, they show again.
    step(&mut app, &tokens, Msg::Focused(true), at(400));
    step(&mut app, &tokens, Msg::Levels(levels), at(400));
    assert_eq!(find(&app, &tokens, at(450), "meter rms").len(), 2);
}

#[test]
fn the_meters_can_run_in_the_background_too() {
    use glint_core::config::Runs;
    use glint_core::ipc::SourceLevel;
    use glint_core::mixer::Level;
    let (mut app, tokens) = app();
    // Chosen on the Window page: written to [studio].
    let tab = app.tab;
    app.tab = Tab::System;
    let at_px = place(&mut app, &tokens, Target::Meters(Runs::Always));
    let cmds = click(&mut app, &tokens, at_px, at(0));
    assert_eq!(app.config.studio.meters, Runs::Always);
    assert_eq!(sections(&cmds), [Section::Studio(app.config.studio)]);
    app.tab = tab;
    // Alt-tabbed away, they are still asked for, drawn and redrawn for.
    step(&mut app, &tokens, Msg::Focused(false), at(100));
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(app.wants_levels(&l));
    let levels = vec![SourceLevel {
        source: "game".into(),
        level: Level {
            peak: [0.5; 2],
            rms: [0.2; 2],
        },
    }];
    step(&mut app, &tokens, Msg::Levels(levels), at(200));
    assert_eq!(find(&app, &tokens, at(250), "meter rms").len(), 2);
    assert!(app.animating(&tokens, at(250)));
    // Back to Focused: away, they rest again.
    app.config.studio.meters = Runs::Focused;
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(!app.wants_levels(&l));
    assert!(find(&app, &tokens, at(300), "meter rms").is_empty());
}

// ---- The canvas in the light ----------------------------------------------------

/// A picture of one color (sRGB bytes).
fn solid(rgb: [u8; 3]) -> glint_ui::scene::Picture {
    let (w, h) = (16u32, 9u32);
    let bgra: Vec<u8> = (0..w * h)
        .flat_map(|_| [rgb[2], rgb[1], rgb[0], 255])
        .collect();
    glint_ui::scene::Picture {
        key: u64::from(rgb[0]) << 16 | u64::from(rgb[1]) << 8 | u64::from(rgb[2]),
        width: w,
        height: h,
        bgra: std::sync::Arc::from(bgra),
    }
}

#[test]
fn in_studio_the_sky_takes_the_canvas_s_hues_and_gives_them_back() {
    use glint_ui::sky::oklab;
    let (mut app, tokens) = closed();
    app.game_frame = Some(solid([230, 90, 20]));
    assert!(drawn(&app, &tokens, at(0)).1.colors.is_none());
    // Read once the frames run: the lights turn toward the game's orange, slowly, at
    // the ambient rate (even with reduced motion: it is a fade), never at the
    // display's.
    app.frame(at(1000), &tokens);
    assert!(app.glow.lent());
    app.reduced = true;
    assert!(app.ambient_frames(at(1500), &tokens));
    assert!(!app.animating(&tokens, at(1500)));
    app.reduced = false;
    let fade = tokens.beats(tokens.sky.ambient.fade_beats).as_millis() as u64;
    let landed = drawn(&app, &tokens, at(1000 + fade))
        .1
        .colors
        .expect("lent");
    // Turned from its own indigo toward the orange: warmer in both of OKLab's axes,
    // by the share it takes.
    let [_, a, b] = oklab(landed[0]);
    let [_, a0, b0] = oklab(glint_ui::sky::rgb(tokens.palette(Theme::Dark).lights[0]));
    assert!(a > a0 && b > b0, "the cool light is warmer now: {landed:?}");
    // Alt-tabbed away, the canvas is not read.
    step(&mut app, &tokens, Msg::Focused(false), at(6000));
    app.game_frame = Some(solid([20, 40, 230]));
    app.frame(at(8000), &tokens);
    assert!(!app.glow.moving(at(8000), &tokens));
    assert!(!app.ambient_frames(at(8000), &tokens));
    // Back, it is read again and turns blue.
    step(&mut app, &tokens, Msg::Focused(true), at(9000));
    app.frame(at(9000), &tokens);
    assert!(app.glow.moving(at(9100), &tokens));
    let blue = drawn(&app, &tokens, at(9000 + fade))
        .1
        .colors
        .expect("lent");
    assert!(oklab(blue[0])[2] < 0.0, "{blue:?}");
    // Leaving Studio gives the lights back.
    app.tab = Tab::Clips;
    app.frame(at(20_000), &tokens);
    assert!(!app.glow.lent());
    assert!(drawn(&app, &tokens, at(20_000 + fade)).1.colors.is_none());
}

#[test]
fn a_color_is_added_and_picked_from_its_swatch() {
    use glint_core::scene::{hex_of_hsv, hsv_of};
    let (mut app, tokens) = app();
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(1));
    let adds = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds")
        .adds;
    let color = adds
        .iter()
        .find(|(k, _)| *k == Kind::Color)
        .expect("offered");
    let cmds = click(&mut app, &tokens, color.1.center(), at(2));
    assert!(profile_sent(&cmds).is_some());
    let added = app.studio.profile.sources().last().expect("added").clone();
    let accent = tokens.accent(glint_core::tokens::Theme::Dark).to_hex();
    assert_eq!(
        (added.kind, added.color.as_str()),
        (Kind::Color, accent.as_str())
    );
    assert_eq!(
        app.studio.selected,
        Some(app.studio.profile.sources().len() - 1)
    );
    assert!(
        app.color_pictures.contains_key(&accent),
        "drawn from its picture"
    );
    // Still offered: a scene can hold several.
    // The list grew by a row, so the button moved.
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(3));
    let adds = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds")
        .adds;
    assert!(adds.iter().any(|(k, _)| *k == Kind::Color));
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Escape, Mods::default()),
        at(4),
    );
    // Its swatch, in the lens, opens the picker at its hue.
    let swatch = Layout::new(&app, SIZE, &tokens)
        .studio
        .swatch
        .expect("a color's lens has a swatch");
    assert_eq!(
        click(&mut app, &tokens, swatch.center(), at(5)),
        [Cmd::Cue(cue::SELECT)]
    );
    let (hue, ..) = hsv_of(&accent);
    assert_eq!(
        app.popover,
        Some(glint_app::app::Popover::Color {
            hue: hue.round() as u16
        })
    );
    let picker = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("the picker");
    let (shade, strip) = (picker.shade.expect("square"), picker.hue.expect("strip"));
    // The square's top right: the hue at its fullest.
    let cmds = click(
        &mut app,
        &tokens,
        (shade.x + shade.w - 0.5, shade.y + 0.5),
        at(6),
    );
    let sent = profile_sent(&cmds).expect("sent");
    let full = hex_of_hsv(hue.round(), 1.0, 1.0);
    assert_eq!(sent.sources().last().unwrap().color, full);
    // Dragged along the strip, the hue follows and the color keeps its fullness;
    // the profile is sent once, where it is let go.
    let y = strip.y + strip.h / 2.0;
    step(&mut app, &tokens, Msg::Pointer(strip.x + 1.0, y), at(7));
    step(&mut app, &tokens, Msg::Press, at(7));
    let mid = strip.x + strip.w / 2.0;
    let moved = step(&mut app, &tokens, Msg::Pointer(mid, y), at(8));
    assert!(profile_sent(&moved).is_none());
    let cmds = step(&mut app, &tokens, Msg::Release, at(9));
    let sent = profile_sent(&cmds).expect("sent once let go");
    let (h, s, v) = hsv_of(&sent.sources().last().unwrap().color);
    assert!((h - 180.0).abs() <= 1.5, "{h}");
    assert!(s > 0.99 && v > 0.99, "{s} {v}");
    assert_eq!(
        app.popover,
        Some(glint_app::app::Popover::Color { hue: 180 })
    );
    // A grey keeps the picker's hue: the square's left edge is grey.
    click(
        &mut app,
        &tokens,
        (shade.x + 0.5, shade.y + shade.h / 2.0),
        at(10),
    );
    assert_eq!(
        app.popover,
        Some(glint_app::app::Popover::Color { hue: 180 })
    );
    let (_, s, _) = hsv_of(&app.studio.profile.sources().last().unwrap().color);
    assert!(s < 0.05);
    // One undo step takes the drag back whole.
    let before = app.studio.profile.sources().last().unwrap().color.clone();
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Letter('Z'), ctrl()),
        at(11),
    );
    assert_ne!(app.studio.profile.sources().last().unwrap().color, before);
}

#[test]
fn a_text_is_added_typed_drawn_and_kept_as_one_step() {
    use glint_app::app::Popover;
    use glint_app::studio::Look;
    let (mut app, tokens) = app();
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(1));
    let adds = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds")
        .adds;
    let text = adds
        .iter()
        .find(|(k, _)| *k == Kind::Text)
        .expect("offered");
    let cmds = click(&mut app, &tokens, text.1.center(), at(2));
    assert!(profile_sent(&cmds).is_some());
    let index = app.studio.profile.sources().len() - 1;
    let added = app.studio.profile.sources()[index].clone();
    assert_eq!(
        (added.kind, added.text.words.as_str()),
        (Kind::Text, "Text")
    );
    // Its words open at once, chosen.
    assert_eq!(app.popover, Some(Popover::Words));
    assert!(app.words.as_ref().is_some_and(|w| w.fresh));

    // The shell is asked to draw them as tall as they show in the frame, once.
    let layout = Layout::new(&app, SIZE, &tokens);
    let asked: Vec<(String, u32)> = app
        .wants(&layout)
        .into_iter()
        .filter_map(|c| match c {
            Cmd::Caption { key, px, .. } => Some((key, px)),
            _ => None,
        })
        .collect();
    let key = added.text_key().unwrap();
    let px = glint_core::scene::text_px(0.1, app.studio.frame().1);
    assert_eq!(asked, [(key.clone(), px)]);
    assert!(
        !app.wants(&layout)
            .iter()
            .any(|c| matches!(c, Cmd::Caption { .. }))
    );
    assert!(
        app.studio.layers().iter().all(|l| l.index != index),
        "not drawn yet"
    );
    let picture = glint_ui::scene::Picture {
        key: 7,
        width: 40,
        height: 10,
        bgra: std::sync::Arc::from(vec![255u8; 1600]),
    };
    step(
        &mut app,
        &tokens,
        Msg::Captioned {
            key,
            px,
            picture: Some(picture),
        },
        at(3),
    );
    let layers = app.studio.layers();
    let layer = layers.iter().find(|l| l.index == index).expect("drawn");
    assert!(
        (layer.dest.w / layer.dest.h - 4.0).abs() < 0.01,
        "its drawing's shape"
    );

    // Typed: the first key replaces the words; they show as they are typed.
    for (msg, n) in [
        (Msg::Text("GG".into()), 4),
        (Msg::Text(" WP".into()), 5),
        (Msg::Key(Key::Backspace, Mods::default()), 6),
        (
            Msg::Key(
                Key::Enter,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            ),
            7,
        ),
        (Msg::Text("x".into()), 8),
    ] {
        assert!(profile_sent(&step(&mut app, &tokens, msg, at(n))).is_none());
    }
    assert_eq!(app.studio.profile.sources()[index].text.words, "GG W\nx");
    // Enter keeps them, as one step.
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Enter, Mods::default()),
        at(9),
    );
    let sent = profile_sent(&cmds).expect("sent");
    assert_eq!(sent.sources()[index].text.words, "GG W\nx");
    assert_eq!((app.popover.clone(), app.words.clone()), (None, None));
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Letter('Z'), ctrl()),
        at(10),
    );
    assert_eq!(app.studio.profile.sources()[index].text.words, "Text");
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Letter('Y'), ctrl()),
        at(11),
    );
    assert_eq!(app.studio.profile.sources()[index].text.words, "GG W\nx");

    // Escape puts back what was there.
    app.studio.selected = Some(index);
    serve_captions(&mut app, &tokens, at(11));
    let letters = Layout::new(&app, SIZE, &tokens)
        .studio
        .letters
        .expect("a text's lens has its letters");
    click(&mut app, &tokens, letters.center(), at(12));
    assert_eq!(app.popover, Some(Popover::Words));
    step(&mut app, &tokens, Msg::Text("zzz".into()), at(13));
    assert_eq!(app.studio.profile.sources()[index].text.words, "zzz");
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Key(Key::Escape, Mods::default()),
        at(14),
    );
    assert!(profile_sent(&cmds).is_none());
    assert_eq!(app.studio.profile.sources()[index].text.words, "GG W\nx");

    // A look's switch turns it on, and says so.
    click(&mut app, &tokens, letters.center(), at(15));
    let looks = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("words")
        .looks;
    let bold = looks.iter().find(|(l, _)| *l == Look::Bold).expect("bold");
    let cmds = click(&mut app, &tokens, bold.1.center(), at(16));
    assert!(
        profile_sent(&cmds).expect("sent").sources()[index]
            .text
            .bold
    );
    // Pressing the switch kept the words untouched.
    assert_eq!(app.studio.profile.sources()[index].text.words, "GG W\nx");
}

/// Draws every text the app asks for as the shell would: here, a block 4:1.
fn serve_captions(app: &mut App, tokens: &Tokens, now: Timestamp) {
    let layout = Layout::new(app, SIZE, tokens);
    for cmd in app.wants(&layout) {
        if let Cmd::Caption { key, px, .. } = cmd {
            let picture = glint_ui::scene::Picture {
                key: 7,
                width: 4 * px,
                height: px,
                bgra: std::sync::Arc::from(vec![255u8; (16 * px * px) as usize]),
            };
            step(
                app,
                tokens,
                Msg::Captioned {
                    key,
                    px,
                    picture: Some(picture),
                },
                now,
            );
        }
    }
}

#[test]
fn words_typed_are_kept_when_their_popover_closes_by_scrolling() {
    let (mut app, tokens) = app();
    app.studio.add(glint_core::scene::Source::text("Text"));
    serve_captions(&mut app, &tokens, at(1));
    let letters = Layout::new(&app, SIZE, &tokens)
        .studio
        .letters
        .expect("letters");
    click(&mut app, &tokens, letters.center(), at(2));
    step(&mut app, &tokens, Msg::Text("GG".into()), at(3));
    let cmds = step(&mut app, &tokens, Msg::Scroll(1.0), at(4));
    assert_eq!(app.popover, None);
    assert_eq!(app.words, None);
    let sent = profile_sent(&cmds).expect("kept");
    assert_eq!(sent.sources().last().unwrap().text.words, "GG");
}

fn block(w: u32, h: u32) -> glint_ui::scene::Picture {
    glint_ui::scene::Picture {
        key: u64::from(w) << 16 | u64::from(h),
        width: w,
        height: h,
        bgra: std::sync::Arc::from(vec![255u8; (w * h * 4) as usize]),
    }
}

fn loads(cmds: &[Cmd]) -> Vec<String> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::LoadImage(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_slideshow_is_picked_listed_and_shows_only_what_it_needs_on_its_pace() {
    use glint_app::app::Popover;
    let (mut app, tokens) = app();
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(1));
    let adds = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds")
        .adds;
    let offered = adds
        .iter()
        .find(|(k, _)| *k == Kind::Slideshow)
        .expect("offered");
    let cmds = click(&mut app, &tokens, offered.1.center(), at(2));
    assert!(cmds.contains(&Cmd::PickSlides));
    let cmds = step(
        &mut app,
        &tokens,
        Msg::SlidesPicked(Some("Trip".into())),
        at(3),
    );
    let sent = profile_sent(&cmds).expect("sent");
    let index = sent.sources().len() - 1;
    assert_eq!(
        (
            sent.sources()[index].kind,
            sent.sources()[index].path.as_str()
        ),
        (Kind::Slideshow, "Trip")
    );
    // Its folder is listed once.
    assert!(cmds.contains(&Cmd::ListSlides("Trip".into())));
    let again = step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(4));
    assert!(!again.iter().any(|c| matches!(c, Cmd::ListSlides(_))));

    // Listed: the first two are asked for, the third not yet. The show starts.
    let files: Vec<String> = ["Trip/a.png", "Trip/b.png", "Trip/c.png"]
        .map(String::from)
        .to_vec();
    let start = 1000;
    let cmds = step(
        &mut app,
        &tokens,
        Msg::Slides {
            folder: "Trip".into(),
            files: files.clone(),
        },
        at(start),
    );
    assert_eq!(loads(&cmds), [files[0].clone(), files[1].clone()]);
    assert!(
        app.studio.layers().iter().all(|l| l.index != index),
        "no shape yet"
    );
    step(
        &mut app,
        &tokens,
        Msg::Image(files[0].clone(), Some(block(40, 20))),
        at(start),
    );
    step(
        &mut app,
        &tokens,
        Msg::Image(files[1].clone(), Some(block(10, 10))),
        at(start),
    );
    let layers = app.studio.layers();
    let layer = layers.iter().find(|l| l.index == index).expect("shaped");
    assert!(
        (layer.dest.w / layer.dest.h - 2.0).abs() < 0.01,
        "the first's shape"
    );

    // It holds, then fades: the shell is woken when it starts, and draws it through.
    assert_eq!(
        app.slides_due(at(start + 1000)),
        Some(Duration::from_millis(3400))
    );
    assert!(!app.animating(&tokens, at(start + 1000)));
    assert!(app.animating(&tokens, at(start + 4700)));
    // Away, nothing is drawn for it.
    app.focused = false;
    assert!(!app.animating(&tokens, at(start + 4700)));
    assert_eq!(app.slides_due(at(start + 1000)), None);
    app.focused = true;
    let view = app
        .slide_view(&app.studio.profile.sources()[index], at(start + 4700))
        .unwrap();
    assert_eq!(
        (view.shown.unwrap().width, view.next.unwrap().width),
        (40, 10)
    );
    // Mid-fade the leaving slide lies on the next and mixes with it as light; at
    // rest it lies on the page.
    let slides = |app: &App, ms: u64| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        let scene =
            glint_app::view::view(app, &layout, at(ms), &tokens, Theme::Dark, 1.0, &mut fonts);
        scene
            .backdrop
            .iter()
            .filter_map(|i| match i {
                Item::Image { id, on_picture, .. } if id.ends_with("slide") => {
                    Some((*id, *on_picture))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        slides(&app, start + 4700),
        [("next slide", false), ("slide", true)]
    );
    assert_eq!(slides(&app, start + 1000), [("slide", false)]);
    // On to the second: the third is asked for, the first let go.
    let cmds = app.frame(at(start + 5000), &tokens);
    assert_eq!(loads(&cmds), [files[2].clone()]);
    assert!(!app.images.contains_key(&files[0]));
    // One that cannot be read leaves the show.
    step(
        &mut app,
        &tokens,
        Msg::Image(files[2].clone(), None),
        at(start + 5001),
    );
    let view = app
        .slide_view(&app.studio.profile.sources()[index], at(start + 9700))
        .unwrap();
    assert_eq!(view.shown.unwrap().width, 10, "b, then a again: c is gone");

    // Its pace and order, from the lens.
    app.studio.selected = Some(index);
    let lens = Layout::new(&app, SIZE, &tokens).studio;
    assert_eq!(lens.letters, None);
    let button = lens.slides.expect("a slideshow's lens has its pace");
    click(&mut app, &tokens, button.center(), at(start + 6000));
    assert_eq!(app.popover, Some(Popover::Slides));
    let pop = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("open");
    let slow = pop
        .paces
        .iter()
        .find(|(ms, _)| *ms == 10_000)
        .expect("10 s");
    let cmds = click(&mut app, &tokens, slow.1.center(), at(start + 6100));
    assert_eq!(
        profile_sent(&cmds).expect("sent").sources()[index]
            .slides
            .every_ms,
        10_000
    );
    let cmds = click(
        &mut app,
        &tokens,
        pop.shuffle.unwrap().center(),
        at(start + 6200),
    );
    assert!(
        profile_sent(&cmds).expect("sent").sources()[index]
            .slides
            .shuffle
    );

    // Removed: its pictures and its list go with it.
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Escape, Mods::default()),
        at(start + 6900),
    );
    assert_eq!(app.popover, None);
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Delete, Mods::default()),
        at(start + 7000),
    );
    assert!(
        app.studio
            .profile
            .sources()
            .iter()
            .all(|s| s.kind != Kind::Slideshow)
    );
    app.frame(at(start + 7100), &tokens);
    assert!(app.images.is_empty());
    assert_eq!(app.slides_due(at(start + 7100)), None);
}

#[test]
fn a_video_is_picked_placed_in_its_usual_shape_then_its_own() {
    let (mut app, tokens) = app();
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(1));
    let adds = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds")
        .adds;
    let offered = adds
        .iter()
        .find(|(k, _)| *k == Kind::Video)
        .expect("offered");
    let cmds = click(&mut app, &tokens, offered.1.center(), at(2));
    assert!(cmds.contains(&Cmd::PickVideo));
    assert_eq!(app.popover, None);
    let picked = Msg::VideoPicked(Some("C:/Videos/Intro.mp4".into()));
    let sent = profile_sent(&step(&mut app, &tokens, picked, at(3))).expect("sent");
    let index = sent.sources().len() - 1;
    assert_eq!(sent.sources()[index].kind, Kind::Video);
    // Before its first frame: 16:9, with its glyph.
    let layers = app.studio.layers();
    let layer = layers.iter().find(|l| l.index == index).expect("placed");
    assert!((layer.dest.w / layer.dest.h - 16.0 / 9.0).abs() < 0.01);
    // Its frames come as a capture's do, and its shape with them.
    let preview = glint_core::ipc::Preview {
        captures: vec![(
            "video:C:/Videos/Intro.mp4".into(),
            glint_core::ipc::Image {
                width: 4,
                height: 4,
                bgra: vec![9; 64],
            },
        )],
        ..glint_core::ipc::Preview::default()
    };
    step(&mut app, &tokens, Msg::Preview(Box::new(preview)), at(4));
    let layers = app.studio.layers();
    let layer = layers.iter().find(|l| l.index == index).expect("placed");
    assert!(
        (layer.dest.w - layer.dest.h).abs() < 0.5,
        "square, as its frames are"
    );
}

#[test]
fn a_device_is_added_from_its_list_and_shows_the_webcam_when_the_webcam_records_it() {
    let (mut app, tokens) = app();
    let mut status = app.status.clone().expect("status");
    status.devices = vec!["Cam Link 4K".into(), "USB Camera".into()];
    step(
        &mut app,
        &tokens,
        Msg::Status(Box::new(status.clone())),
        at(1),
    );
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(2));
    let adds = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds")
        .adds;
    let device_add = adds
        .iter()
        .find(|(k, _)| *k == Kind::Device)
        .expect("offered");
    // Device opens the devices' list in its place.
    assert_eq!(
        click(&mut app, &tokens, device_add.1.center(), at(3)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert_eq!(app.popover, Some(glint_app::app::Popover::Devices));
    let rows = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("devices")
        .devices;
    assert_eq!(rows.len(), 2);
    let cmds = click(&mut app, &tokens, rows[1].1.center(), at(4));
    let sent = profile_sent(&cmds).expect("sent");
    assert_eq!(app.popover, None);
    let index = sent.sources().len() - 1;
    assert_eq!(
        (
            sent.sources()[index].kind,
            sent.sources()[index].target.as_str()
        ),
        (Kind::Device, "USB Camera")
    );
    // Listed once.
    assert_eq!(app.studio.addable_devices(), ["Cam Link 4K"]);
    let kind_of = |app: &glint_app::app::App| {
        let layers = app.studio.layers();
        layers
            .iter()
            .find(|l| l.index == index)
            .expect("placed")
            .kind
    };
    // Before its first frame: 16:9, captured beside the game.
    assert_eq!(kind_of(&app), Kind::Device);
    // The webcam records that camera: the source shows the webcam, as the service
    // draws it, and the profile still names the device.
    status.webcam = Some(glint_core::ipc::WebcamStatus {
        device: "USB Camera".into(),
        backend: String::new(),
        width: 1280,
        height: 720,
        fps: 30,
        live: true,
        buffered_ms: 0,
    });
    step(
        &mut app,
        &tokens,
        Msg::Status(Box::new(status.clone())),
        at(5),
    );
    assert_eq!(kind_of(&app), Kind::Webcam);
    assert_eq!(app.studio.profile.sources()[index].kind, Kind::Device);
    // It stops: the device again.
    status.webcam = None;
    step(&mut app, &tokens, Msg::Status(Box::new(status)), at(6));
    assert_eq!(kind_of(&app), Kind::Device);
}

#[test]
fn an_app_with_sound_open_is_recorded_on_a_track_of_its_own_from_studio_or_system() {
    let (mut app, tokens) = app();
    let named = |exe: &str, name: &str| glint_core::ipc::AppWindow {
        exe: exe.into(),
        name: name.into(),
    };
    app.config.audio.apps.push(glint_core::config::AppTrack {
        exe: "spotify.exe".into(),
        ..glint_core::config::AppTrack::default()
    });
    let mut status = app.status.clone().expect("status");
    // The game's own sound is the game's track; a listed app is listed once.
    status.sounding = vec![
        named("Discord.exe", "Discord"),
        named("RobloxPlayerBeta.exe", "Roblox"),
        named("Spotify.exe", "Spotify"),
        named("firefox.exe", "Firefox"),
    ];
    step(&mut app, &tokens, Msg::Status(Box::new(status)), at(1));
    let left: Vec<&str> = app
        .addable_sounds()
        .iter()
        .map(|a| a.exe.as_str())
        .collect();
    assert_eq!(left, ["Discord.exe", "firefox.exe"]);
    // Studio: Add ends with Sound, which opens the apps by name.
    let plus = Layout::new(&app, SIZE, &tokens).studio.plus.expect("plus");
    click(&mut app, &tokens, plus.center(), at(2));
    let pop = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("adds");
    let sound = pop.sound.expect("offered");
    assert!(
        pop.adds.iter().all(|(_, r)| r.y < sound.y),
        "it ends the list"
    );
    assert_eq!(
        click(&mut app, &tokens, sound.center(), at(3)),
        [Cmd::Cue(cue::SELECT)]
    );
    assert_eq!(app.popover, Some(glint_app::app::Popover::Sounds));
    let rows = Layout::new(&app, SIZE, &tokens)
        .studio
        .popover
        .expect("apps")
        .sounds;
    assert_eq!(rows.len(), 2);
    let cmds = click(&mut app, &tokens, rows[0].1.center(), at(4));
    assert!(cmds.contains(&Cmd::Cue(cue::CONFIRM)));
    assert_eq!(app.popover, None);
    // In the mix on track 1, and on a track of its own: the game has 2, the mic 3.
    match sections(&cmds).as_slice() {
        [Section::Audio(a)] => {
            let discord = a.apps.last().expect("listed");
            assert_eq!(discord.exe, "Discord.exe");
            assert_eq!(discord.tracks, [1, 4]);
        }
        other => panic!("{other:?}"),
    }
    let strips = app.strips();
    assert!(
        strips
            .iter()
            .any(|(s, _)| *s == glint_core::mixer::Source::App("discord.exe".into()))
    );
    // Its strip carries its product name, not its file.
    assert_eq!(
        glint_app::system_view::track_name(&app, 3).1,
        "Discord",
        "named as the service names it"
    );
    assert_eq!(glint_app::system_view::track_name(&app, 2).1, "Spotify");
    // System's Audio page offers what is left, faint, each a plus away; browsing
    // stays for a program not running.
    app.tab = Tab::System;
    let add = place(&mut app, &tokens, Target::AddSound(0));
    let cmds = click(&mut app, &tokens, add, at(5));
    assert!(
        matches!(sections(&cmds).as_slice(), [Section::Audio(a)] if a.apps.last().expect("listed").exe == "firefox.exe")
    );
    assert!(app.addable_sounds().is_empty());
    let browse = place(&mut app, &tokens, Target::AddApp);
    assert_eq!(
        click(&mut app, &tokens, browse, at(6)),
        [Cmd::PickExe(Pick::AppTrack)]
    );
}

#[test]
fn a_selected_piece_plays_faster_or_slower_its_pitch_kept_or_not() {
    use glint_core::edits::{EditList, Piece};
    let piece = |from: u64, to: u64| Piece {
        gap_us: 0,
        from_us: from * 1_000_000,
        to_us: to * 1_000_000,
        ..Default::default()
    };
    let mut edits = EditList::new("x", 10_000_000, 2);
    edits.pieces = vec![piece(0, 2), piece(2, 6), piece(6, 10)];
    let (mut app, tokens, _) = editing(Some(edits));
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    let player = |app: &App| {
        Layout::new(app, SIZE, &tokens)
            .clips
            .player
            .expect("player")
    };
    assert!(
        player(&app).piece.is_none(),
        "nothing selected, nothing to set"
    );
    // Select the middle piece, at its third second.
    let film = player(&app).film;
    let x = app.editor.as_ref().expect("editor").x_of(5_000_000, film);
    click(&mut app, &tokens, (x, film.y + film.h / 2.0), at(10));
    let spot = player(&app).piece.expect("its speed, at the film's head");
    // Faster: one undo step, saved; it takes less of the timeline, the clip is
    // shorter, and the moment under the playhead stays under it.
    let cmds = click(&mut app, &tokens, spot.faster.center(), at(20));
    let got = saved(&cmds);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].pieces[1].speed_pct, 125);
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(
        app.playback.transport.duration,
        Duration::from_micros(9_200_000)
    );
    let e = app.editor.as_ref().expect("editor");
    let t = e
        .grid
        .snap(app.playback.transport.position(at(20)).as_micros() as u64);
    assert!(matches!(
        e.edits().at(t),
        glint_core::edits::Spot::Piece { index: 1, source_us } if source_us.abs_diff(5_000_000) < 40_000
    ));
    // Alt+Up and Alt+Down step it; at the slowest, the failed cue.
    let cmds = key(&mut app, &tokens, Key::Up, alt, at(30));
    assert_eq!(saved(&cmds)[0].pieces[1].speed_pct, 150);
    for n in 0..5 {
        key(&mut app, &tokens, Key::Down, alt, at(40 + n));
    }
    assert_eq!(
        app.editor.as_ref().expect("editor").edits().pieces[1].speed_pct,
        25
    );
    assert_eq!(
        key(&mut app, &tokens, Key::Down, alt, at(50)),
        [Cmd::Cue(cue::FAILED)]
    );
    // At the slowest, slower is disabled: faded, and no wash under the hand.
    // Faster still washes.
    let spot = player(&app).piece.expect("still selected");
    let washed = |app: &mut App, r: Rect, ms: u64| {
        let (x, y) = r.center();
        step(app, &tokens, Msg::Pointer(x, y), at(ms));
        rects(app, &tokens, at(ms + 500), "chip hover")
            .iter()
            .any(|w| (w.center().0 - x).abs() < 1.0 && (w.center().1 - y).abs() < 1.0)
    };
    assert!(!washed(&mut app, spot.slower, 52));
    assert!(washed(&mut app, spot.faster, 54));
    // Playing in it, the player hears its speed with the pitch kept: no tape.
    app.playback.transport.seek(Duration::from_secs(4), at(60));
    let cmds = key(&mut app, &tokens, Key::Space, Mods::default(), at(60));
    assert!(players(&cmds).iter().any(|p| matches!(
        p,
        glint_app::app::Playing::Sync { playing: true, speed, tape, .. } if *speed == 0.25 && *tape == 1.0
    )));
    key(&mut app, &tokens, Key::Space, Mods::default(), at(61));
    // Pitch off: the speed is all tape.
    let spot = player(&app).piece.expect("still selected");
    let cmds = click(&mut app, &tokens, spot.pitch.center(), at(70));
    assert!(!saved(&cmds)[0].pieces[1].keep_pitch);
    assert!(players(&cmds).iter().any(|p| matches!(
        p,
        glint_app::app::Playing::Sync { speed, tape, .. } if *speed == 0.25 && *tape == 0.25
    )));
    // Its speed, pressed: recorded speed again; pressed again, nothing.
    let cmds = click(&mut app, &tokens, spot.speed.center(), at(80));
    assert_eq!(saved(&cmds)[0].pieces[1].speed_pct, 100);
    assert!(click(&mut app, &tokens, spot.speed.center(), at(90)).is_empty());
}

#[test]
fn a_knob_on_a_cut_sets_a_dissolve_or_a_dip_and_its_length() {
    use glint_app::editor::Knob;
    use glint_core::edits::{Blend, EditList, Piece, Transition};
    let piece = |from: u64, to: u64| Piece {
        gap_us: 0,
        from_us: from * 1_000_000,
        to_us: to * 1_000_000,
        ..Default::default()
    };
    let mut edits = EditList::new("x", 10_000_000, 2);
    edits.pieces = vec![piece(0, 2), piece(2, 6), piece(6, 10)];
    let (mut app, tokens, _) = editing(Some(edits));
    let player = |app: &App| {
        Layout::new(app, SIZE, &tokens)
            .clips
            .player
            .expect("player")
    };
    // A knob on each cut, and one at each end beside black.
    let knobs: Vec<Knob> = player(&app).knobs.iter().map(|(k, _)| *k).collect();
    let k = |piece: usize, out: bool| Knob { piece, out };
    assert_eq!(knobs, [k(0, false), k(1, false), k(2, false), k(2, true)]);
    let spot = |app: &App, knob: Knob| {
        player(app)
            .knobs
            .iter()
            .find(|(k, _)| *k == knob)
            .map(|(_, r)| r.center())
            .expect("its knob")
    };
    // The first cut's menu: three blends, the cut chosen.
    let here = spot(&app, k(1, false));
    let cmds = click(&mut app, &tokens, here, at(10));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    let menu = player(&app).transition.expect("its menu");
    let blends: Vec<Blend> = menu.blends.iter().map(|(b, _)| *b).collect();
    assert_eq!(blends, [Blend::Cut, Blend::Dissolve, Blend::Dip]);
    // Dissolve: saved, one undo step, the menu closes.
    let at_dissolve = menu.blends[1].1.center();
    let got = saved(&click(&mut app, &tokens, at_dissolve, at(20)));
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].pieces[1].into,
        Transition {
            blend: Blend::Dissolve,
            us: 500_000
        }
    );
    assert!(player(&app).transition.is_none());
    // Open again: a step longer, and the menu stays.
    let here = spot(&app, k(1, false));
    click(&mut app, &tokens, here, at(30));
    let menu = player(&app).transition.expect("open again");
    let got = saved(&click(&mut app, &tokens, menu.longer.center(), at(40)));
    assert_eq!(got[0].pieces[1].into.us, 1_000_000);
    assert!(player(&app).transition.is_some());
    // A press elsewhere closes it and does nothing else.
    let film = player(&app).film;
    let away = click(&mut app, &tokens, (film.x + 5.0, film.y + 5.0), at(50));
    assert!(saved(&away).is_empty());
    assert!(player(&app).transition.is_none());
    // Beside black, two blends: the end's dip, stepped from a cut.
    let here = spot(&app, k(2, true));
    click(&mut app, &tokens, here, at(60));
    let menu = player(&app).transition.expect("the end's menu");
    assert_eq!(menu.blends.len(), 2);
    let got = saved(&click(&mut app, &tokens, menu.shorter.center(), at(70)));
    assert_eq!(
        got[0].pieces[2].out,
        Transition {
            blend: Blend::Dip,
            us: 250_000
        }
    );
    key(&mut app, &tokens, Key::Escape, Mods::default(), at(80));
    assert!(player(&app).transition.is_none());
    // Ctrl+D: a dissolve on the cut nearest the playhead (6 s), then a cut again.
    app.playback
        .transport
        .seek(Duration::from_millis(5_800), at(90));
    let got = saved(&key(&mut app, &tokens, Key::Letter('D'), ctrl(), at(90)));
    assert_eq!(got[0].pieces[2].into.blend, Blend::Dissolve);
    let got = saved(&key(&mut app, &tokens, Key::Letter('D'), ctrl(), at(100)));
    assert_eq!(got[0].pieces[2].into.blend, Blend::Cut);
}

#[test]
fn a_dissolve_plays_the_crossing_piece_on_a_second_decoder_and_fades_both() {
    use glint_app::app::Playing;
    use glint_core::edits::{Blend, EditList, Piece, Transition};
    let piece = |from: u64, to: u64| Piece {
        gap_us: 0,
        from_us: from * 1_000_000,
        to_us: to * 1_000_000,
        ..Default::default()
    };
    let mut edits = EditList::new("x", 10_000_000, 2);
    // 0-2 s, then 5-9 s, dissolving over a second.
    edits.pieces = vec![piece(0, 2), piece(5, 9)];
    edits.set_into(
        1,
        Transition {
            blend: Blend::Dissolve,
            us: 1_000_000,
        },
    );
    let (mut app, tokens, _) = editing(Some(edits));
    let ms = |n: u64| Timestamp::from_nanos(n * 1_000_000);
    app.playback
        .transport
        .seek(Duration::from_millis(500), ms(0));
    key(&mut app, &tokens, Key::Space, Mods::default(), ms(0));
    let mut orders = Vec::new();
    let mut fades = Vec::new();
    // Play through the dissolve (1.5 s to 2.5 s) and past it.
    for n in (0..=2_500).step_by(50) {
        for p in players(&app.frame(ms(n), &tokens)) {
            match p {
                Playing::Other { .. } | Playing::OtherOff | Playing::Swap => {
                    orders.push((n, p));
                }
                Playing::Fade { this, other } => fades.push((n, this, other)),
                _ => {}
            }
        }
    }
    // A second before it (the playhead at 0.5 s), the second decoder waits
    // where the next piece leads in (4.5 s); at 1.5 s it plays from there; at
    // the cut the decoders trade places, each running on; after it, the second
    // stops. Nothing seeks.
    let want = |position: u64, playing: bool| Playing::Other {
        position: Duration::from_millis(position),
        playing,
        speed: 1.0,
        tape: 1.0,
    };
    assert_eq!(
        orders,
        [
            (0, want(4_500, false)),
            (1_000, want(4_500, true)),
            (1_500, Playing::Swap),
            (2_000, Playing::OtherOff)
        ]
    );
    // The sounds cross: halfway at the cut, the first gone by its end.
    let at_cut = fades
        .iter()
        .find(|f| f.0 == 1_500)
        .expect("a fade at the cut");
    assert!((at_cut.1 - at_cut.2).abs() < 0.01, "{at_cut:?}");
    assert_eq!(fades.last().map(|f| (f.1, f.2)), Some((1.0, 0.0)));
    // The picture at the cut: both, half each.
    let look = app.editor.as_ref().expect("editor").edits().look(2_000_000);
    assert!((look.with.expect("crossing").weight - 0.5).abs() < 1e-6);
}

/// Ctrl+T starts a title at the playhead, typed there and kept as one
/// step; it shows over the picture and on the titles' lane; it is moved about
/// the picture, sized, carried and stretched along the timeline, typed again and
/// taken out. Typing holds the editor's keys.
#[test]
fn a_title_is_typed_at_the_playhead_then_placed_sized_carried_and_taken_out() {
    use glint_core::edits::{TITLE_SIZES, TITLE_Y};
    let (mut app, tokens, _) = editing(None);
    let none = Mods::default();
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    let player = |app: &App| {
        Layout::new(app, SIZE, &tokens)
            .clips
            .player
            .expect("player")
    };
    app.frame(at(5), &tokens);
    // Escape drops a new title: nothing is made.
    key(&mut app, &tokens, Key::Letter('T'), ctrl(), at(6));
    step(&mut app, &tokens, Msg::Text("x".into()), at(6));
    assert!(saved(&key(&mut app, &tokens, Key::Escape, none, at(7))).is_empty());
    assert!(app.editor.as_ref().expect("editor").drafting.is_none());
    // Ctrl+T, then words: the editor's keys and the transport wait.
    let cmds = key(&mut app, &tokens, Key::Letter('T'), ctrl(), at(10));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert!(saved(&cmds).is_empty());
    assert!(saved(&key(&mut app, &tokens, Key::Letter('C'), none, at(11))).is_empty());
    key(&mut app, &tokens, Key::Space, none, at(11));
    assert!(!app.playback.transport.playing);
    step(&mut app, &tokens, Msg::Text("GG".into()), at(11));
    key(&mut app, &tokens, Key::Enter, shift, at(12));
    step(&mut app, &tokens, Msg::Text("wp!".into()), at(12));
    key(&mut app, &tokens, Key::Backspace, none, at(12));
    let got = saved(&key(&mut app, &tokens, Key::Enter, none, at(13)));
    assert_eq!(got.len(), 1, "one step");
    let title = got[0].titles[0].clone();
    assert_eq!(title.words, "GG\nwp");
    assert_eq!((title.from_us, title.to_us), (3_000_000, 6_000_000));
    assert_eq!(title.y, TITLE_Y);
    assert_eq!(app.editor.as_ref().expect("editor").title, Some(0));
    // Drawn, its words sit in the lower third, centred; its stretch is on the
    // lane over the filmstrip.
    serve_captions(&mut app, &tokens, at(14));
    let p = player(&app);
    assert_eq!(p.title_bars.len(), 1);
    assert!(p.title_bars[0].1.y < p.film.y);
    let words = p.title_boxes.first().expect("shown at the playhead").1;
    let (cx, cy) = words.center();
    assert!((cx - (p.picture.x + p.picture.w / 2.0)).abs() < 1.0);
    assert!(cy > p.picture.y + p.picture.h * 0.7);
    // Moved up a quarter of the picture: one step, saved when let go; its
    // middle stays on the frame's.
    let up = p.picture.h * 0.25;
    step(&mut app, &tokens, Msg::Pointer(cx + 2.0, cy), at(20));
    step(&mut app, &tokens, Msg::Press, at(20));
    step(
        &mut app,
        &tokens,
        Msg::Pointer(cx + 2.0, cy - up / 2.0),
        at(21),
    );
    step(&mut app, &tokens, Msg::Pointer(cx + 2.0, cy - up), at(22));
    let got = saved(&step(&mut app, &tokens, Msg::Release, at(23)));
    assert_eq!(got.len(), 1);
    assert!((got[0].titles[0].y - (TITLE_Y - 0.25)).abs() < 0.01);
    assert_eq!(got[0].titles[0].x, 0.5);
    // Bigger from its head, smaller with Alt+Down; at the end, the failed cue.
    let p = player(&app);
    let (_, bigger) = p.title_size.expect("its size at the lane's head");
    let got = saved(&click(&mut app, &tokens, bigger.center(), at(30)));
    assert_eq!(got[0].titles[0].size, TITLE_SIZES[2]);
    let got = saved(&key(&mut app, &tokens, Key::Down, alt, at(31)));
    assert_eq!(got[0].titles[0].size, TITLE_SIZES[1]);
    key(&mut app, &tokens, Key::Down, alt, at(32));
    let cmds = key(&mut app, &tokens, Key::Down, alt, at(33));
    assert!(cmds.contains(&Cmd::Cue(cue::FAILED)));
    // Its words pressed again where they are: typed, the first key replacing them.
    serve_captions(&mut app, &tokens, at(34));
    let words = player(&app).title_boxes[0].1;
    click(&mut app, &tokens, words.center(), at(35));
    assert!(app.editor.as_ref().expect("editor").drafting.is_some());
    step(&mut app, &tokens, Msg::Text("Ace".into()), at(36));
    let got = saved(&key(&mut app, &tokens, Key::Enter, none, at(37)));
    assert_eq!(got[0].titles[0].words, "Ace");
    // Carried a second later along the timeline, then its end a second on.
    let x_of = |app: &App, t: u64| {
        let e = app.editor.as_ref().expect("editor");
        e.x_of(t, player(app).film)
    };
    let y = player(&app).title_bars[0].1.center().1;
    let drag = |app: &mut App, from: u64, to: u64, now: u64| {
        let (x0, x1) = (x_of(app, from), x_of(app, to));
        step(app, &tokens, Msg::Pointer(x0, y), at(now));
        step(app, &tokens, Msg::Press, at(now));
        step(app, &tokens, Msg::Pointer(x1, y), at(now + 1));
        saved(&step(app, &tokens, Msg::Release, at(now + 2)))
    };
    let got = drag(&mut app, 4_500_000, 5_500_000, 40);
    let t = &got[0].titles[0];
    assert_eq!((t.from_us, t.to_us), (4_000_000, 7_000_000));
    // Just inside its end, which is in reach.
    let got = drag(&mut app, 6_960_000, 8_000_000, 50);
    let t = &got[0].titles[0];
    assert_eq!((t.from_us, t.to_us), (4_000_000, 8_000_000));
    // Delete takes it out.
    let got = saved(&key(&mut app, &tokens, Key::Delete, none, at(60)));
    assert!(got[0].titles.is_empty());
    assert_eq!(app.editor.as_ref().expect("editor").title, None);
}

// ---- Right-click menus ----------------------------------------------------------

/// A right-click at `p`: the pointer there, and the secondary button up.
fn right_click(app: &mut App, tokens: &Tokens, p: (f64, f64), now: Timestamp) -> Vec<Cmd> {
    step(app, tokens, Msg::Pointer(p.0, p.1), now);
    step(app, tokens, Msg::Context, now)
}

/// The open menu's entries, by name.
fn entries(app: &App) -> Vec<&'static str> {
    app.context
        .as_ref()
        .map(|c| c.entries.iter().map(|e| e.label).collect())
        .unwrap_or_default()
}

/// Where the open menu's entry named `label` is.
fn entry_at(app: &App, tokens: &Tokens, label: &str) -> (f64, f64) {
    let layout = Layout::new(app, SIZE, tokens);
    let i = entries(app)
        .iter()
        .position(|l| *l == label)
        .unwrap_or_else(|| panic!("{label} in {:?}", entries(app)));
    layout.context.expect("placed").items[i].center()
}

#[test]
fn a_card_s_menu_opens_at_the_hand_and_each_entry_does_what_it_names() {
    use glint_ui::strings as s;
    let (mut app, tokens) = with_library();
    let layout = Layout::new(&app, SIZE, &tokens);
    let card = layout.clips.spot(0).expect("shown").rect;
    let (cx, cy) = card.center();
    // On nothing that has a menu, none opens, nothing sounds, and what is being
    // typed is left as it was.
    app.clips.selected = Some(app.clips.index.entries[0].id.clone());
    app.clips.type_in(glint_app::clips::Field::Title);
    step(&mut app, &tokens, Msg::Text("Ace".into()), at(0));
    let typing = (app.clips.field.clone(), app.clips.draft.clone());
    assert!(right_click(&mut app, &tokens, (1.0, SIZE.1 - 1.0), at(1)).is_empty());
    assert!(app.context.is_none());
    assert_eq!((app.clips.field.clone(), app.clips.draft.clone()), typing);
    assert!(typing.0.is_some(), "it was being typed");
    press_key(&mut app, &tokens, Key::Escape, Mods::default(), 1);
    assert!(app.clips.field.is_none());
    // On a card: its menu at the hand, with the select cue, the card chosen.
    let cmds = right_click(&mut app, &tokens, (cx, cy), at(2));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(
        entries(&app),
        [
            s::OPEN,
            s::STAR,
            s::RENAME,
            s::SHARE,
            s::COPY,
            s::REVEAL,
            s::DELETE
        ]
    );
    let id = app.clips.index.entries[0].id.clone();
    assert_eq!(app.clips.selected.as_deref(), Some(id.as_str()));
    let menu = Layout::new(&app, SIZE, &tokens)
        .context
        .expect("placed")
        .rect;
    assert_eq!((menu.x, menu.y), (cx, cy), "its corner at the hand");
    // Drawn over everything: its glass, and each entry with its name.
    assert_eq!(rects(&app, &tokens, at(3), "context").len(), 1);
    let named = words(&app, &tokens, at(3));
    assert_eq!(
        named
            .iter()
            .filter(|(id, _)| *id == "context entry")
            .count(),
        7
    );
    // Star: as the card's own star, and the menu closes.
    let star = entry_at(&app, &tokens, s::STAR);
    let cmds = click(&mut app, &tokens, star, at(4));
    assert!(app.clips.index.entries[0].favorite);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Ask(Request::EditClip { .. })))
    );
    assert!(app.context.is_none());
    // Starred, the next menu checks its star.
    right_click(&mut app, &tokens, (cx, cy), at(5));
    assert!(app.context.as_ref().expect("open").entries[1].on);
    // Copy puts the clip's own file on the clipboard.
    let copy = entry_at(&app, &tokens, s::COPY);
    let cmds = click(&mut app, &tokens, copy, at(6));
    let file = id.rsplit('/').next().expect("a file name");
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::CopyFile(p) if p.ends_with(file))),
        "{cmds:?}"
    );
    // A press away closes it and does nothing else; so do Escape and a scroll.
    right_click(&mut app, &tokens, (cx, cy), at(7));
    let away = click(&mut app, &tokens, (1.0, SIZE.1 - 1.0), at(8));
    assert!(app.context.is_none() && away.is_empty(), "{away:?}");
    right_click(&mut app, &tokens, (cx, cy), at(9));
    press_key(&mut app, &tokens, Key::Escape, Mods::default(), 10);
    assert!(app.context.is_none());
    right_click(&mut app, &tokens, (cx, cy), at(11));
    step(&mut app, &tokens, Msg::Scroll(10.0), at(12));
    assert!(app.context.is_none());
    assert!(app.clips.opened.is_none(), "nothing was opened on the way");
}

#[test]
fn the_menu_key_opens_the_selection_s_menu_and_the_keys_walk_it() {
    use glint_ui::strings as s;
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    let shift = Mods {
        shift: true,
        ..none
    };
    // Nothing selected: nothing opens.
    press_key(&mut app, &tokens, Key::F(10), shift, 1);
    assert!(app.context.is_none());
    press_key(&mut app, &tokens, Key::Right, none, 2);
    let selected = app.clips.selected.clone().expect("a card");
    press_key(&mut app, &tokens, Key::F(10), shift, 3);
    let menu = app.context.as_ref().expect("open");
    assert_eq!(menu.lit, Some(0), "the keyboard on the first entry");
    assert_eq!(menu.entries[0].label, s::OPEN);
    // Other keys wait under it.
    press_key(&mut app, &tokens, Key::Delete, none, 4);
    assert!(app.context.is_some());
    assert!(app.clips.index.entries.iter().any(|e| e.id == selected));
    // Down to Star, Enter: starred, closed.
    press_key(&mut app, &tokens, Key::Down, none, 5);
    press_key(&mut app, &tokens, Key::Enter, none, 6);
    assert!(app.context.is_none());
    let entry = app.clips.entry(&selected).expect("kept");
    assert!(entry.favorite);
    // The menu key opens it too, and closes it again.
    press_key(&mut app, &tokens, Key::Menu, none, 7);
    assert!(app.context.is_some());
    press_key(&mut app, &tokens, Key::Menu, none, 8);
    assert!(app.context.is_none());
}

#[test]
fn a_source_s_menu_chooses_it_and_its_entries_act_on_it() {
    use glint_ui::strings as s;
    let (mut app, tokens) = app();
    let layout = Layout::new(&app, SIZE, &tokens);
    let index = app.studio.layers()[1].index;
    let (cx, cy) = layout.to_screen(app.studio.layers()[1].dest).center();
    right_click(&mut app, &tokens, (cx, cy), at(1));
    assert_eq!(app.studio.selected, Some(index), "chosen, as a press would");
    let names = entries(&app);
    for name in [s::HIDE, s::MIRROR, s::LOCK, s::REMOVE] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    let hide = entry_at(&app, &tokens, s::HIDE);
    let cmds = click(&mut app, &tokens, hide, at(2));
    assert!(!app.studio.profile.sources()[index].visible, "hidden");
    assert!(!cmds.is_empty(), "the profile is sent");
    // Hidden, its menu checks Hide; a second Hide shows it again.
    right_click(&mut app, &tokens, (cx, cy), at(3));
    assert!(app.context.as_ref().expect("open").entries[0].on);
    let hide = entry_at(&app, &tokens, s::HIDE);
    click(&mut app, &tokens, hide, at(4));
    assert!(app.studio.profile.sources()[index].visible);
    // The same menu from its row in the list.
    let row = Layout::new(&app, SIZE, &tokens)
        .studio
        .rows
        .iter()
        .find(|r| r.index == index)
        .expect("a row")
        .row;
    right_click(&mut app, &tokens, row.center(), at(5));
    assert_eq!(entries(&app), names);
}

#[test]
fn a_piece_s_menu_chooses_it_and_splits_and_takes_it() {
    use glint_ui::strings as s;
    let (mut app, tokens, _) = editing(None);
    let film = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("open")
        .film;
    let on_piece = (film.x + film.w * 0.75, film.y + film.h / 2.0);
    right_click(&mut app, &tokens, on_piece, at(10));
    assert_eq!(app.editor.as_ref().expect("editor").selection(), Some(0));
    assert_eq!(
        entries(&app),
        [s::SPLIT, s::FASTER, s::SLOWER, s::DELETE, s::RIPPLE],
        "the playhead (3 s) is on it, so it can be split"
    );
    // Split cuts at the playhead, as C does; the playhead stays where it was.
    let split = entry_at(&app, &tokens, s::SPLIT);
    let cut = saved(&click(&mut app, &tokens, split, at(11)));
    assert_eq!(cut.len(), 1);
    assert_eq!(cut[0].pieces.len(), 2);
    assert_eq!(cut[0].pieces[0].to_us, 3_000_000);
    // The second piece, away from the playhead: no Split; Ripple takes it.
    right_click(&mut app, &tokens, on_piece, at(12));
    assert_eq!(app.editor.as_ref().expect("editor").selection(), Some(1));
    assert!(!entries(&app).contains(&s::SPLIT));
    let ripple = entry_at(&app, &tokens, s::RIPPLE);
    let took = saved(&click(&mut app, &tokens, ripple, at(13)));
    assert_eq!(took.len(), 1);
    assert_eq!(took[0].pieces.len(), 1);
    // The picture's menu is the clip's.
    let picture = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("open")
        .picture;
    right_click(&mut app, &tokens, picture.center(), at(14));
    assert_eq!(
        entries(&app),
        [s::STAR, s::RENAME, s::COPY, s::REVEAL, s::DELETE]
    );
}

#[test]
fn a_clip_playing_pauses_where_it_is_when_its_tab_is_left() {
    use glint_app::app::Playing;
    let (mut app, tokens, _) = editing(None);
    let none = Mods::default();
    key(&mut app, &tokens, Key::Space, none, at(10));
    assert!(app.playback.transport.playing);
    let cmds = key(&mut app, &tokens, Key::Digit(1), ctrl(), at(1_010));
    assert_eq!(app.tab, Tab::Studio);
    assert!(!app.playback.transport.playing, "paused");
    let held = app.playback.transport.position(at(5_000));
    assert_eq!(
        held,
        app.playback.transport.position(at(1_010)),
        "where it was"
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Player(Playing::Sync { playing: false, .. }))),
        "{cmds:?}"
    );
    // Still open on coming back, paused.
    key(&mut app, &tokens, Key::Digit(2), ctrl(), at(1_100));
    assert!(app.clips.opened.is_some());
    assert!(!app.playback.transport.playing);
}

#[test]
fn by_default_the_island_opens_on_a_press_and_its_rim_lights_as_the_pointer_nears() {
    let (mut app, tokens) = app();
    assert_eq!(
        app.config.window.island,
        glint_core::config::IslandOpens::Click
    );
    let l = Layout::new(&app, SIZE, &tokens);
    let (x, y) = l.chrome.nav.center();
    let rim = |app: &App, now: Timestamp| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts)
            .items
            .into_iter()
            .find_map(|i| match i {
                // The Island's, not the canvas's edge.
                Item::Rim { id, strength, .. } if id != "canvas edge" => Some(strength),
                _ => None,
            })
            .expect("a rim")
    };
    // Far off, and before the pointer has come at all: no light.
    assert_eq!(rim(&app, at(0)), 0.0);
    step(&mut app, &tokens, Msg::Pointer(x, SIZE.1 - 10.0), at(0));
    ticks(&mut app, &tokens, 0, 400, 16);
    assert_eq!(rim(&app, at(400)), 0.0);
    // Nearer, more; on it, all of it. Resting there opens nothing.
    let reach = tokens.island.reach;
    let bottom = l.chrome.idle.y + l.chrome.idle.h;
    let mut last = 0.0;
    for (i, d) in [reach * 0.75, reach * 0.5, reach * 0.25, 0.0]
        .into_iter()
        .enumerate()
    {
        let t = 1_000 + 1_000 * i as u64;
        step(&mut app, &tokens, Msg::Pointer(x, bottom + d), at(t));
        ticks(&mut app, &tokens, t, t + 600, 16);
        let lit = rim(&app, at(t + 600));
        assert!(lit > last, "{lit} after {last} at {d} px");
        last = lit;
    }
    assert!((last - tokens.island.strength).abs() < 1e-9, "{last}");
    step(&mut app, &tokens, Msg::Pointer(x, y), at(5_000));
    ticks(&mut app, &tokens, 5_000, 7_000, 16);
    assert!(!app.island.open, "resting opens nothing");
    // A press does; the pointer leaving the window then fades the light, but open
    // it stays whole.
    click(&mut app, &tokens, (x, y), at(7_000));
    assert!(app.island.open);
    step(&mut app, &tokens, Msg::PointerLeft, at(7_100));
    ticks(&mut app, &tokens, 7_100, 8_000, 16);
    assert!((rim(&app, at(8_000)) - tokens.island.strength).abs() < 1e-9);
    press_key(&mut app, &tokens, Key::Escape, Mods::default(), 8_000);
    ticks(&mut app, &tokens, 8_000, 10_000, 16);
    assert_eq!(rim(&app, at(10_000)), 0.0);
    assert!(!app.animating(&tokens, at(10_000)));
}

#[test]
fn the_island_s_way_of_opening_is_a_setting_on_the_window_page() {
    use glint_core::config::{IslandOpens, Window};
    let (mut app, tokens) = system();
    let at_px = place(&mut app, &tokens, Target::IslandOpens(IslandOpens::Hover));
    let cmds = click(&mut app, &tokens, at_px, at(0));
    assert_eq!(app.config.window.island, IslandOpens::Hover);
    let window = Window {
        island: IslandOpens::Hover,
        ..app.config.window.clone()
    };
    assert_eq!(sections(&cmds), [Section::Window(window)]);
    // Hover now opens it.
    app.tab = Tab::Studio;
    let (x, y) = Layout::new(&app, SIZE, &tokens).chrome.nav.center();
    step(&mut app, &tokens, Msg::Pointer(x, y), at(100));
    ticks(&mut app, &tokens, 100, 1_000, 16);
    assert!(app.island.open);
}

// ---- Tooltips --------------------------------------------------------------------

/// Where `target` takes the pointer in `app`'s layout.
fn region(app: &App, tokens: &Tokens, target: Target) -> (f64, f64) {
    let layout = Layout::new(app, SIZE, tokens);
    let (w, h) = SIZE;
    let mut y = 0.0;
    while y < h {
        let mut x = 0.0;
        while x < w {
            if layout.hit(x, y).same(target) {
                let r = layout.region_at(x, y).expect("a region");
                return r.center();
            }
            x += 2.0;
        }
        y += 2.0;
    }
    panic!("{target:?} is not shown")
}

fn tips(app: &App, tokens: &Tokens, now: Timestamp) -> Vec<String> {
    words(app, tokens, now)
        .into_iter()
        .filter(|(id, _)| id.starts_with("tooltip"))
        .map(|(_, w)| w)
        .collect()
}

#[test]
fn an_icon_only_control_names_itself_and_its_key_after_a_beat() {
    let (mut app, tokens, _) = editing(None);
    let delay = tokens.beats(tokens.tooltip.delay_beats).as_millis() as u64;
    let razor = region(&app, &tokens, Target::Tool(glint_app::editor::Tool::Razor));
    step(&mut app, &tokens, Msg::Pointer(razor.0, razor.1), at(100));
    assert!(
        tips(&app, &tokens, at(100 + delay / 2)).is_empty(),
        "not yet"
    );
    assert!(
        app.animating(&tokens, at(100 + delay / 2)),
        "it wakes for it"
    );
    let shown = at(100 + delay + 500);
    assert_eq!(tips(&app, &tokens, shown), ["Split", "C"]);
    assert_eq!(rects(&app, &tokens, shown, "tooltip").len(), 1);
    // A press puts it away, and it stays away on the same control.
    step(&mut app, &tokens, Msg::Press, at(2_000));
    step(&mut app, &tokens, Msg::Release, at(2_000));
    assert!(tips(&app, &tokens, at(4_000)).is_empty());
    // The window's close: a name and no key. A control showing its name has none.
    let (mut app, tokens) = with_library();
    let close = Layout::new(&app, SIZE, &tokens).chrome.close.center();
    step(&mut app, &tokens, Msg::Pointer(close.0, close.1), at(0));
    assert_eq!(tips(&app, &tokens, at(2_000)), ["Close"]);
    let search = region(&app, &tokens, Target::Search);
    step(
        &mut app,
        &tokens,
        Msg::Pointer(search.0, search.1),
        at(2_100),
    );
    assert_eq!(
        tips(&app, &tokens, at(2_200)),
        ["Search", "Ctrl+K"],
        "at once after another"
    );
    // Left, it goes as it came, fading where it was, within the constant tier.
    step(&mut app, &tokens, Msg::PointerLeft, at(2_300));
    let (items, _) = drawn(&app, &tokens, at(2_330));
    let going = items.iter().find(|(id, _)| id == "tooltip").map(|i| i.1);
    assert!(going.is_some_and(|o| o > 0.0 && o < 1.0), "{going:?}");
    let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
    assert!(tips(&app, &tokens, at(2_300 + tier)).is_empty());
    assert!(!app.animating(&tokens, at(9_000)));
}

/// the keyboard come to rest on an icon-only control names it and its key
/// there after the same beat as the pointer, under the control, the pointer being
/// elsewhere; the next control's shows at once while warm; a control with a word of
/// its own shows none; and a key that moves nothing puts it away.
#[test]
fn the_keyboard_resting_on_an_icon_only_control_names_it_and_its_key() {
    use glint_app::editor::Tool;
    let (mut app, tokens, _) = editing(None);
    let none = Mods::default();
    let delay = tokens.beats(tokens.tooltip.delay_beats).as_millis() as u64;
    let mut n = 0;
    while app.focus != Some(Target::Tool(Tool::Razor)) {
        n += 1;
        assert!(n < 60, "the razor is in Tab's order");
        key(&mut app, &tokens, Key::Tab, none, at(100 + n));
    }
    let rested = 100 + n;
    assert!(
        tips(&app, &tokens, at(rested + delay / 2)).is_empty(),
        "not yet"
    );
    let shown = at(rested + delay + 500);
    assert_eq!(tips(&app, &tokens, shown), ["Split", "C"]);
    let razor = Layout::new(&app, SIZE, &tokens)
        .order
        .iter()
        .find(|(_, t)| *t == Target::Tool(Tool::Razor))
        .map(|(r, _)| *r)
        .expect("the razor");
    let tip = rects(&app, &tokens, shown, "tooltip")[0];
    assert!(
        (tip.center().0 - razor.center().0).abs() < razor.w,
        "{tip:?} {razor:?}"
    );
    // The next one, warm: at once.
    key(&mut app, &tokens, Key::Tab, none, at(2_000));
    let next = app.focus.expect("on the next control");
    let named = glint_app::tooltip::tip(&app, next).map(|t| t.name);
    let name = named.expect("the next tool names itself too");
    let warm = tips(&app, &tokens, at(2_010));
    assert!(warm.iter().any(|w| w == name), "{warm:?}");
    // On the clip's title, its own words: no tip.
    app.focus = None;
    key(&mut app, &tokens, Key::Tab, none, at(3_000));
    assert_eq!(app.focus, Some(Target::Title));
    assert!(tips(&app, &tokens, at(3_000 + delay + 500)).is_empty());
    // Back to the razor (passing redo, which cannot act), then a key that moves
    // nothing: the tip goes and does not come back.
    app.focus = Some(Target::Tool(Tool::Undo));
    key(&mut app, &tokens, Key::Tab, none, at(5_000));
    assert_eq!(app.focus, Some(Target::Tool(Tool::Razor)));
    assert!(!tips(&app, &tokens, at(5_000 + delay + 500)).is_empty());
    key(&mut app, &tokens, Key::Space, none, at(7_000));
    assert_eq!(app.focus, Some(Target::Tool(Tool::Razor)));
    let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
    assert!(tips(&app, &tokens, at(7_000 + tier + delay + 500)).is_empty());
}

/// a tip names what a press does now, and shows a key only where the key
/// does the same, on this control.
#[test]
fn a_tip_names_what_a_press_does_now_and_only_a_key_that_does_the_same() {
    use glint_app::tooltip::tip;
    let name = |app: &App, t: Target| tip(app, t).map(|t| (t.name, t.keys));
    let key = |k: &str| Some(k.to_owned());
    let none = Mods::default();
    // A card's F, Delete and F2 act on the chosen card: only its tips show them.
    let (mut app, tokens) = with_library();
    press_key(&mut app, &tokens, Key::Right, none, 1);
    let chosen = |app: &App| {
        let id = app.clips.selected.clone().expect("chosen");
        app.clips
            .index
            .entries
            .iter()
            .position(|e| e.id == id)
            .expect("listed")
    };
    let i = chosen(&app);
    let other = usize::from(i == 0);
    assert_eq!(
        name(&app, Target::CardRename(i)),
        Some(("Rename", key("F2")))
    );
    assert_eq!(
        name(&app, Target::CardTrash(i)),
        Some(("Delete", key("Delete")))
    );
    assert_eq!(
        name(&app, Target::CardRename(other)),
        Some(("Rename", None))
    );
    assert_eq!(name(&app, Target::CardTrash(other)), Some(("Delete", None)));
    // A lit star's press takes the star.
    let star = |app: &App, i: usize| {
        let starred = app.clips.index.entries[i].favorite;
        Some((if starred { "Unstar" } else { "Star" }, key("F")))
    };
    assert_eq!(name(&app, Target::CardStar(i)), star(&app, i));
    let was = app.clips.index.entries[i].favorite;
    press_key(&mut app, &tokens, Key::Letter('F'), none, 2);
    let i = chosen(&app);
    assert_ne!(app.clips.index.entries[i].favorite, was);
    assert_eq!(name(&app, Target::CardStar(i)), star(&app, i));
    // The player: Delete lifts a piece there, so the clip's delete shows no key;
    // the mute and full screen name their way back.
    let (mut app, _, _) = editing(None);
    assert_eq!(name(&app, Target::ClipTrash), Some(("Delete", None)));
    assert_eq!(name(&app, Target::ListenMute), Some(("Mute", None)));
    app.listen_muted = true;
    assert_eq!(name(&app, Target::ListenMute), Some(("Unmute", None)));
    assert_eq!(
        name(&app, Target::FullScreen),
        Some(("Full screen", key("F11")))
    );
    app.full = Some(glint_app::app::Full::Clip);
    assert_eq!(
        name(&app, Target::FullScreen),
        Some(("Exit full screen", key("F11")))
    );
    assert_eq!(name(&app, Target::Solo(1)), Some(("Solo", key("2"))));
    assert_eq!(
        name(&app, Target::PieceSpeed(true)),
        Some(("Faster", key("Alt+\u{2191}")))
    );
    assert_eq!(
        name(&app, Target::TransitionLength(false)),
        Some(("Shorter", None))
    );
    assert_eq!(
        name(&app, Target::TransitionLength(true)),
        Some(("Longer", None))
    );
    // The render's button: its word, then a stop, then a check to render again.
    assert_eq!(name(&app, Target::Export), None, "its word shows");
    let running = glint_app::editor::Export {
        after: None,
        job: None,
        share: 0.5,
        done_at: None,
        failed: false,
        preset: None,
        attempt: 1,
    };
    app.editor.as_mut().expect("editor").export = Some(running);
    assert_eq!(name(&app, Target::Export), Some(("Stop", key("Ctrl+E"))));
    let done = glint_app::editor::Export {
        done_at: Some(at(10)),
        ..running
    };
    app.editor.as_mut().expect("editor").export = Some(done);
    assert_eq!(name(&app, Target::Export), Some(("Export", key("Ctrl+E"))));
    // A control that is a glyph on one page and named on another.
    let (mut app, _) = system();
    assert_eq!(name(&app, Target::Release), Some(("Update", None)));
    assert_eq!(name(&app, Target::AddSound(0)), Some(("Add", None)));
    assert_eq!(
        name(&app, Target::Shown(Panel::Sources)),
        None,
        "its switch's word"
    );
    app.tab = Tab::Studio;
    assert_eq!(name(&app, Target::AddSound(0)), None, "its row's name");
    assert_eq!(
        name(&app, Target::Shown(Panel::Sources)),
        Some(("Sources", None))
    );
    // The first run's check, and Enter that does the same.
    let mut app = App::new(None, None, true, Timestamp::ZERO);
    assert_eq!(name(&app, Target::Confirm), Some(("Next", key("Enter"))));
    app.first_run = Some(FirstRun::Folder);
    assert_eq!(name(&app, Target::Confirm), Some(("Done", key("Enter"))));
}

/// a setting whose name needs knowing its field says what it
/// does, in a wrapped sentence, after a rest on its name or on its control. The name
/// takes no press; a press puts the tip away.
#[test]
fn a_setting_s_name_and_control_say_what_it_does_after_a_rest() {
    let (mut app, tokens) = system();
    app.system.page = Page::Encoder;
    let delay = tokens.beats(tokens.tooltip.delay_beats).as_millis() as u64;
    let layout = Layout::new(&app, SIZE, &tokens);
    let (name, _) = *layout
        .system
        .abouts
        .iter()
        .find(|(_, a)| *a == glint_app::about::About::Preset)
        .expect("the preset's name");
    let at_name = (name.x + 4.0, name.y + name.h / 2.0);
    assert!(matches!(
        layout.hit(at_name.0, at_name.1),
        Target::About(glint_app::about::About::Preset)
    ));
    step(
        &mut app,
        &tokens,
        Msg::Pointer(at_name.0, at_name.1),
        at(100),
    );
    assert!(
        tips(&app, &tokens, at(100 + delay / 2)).is_empty(),
        "not yet"
    );
    let shown = at(100 + delay + 500);
    let said = tips(&app, &tokens, shown).join(" ");
    assert_eq!(said, glint_ui::strings::ABOUT_PRESET);
    let lines = tips(&app, &tokens, shown).len();
    assert!((1..=2).contains(&lines), "{lines} lines");
    // It reads from where the name does, under its row, no wider than its token.
    let tip = rects(&app, &tokens, shown, "tooltip")[0];
    assert!((tip.x - name.x).abs() < 1e-6, "{tip:?} {name:?}");
    assert!(tip.y >= name.y + name.h);
    assert!(tip.w <= tokens.tooltip.wrap + 1e-6);
    // The name is not a control: a press there changes nothing and puts it away.
    let before = app.config.encode.clone();
    let cmds = click(&mut app, &tokens, at_name, at(2_000));
    assert!(sections(&cmds).is_empty(), "{cmds:?}");
    assert_eq!(app.config.encode, before);
    assert!(tips(&app, &tokens, at(4_000)).is_empty());
    // Its control says the same, at once after another tip.
    let (mut app, tokens) = system();
    app.system.page = Page::Encoder;
    step(&mut app, &tokens, Msg::Pointer(at_name.0, at_name.1), at(0));
    assert!(!tips(&app, &tokens, at(2_000)).is_empty());
    let field = region(
        &app,
        &tokens,
        Target::Field(glint_app::field::Field::Preset),
    );
    step(&mut app, &tokens, Msg::Pointer(field.0, field.1), at(2_100));
    let said = tips(&app, &tokens, at(2_200)).join(" ");
    assert_eq!(said, glint_ui::strings::ABOUT_PRESET, "at once");
    // A name anyone can read says nothing: the frame rate's.
    app.system.page = Page::Video;
    let fps = region(&app, &tokens, Target::Field(glint_app::field::Field::Fps));
    step(&mut app, &tokens, Msg::PointerLeft, at(2_300));
    step(&mut app, &tokens, Msg::Pointer(fps.0, fps.1), at(9_000));
    assert!(tips(&app, &tokens, at(11_000)).is_empty());
    assert!(!app.animating(&tokens, at(12_000)));
}

/// the keyboard's focus coming to rest on such a setting shows
/// its sentence there after the same beat; the next key puts it away.
#[test]
fn the_keyboard_resting_on_a_setting_shows_what_it_does() {
    let (mut app, tokens) = system();
    app.system.page = Page::Encoder;
    let delay = tokens.beats(tokens.tooltip.delay_beats).as_millis() as u64;
    let mut n = 0;
    while app.focus != Some(Target::Field(glint_app::field::Field::Codec)) {
        n += 1;
        assert!(n < 40, "the codec is in Tab's order");
        press_key(&mut app, &tokens, Key::Tab, Mods::default(), 100 + n);
    }
    let rested = 100 + n;
    assert!(
        tips(&app, &tokens, at(rested + delay / 2)).is_empty(),
        "not yet"
    );
    let shown = at(rested + delay + 500);
    let said = tips(&app, &tokens, shown).join(" ");
    assert_eq!(said, glint_ui::strings::ABOUT_CODEC);
    // Under the control the keyboard is on, the pointer being elsewhere.
    let layout = Layout::new(&app, SIZE, &tokens);
    let field = layout
        .system
        .field(glint_app::field::Field::Codec)
        .expect("the codec's field");
    let tip = rects(&app, &tokens, shown, "tooltip")[0];
    assert!(tip.y >= field.y + field.h, "{tip:?} {field:?}");
    // The next key puts it away.
    press_key(&mut app, &tokens, Key::Escape, Mods::default(), 3_000);
    assert!(tips(&app, &tokens, at(5_000)).is_empty());
    assert!(!app.animating(&tokens, at(6_000)));
}

/// asked on System, the one question puts System's pages and settings
/// first, so a tie goes to them; asked elsewhere, the places stay first. The chip at
/// the list's head asks it, names its key, and stays as the page scrolls; pressed
/// while it is open, it puts it away.
#[test]
fn on_system_the_question_puts_system_first_and_its_chip_asks_it() {
    let (mut app, tokens) = system();
    let names = |app: &App| -> Vec<String> {
        let p = &app.palette;
        p.hits.iter().map(|&i| p.entries[i].name.clone()).collect()
    };
    let typed = |app: &mut App, text: &str, ms: u64| {
        step(app, &tokens, Msg::Text(text.into()), at(ms));
    };
    let chip = Layout::new(&app, SIZE, &tokens).system.search.center();
    assert_eq!(
        glint_app::tooltip::tip(&app, Target::Search).map(|t| (t.name, t.keys)),
        Some(("Search", Some("Ctrl+K".to_owned())))
    );
    let cmds = click(&mut app, &tokens, chip, at(100));
    assert!(app.palette.open);
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(names(&app)[0], Page::General.name(), "the pages first");
    // "s" finds Storage and Studio alike well: the page wins here.
    typed(&mut app, "s", 200);
    assert_eq!(names(&app)[0], "Storage", "{:?}", names(&app));
    // Pressed again while it is open, the chip puts it away, as a press anywhere
    // but the question does.
    click(&mut app, &tokens, chip, at(300));
    assert!(!app.palette.open);
    // Scrolled, the chip stays where it was and still asks.
    app.system.page = Page::Overlay;
    let small = (960.0, 600.0);
    let max = Layout::new(&app, small, &tokens).system.max_scroll();
    assert!(max > 0.0, "the page scrolls");
    app.system.scroll = max;
    let layout = Layout::new(&app, small, &tokens);
    let r = layout.system.search;
    assert_eq!(layout.hit(r.x + 1.0, r.y + 1.0), Target::Search);
    // Elsewhere the places come first, as before.
    let (mut app, tokens) = system();
    app.tab = Tab::Studio;
    step(&mut app, &tokens, Msg::Key(Key::Letter('K'), ctrl()), at(1));
    assert!(app.palette.open);
    typed(&mut app, "s", 2);
    assert_eq!(names(&app)[0], "Studio", "{:?}", names(&app));
}

// ---- Listening level -------------------------------------------------------------

#[test]
fn the_listening_level_turns_down_what_is_heard_and_nothing_else() {
    use glint_app::app::Playing;
    let (mut app, tokens, _) = editing(None);
    let edits_before = app.editor.as_ref().map(|e| e.edits().clone());
    let layout = Layout::new(&app, SIZE, &tokens);
    let player = layout.clips.player.expect("player");
    let slider = player.listen;
    // Pressed at its middle and dragged on to a quarter: heard at its square.
    let middle = (slider.x + slider.w / 2.0, slider.y + slider.h / 2.0);
    step(&mut app, &tokens, Msg::Pointer(middle.0, middle.1), at(10));
    let pressed = step(&mut app, &tokens, Msg::Press, at(10));
    assert!(players(&pressed).contains(&Playing::Gains(vec![0.25, 0.25])));
    assert!(sections(&pressed).is_empty(), "written once, on release");
    let quarter = slider.x + slider.w / 4.0;
    let dragged = step(&mut app, &tokens, Msg::Pointer(quarter, middle.1), at(11));
    assert!(players(&dragged).contains(&Playing::Gains(vec![0.0625, 0.0625])));
    let released = step(&mut app, &tokens, Msg::Release, at(12));
    let written = sections(&released);
    assert_eq!(written.len(), 1);
    match &written[0] {
        Section::Sound(sound) => assert_eq!(sound.listen.get(), 0.25),
        other => panic!("{other:?}"),
    }
    // A track's mute still counts, under the level.
    let mute = player.tracks[1].mute.center();
    let cmds = click(&mut app, &tokens, mute, at(20));
    assert!(players(&cmds).contains(&Playing::Gains(vec![0.0625, 0.0])));
    // The speaker silences it all, and brings it back where it was.
    let speaker = player.listen_mute.center();
    let off = click(&mut app, &tokens, speaker, at(30));
    assert!(players(&off).contains(&Playing::Gains(vec![0.0, 0.0])));
    assert!(sections(&off).is_empty());
    let on = click(&mut app, &tokens, speaker, at(31));
    assert!(players(&on).contains(&Playing::Gains(vec![0.0625, 0.0])));
    // The edits: the mute only. The level is in none of them.
    let edits = app.editor.as_ref().map(|e| e.edits().clone());
    let mut expected = edits_before.expect("edits");
    let mut track = expected.track(1);
    track.on = false;
    assert!(expected.set_track(1, track));
    assert_eq!(edits, Some(expected));
    assert_eq!(app.config.sound.listen.get(), 0.25);
}

// ---- The canvas away -------------------------------------------------------------

fn frost_opacity(app: &App, tokens: &Tokens, now: Timestamp) -> Option<f64> {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
    scene.items.iter().find_map(|item| match item {
        Item::Frost {
            id: "canvas frost",
            opacity,
            ..
        } => Some(*opacity),
        _ => None,
    })
}

#[test]
fn away_a_status_that_changed_nothing_builds_the_same_scene() {
    // The shell presents nothing when the scene is the one on screen:
    // away, with the canvas frosted, the status polls four times a second.
    let (mut app, tokens) = app();
    let status = app.status.clone().unwrap_or_default();
    step(
        &mut app,
        &tokens,
        Msg::Status(Box::new(status.clone())),
        at(0),
    );
    step(&mut app, &tokens, Msg::Focused(false), at(1_000));
    let settled = 1_000 + 4 * tokens.beats(tokens.studio.frost_in_beats).as_millis() as u64;
    assert!(!app.animating(&tokens, at(settled)));
    let scene = |app: &App, now: Timestamp| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts)
    };
    let before = scene(&app, at(settled));
    for poll in 1..=4 {
        step(
            &mut app,
            &tokens,
            Msg::Status(Box::new(status.clone())),
            at(settled + poll * 250),
        );
    }
    assert!(!app.animating(&tokens, at(settled + 1_000)));
    assert!(
        before == scene(&app, at(settled + 1_000)),
        "the scene changed"
    );
}

#[test]
fn a_paused_clip_away_and_back_names_its_frame_and_a_new_one_is_drawn() {
    // The player hands each decoded frame under the same picture key, so a paused
    // clip's scene is equal before and after a new frame: the shell
    // draws it all the same. Away on Studio and back, the scene still names the
    // frame, which the player keeps handed to the renderer.
    let (mut app, tokens, _) = editing(None);
    let frame = glint_ui::scene::Picture {
        key: 0x9100_0000_0010_0001,
        width: 1920,
        height: 1080,
        bgra: std::sync::Arc::from(Vec::new()),
    };
    app.player_frame = Some(frame.clone());
    let scene = |app: &App, now: Timestamp| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts)
    };
    let names = |s: &glint_ui::scene::Scene| {
        s.items
            .iter()
            .any(|i| matches!(i, Item::Image { picture, .. } if picture.key == frame.key))
    };
    let still = 60_000;
    assert!(!app.animating(&tokens, at(still)));
    let before = scene(&app, at(still));
    assert!(names(&before));
    let again = scene(&app, at(still + 100));
    assert!(glint_app::present::stands(
        Some(&before),
        &again,
        false,
        false
    ));
    assert!(
        !glint_app::present::stands(Some(&before), &again, false, true),
        "a new frame under the same key is drawn"
    );
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Digit(1), ctrl()),
        at(still + 200),
    );
    assert_eq!(app.tab, Tab::Studio);
    assert!(!names(&scene(&app, at(still + 5_000))));
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Digit(2), ctrl()),
        at(still + 5_000),
    );
    assert_eq!(app.tab, Tab::Clips);
    assert!(app.clips.opened.is_some());
    assert!(names(&scene(&app, at(still + 65_000))));
}

#[test]
fn away_the_canvas_frosts_over_and_clears_as_glint_comes_back() {
    use glint_core::config::Runs;
    let (mut app, tokens) = app();
    assert_eq!(app.tab, Tab::Studio);
    assert!(app.canvas_runs());
    assert_eq!(frost_opacity(&app, &tokens, at(0)), None);
    // Away: no preview is asked for, and the frost comes in over its beats.
    step(&mut app, &tokens, Msg::Focused(false), at(1_000));
    assert!(!app.canvas_runs());
    let frost_in = tokens.beats(tokens.studio.frost_in_beats).as_millis() as u64;
    let halfway = frost_opacity(&app, &tokens, at(1_000 + frost_in / 2)).expect("frosting");
    assert!(halfway > 0.0 && halfway < 1.0, "{halfway}");
    assert!(app.animating(&tokens, at(1_000 + frost_in / 2)));
    assert_eq!(
        frost_opacity(&app, &tokens, at(1_000 + frost_in)),
        Some(1.0)
    );
    assert!(
        !app.animating(&tokens, at(1_000 + frost_in)),
        "still once over"
    );
    // Back: it clears, more slowly, and is gone.
    step(&mut app, &tokens, Msg::Focused(true), at(5_000));
    assert!(app.canvas_runs());
    let frost_out = tokens.beats(tokens.studio.frost_out_beats).as_millis() as u64;
    assert!(frost_out > frost_in);
    let clearing = frost_opacity(&app, &tokens, at(5_000 + frost_out / 2)).expect("clearing");
    assert!(clearing > 0.0 && clearing < 1.0, "{clearing}");
    assert_eq!(frost_opacity(&app, &tokens, at(5_000 + frost_out)), None);
    // Back mid-frost: it turns from where it is, with no jump.
    step(&mut app, &tokens, Msg::Focused(false), at(10_000));
    let before = frost_opacity(&app, &tokens, at(10_000 + frost_in / 2)).expect("frosting");
    step(
        &mut app,
        &tokens,
        Msg::Focused(true),
        at(10_000 + frost_in / 2),
    );
    let after = frost_opacity(&app, &tokens, at(10_000 + frost_in / 2)).expect("turning");
    assert!((before - after).abs() < 1e-9, "{before} then {after}");
    // Always: away, the preview runs on and nothing frosts.
    let tab = app.tab;
    app.tab = Tab::System;
    let at_px = place(&mut app, &tokens, Target::CanvasRuns(Runs::Always));
    let cmds = click(&mut app, &tokens, at_px, at(20_000));
    assert_eq!(sections(&cmds), [Section::Studio(app.config.studio)]);
    app.tab = tab;
    step(&mut app, &tokens, Msg::Focused(false), at(21_000));
    assert!(app.canvas_runs());
    assert_eq!(frost_opacity(&app, &tokens, at(25_000)), None);
}

// ---- Full screen and maximize ----------------------------------------------------

fn full_screens(cmds: &[Cmd]) -> Vec<bool> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::FullScreen(on) => Some(*on),
            _ => None,
        })
        .collect()
}

#[test]
fn f11_makes_the_window_full_screen_with_its_tabs_and_takes_it_back() {
    use glint_app::app::Full;
    let (mut app, tokens) = with_library();
    let f11 = |app: &mut App, n| press_key(app, &tokens, Key::F(11), Mods::default(), n);
    assert_eq!(full_screens(&f11(&mut app, 0)), [true]);
    assert_eq!(app.full, Some(Full::Window));
    // The window's own: its chrome stays.
    assert!(!app.bare());
    let close = Layout::new(&app, SIZE, &tokens).chrome.close.center();
    assert_eq!(
        Layout::new(&app, SIZE, &tokens).hit(close.0, close.1),
        Target::Close
    );
    assert_eq!(full_screens(&f11(&mut app, 1)), [false]);
    assert_eq!(app.full, None);
    // Left with Windows' own keys: Glint hears it and follows.
    f11(&mut app, 2);
    step(
        &mut app,
        &tokens,
        Msg::Shape {
            maximized: false,
            full: false,
        },
        at(3),
    );
    assert_eq!(app.full, None);
}

#[test]
fn the_clip_full_screen_fills_the_window_and_escape_leaves_it_then_closes_the_clip() {
    use glint_app::app::Full;
    let (mut app, tokens, _) = editing(None);
    let before = Layout::new(&app, SIZE, &tokens);
    let player = before.clips.player.clone().expect("player");
    let cmds = click(&mut app, &tokens, player.full.center(), at(10));
    assert_eq!(full_screens(&cmds), [true]);
    assert_eq!(app.full, Some(Full::Clip));
    assert!(app.bare());
    // No chrome: where the close button was is the clip's now, and the picture is
    // larger with the room the chrome had.
    let after = Layout::new(&app, SIZE, &tokens);
    let close = before.chrome.close.center();
    assert_ne!(after.hit(close.0, close.1), Target::Close);
    let (was, now) = (player.video, after.clips.player.expect("player").video);
    assert!(now.h > was.h, "{was:?} then {now:?}");
    assert!(
        words(&app, &tokens, at(20))
            .iter()
            .all(|(id, _)| !id.starts_with("island") && *id != "buffer seconds"),
        "no chrome drawn"
    );
    // Escape: out of full screen, the clip still open.
    let cmds = press_key(&mut app, &tokens, Key::Escape, Mods::default(), 30);
    assert_eq!(full_screens(&cmds), [false]);
    assert_eq!(app.full, None);
    assert!(app.clips.opened.is_some());
    // F11 with a clip open: the clip's full screen again; closing the clip ends it.
    let cmds = press_key(&mut app, &tokens, Key::F(11), Mods::default(), 40);
    assert_eq!(full_screens(&cmds), [true]);
    assert_eq!(app.full, Some(Full::Clip));
    let close = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("player")
        .close
        .center();
    let cmds = click(&mut app, &tokens, close, at(50));
    assert!(
        app.clips
            .opened
            .as_ref()
            .is_some_and(|o| o.closing.is_some())
    );
    assert_eq!(full_screens(&cmds), [false]);
    assert_eq!(app.full, None);
}

#[test]
fn the_window_maximizes_and_shows_it_can_be_restored() {
    let (mut app, tokens) = with_library();
    let max = Layout::new(&app, SIZE, &tokens).chrome.maximize.center();
    assert_eq!(
        Layout::new(&app, SIZE, &tokens).hit(max.0, max.1),
        Target::Maximize
    );
    let cmds = click(&mut app, &tokens, max, at(0));
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Maximize)));
    step(
        &mut app,
        &tokens,
        Msg::Shape {
            maximized: true,
            full: false,
        },
        at(1),
    );
    assert!(app.maximized);
    assert_eq!(
        glint_app::tooltip::tip(&app, Target::Maximize).map(|t| t.name),
        Some("Restore")
    );
}

// ---- The overlay's interact keys -------------------------------------------------

#[test]
fn the_interact_keys_are_set_as_a_hotkey_is() {
    let (mut app, tokens) = system();
    let at_px = place(&mut app, &tokens, Target::InteractKeys);
    click(&mut app, &tokens, at_px, at(0));
    assert_eq!(app.system.holding.as_deref(), Some(""));
    // A key with its modifiers: those keys.
    let ctrl_shift = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    step(&mut app, &tokens, Msg::Held(ctrl_shift), at(1));
    press_key(&mut app, &tokens, Key::Letter('I'), ctrl_shift, 2);
    assert_eq!(app.system.holding.as_deref(), Some("Ctrl+Shift+I"));
    // Letting go keeps them; a new press starts over.
    step(&mut app, &tokens, Msg::Held(Mods::default()), at(3));
    assert_eq!(app.system.holding.as_deref(), Some("Ctrl+Shift+I"));
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    step(&mut app, &tokens, Msg::Held(alt), at(4));
    assert_eq!(app.system.holding.as_deref(), Some("Alt"));
    // Escape leaves them as they were.
    press_key(&mut app, &tokens, Key::Escape, Mods::default(), 5);
    assert_eq!(app.system.holding, None);
    assert_eq!(app.overlay.interact, "");
    // Again, with F8, kept with Enter: written for the overlay, and shown.
    click(&mut app, &tokens, at_px, at(6));
    press_key(&mut app, &tokens, Key::F(8), Mods::default(), 7);
    let cmds = press_key(&mut app, &tokens, Key::Enter, Mods::default(), 8);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::SetOverlay(o) if o.interact == "F8"))
    );
    assert_eq!(app.overlay.interact, "F8");
    assert!(words(&app, &tokens, at(9)).contains(&("hotkey", "F8".to_owned())));
    // Backspace turns them off; a press elsewhere leaves them as they were.
    click(&mut app, &tokens, at_px, at(10));
    press_key(&mut app, &tokens, Key::Backspace, Mods::default(), 11);
    assert_eq!(app.system.holding.as_deref(), Some(""));
    click(&mut app, &tokens, (2.0, 400.0), at(12));
    assert_eq!(app.system.holding, None);
    assert_eq!(app.overlay.interact, "F8");
}

// ---- The overlay's preview at its true size --------------------------------------

#[test]
fn the_overlay_preview_is_the_overlay_at_its_true_size_on_its_display() {
    let (mut app, tokens) = system();
    app.system.page = Page::Overlay;
    let sample_rect = |app: &App| {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &layout, at(0), &tokens, Theme::Dark, 1.0, &mut fonts);
        let rect = scene
            .items
            .iter()
            .find_map(|item| match item {
                Item::Image {
                    id: "overlay sample",
                    rect,
                    ..
                } => Some(*rect),
                _ => None,
            })
            .expect("the overlay is drawn on the canvas");
        (rect, layout.system.overlay.preview)
    };
    let display = |dpi: u32, overlay: bool| glint_core::ipc::Display {
        name: "one".into(),
        width: 2560,
        height: 1440,
        primary: !overlay,
        dpi,
        overlay,
    };
    let mut status = app.status.clone().expect("status");
    // The overlay's display, not the main one, is the one measured against.
    status.displays = vec![
        glint_core::ipc::Display {
            name: "two".into(),
            width: 1280,
            ..display(96, false)
        },
        display(96, true),
    ];
    app.status = Some(status.clone());
    let (at_100, canvas) = sample_rect(&app);
    let (stage_w, _) = glint_overlay::board::stage(&tokens, &app.overlay);
    let expected = stage_w * canvas.w / 2560.0;
    assert!(
        (at_100.w - expected).abs() <= 1.0,
        "{} vs {expected}",
        at_100.w
    );
    // In the canvas's bottom-right corner: the window reaches it, and what it shows
    // sits `inset` in, inside its stage.
    assert!((canvas.x + canvas.w - (at_100.x + at_100.w)).abs() <= 1.0);
    // At 200 % the overlay's parts are twice as large; the size setting scales them.
    status.displays[1] = display(192, true);
    app.status = Some(status);
    let (at_200, _) = sample_rect(&app);
    assert!(
        (at_200.w - 2.0 * at_100.w).abs() <= 1.0,
        "{} vs {}",
        at_200.w,
        at_100.w
    );
    // The size setting scales what it shows, not the room round it: that stays
    // `inset` logical px from the display's edges at any size.
    app.overlay.size = 1.5;
    let (bigger, _) = sample_rect(&app);
    let room = 2.0 * 2.0 * tokens.overlay.inset * canvas.w / 2560.0;
    assert!(
        (bigger.w - room - 1.5 * (at_200.w - room)).abs() <= 1.5,
        "{} vs {}",
        bigger.w,
        at_200.w
    );
}

// ---- The library's arrangement ------------------------------------------------------

/// A library of two games: Halo's two clips the newest and the longest.
fn two_games() -> (App, Tokens) {
    let (mut app, tokens) = with_library();
    for (i, e) in app.clips.index.entries.iter_mut().enumerate() {
        if i < 2 {
            e.game = "Halo".into();
            e.id = e.id.replace("Roblox", "Halo");
            e.duration_ms = 60_000 + i as u64;
        }
    }
    app.clips.index.sort();
    (app, tokens)
}

fn names(app: &App) -> Vec<String> {
    app.clips
        .sections()
        .iter()
        .map(|s| s.name.clone())
        .collect()
}

/// the sort control opens its popover with the select cue; a choice
/// applies at once, is written to the config's `[library]`, and the popover stays;
/// the games' orders go while not grouped; a press elsewhere closes it.
#[test]
fn the_sort_popover_applies_a_choice_at_once_and_keeps_it() {
    use glint_app::settings::Section;
    use glint_core::config::{ClipOrder, GameOrder, Library};
    let (mut app, tokens) = two_games();
    assert_eq!(names(&app), ["Halo", "Roblox"], "the newest game first");
    let sort = region(&app, &tokens, Target::Sort);
    let cmds = click(&mut app, &tokens, sort, at(10));
    assert!(app.arranger.open);
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    // Z to A is the games' third order: the fourth line.
    let line = |app: &App, i: usize| {
        let l = Layout::new(app, SIZE, &tokens);
        l.clips.arranger.expect("laid out").rows[i].center()
    };
    let to = line(&app, 3);
    let cmds = click(&mut app, &tokens, to, at(400));
    let want = Library {
        games: GameOrder::ZToA,
        ..Library::default()
    };
    assert!(cmds.contains(&Cmd::SetSection(Box::new(Section::Library(want)))));
    assert_eq!((app.clips.prefs, app.config.library), (want, want));
    assert_eq!(names(&app), ["Roblox", "Halo"]);
    assert!(app.arranger.open, "it stays for the other order");
    // Not grouped: one grid, and the games' orders are not offered.
    let to = line(&app, 0);
    click(&mut app, &tokens, to, at(800));
    assert!(!app.clips.prefs.by_game);
    assert_eq!(names(&app), [""]);
    let l = Layout::new(&app, SIZE, &tokens);
    assert_eq!(l.clips.arranger.expect("laid out").rows.len(), 6);
    assert!(l.clips.headings.is_empty(), "no names over one grid");
    // Longest first, over the whole grid.
    let to = line(&app, 4);
    click(&mut app, &tokens, to, at(1_200));
    assert_eq!(app.clips.prefs.clips, ClipOrder::Longest);
    let first = app.clips.order()[0];
    assert!(app.clips.index.entries[first].id.contains("Halo"));
    // A press elsewhere closes it, and its fade takes its time.
    click(&mut app, &tokens, (20.0, SIZE.1 - 20.0), at(2_000));
    assert!(!app.arranger.open);
    assert!(app.animating(&tokens, at(2_050)));
    assert_eq!(app.arranger.shown(at(3_000)), 0.0);
}

/// the keyboard walks the popover's lines, Enter takes one, Escape
/// closes it; nothing under it moves meanwhile.
#[test]
fn the_sort_popover_answers_the_keyboard() {
    use glint_core::config::ClipOrder;
    let (mut app, tokens) = two_games();
    let sort = region(&app, &tokens, Target::Sort);
    click(&mut app, &tokens, sort, at(10));
    assert_eq!(app.arranger.at, 1, "on the chosen games' order");
    let key = |app: &mut App, key: Key, ms: u64| {
        step(app, &tokens, Msg::Key(key, Mods::default()), at(ms))
    };
    // Down past the games' five to the clips' second: Oldest.
    for i in 0..6 {
        key(&mut app, Key::Down, 20 + i);
    }
    assert_eq!(app.arranger.at, 7);
    let selected = app.clips.selected.clone();
    key(&mut app, Key::Enter, 40);
    assert_eq!(app.clips.prefs.clips, ClipOrder::Oldest);
    assert_eq!(
        app.clips.selected, selected,
        "the arrows did not move the cards"
    );
    key(&mut app, Key::Escape, 60);
    assert!(!app.arranger.open);
}

/// opening a clip in the player keeps when, from the wall clock the
/// shell gave, and sends it; a hover's preview does not. Recently viewed puts it
/// first, and clips never opened after it.
#[test]
fn a_clip_opened_is_stamped_and_recently_viewed_puts_it_first() {
    use glint_core::config::ClipOrder;
    use glint_core::library::ClipEdit;
    let (mut app, tokens) = two_games();
    app.wall = Some((at(0), 1_700_000_000_000));
    let layout = Layout::new(&app, SIZE, &tokens);
    let last = *app.clips.order().last().expect("clips");
    let spot = layout.clips.spot(last).expect("on screen").rect;
    // Resting on it (its moments read) stamps nothing.
    step(
        &mut app,
        &tokens,
        Msg::Pointer(spot.x + 5.0, spot.y + 5.0),
        at(100),
    );
    app.frame(at(2_000), &tokens);
    assert!(
        app.clips
            .index
            .entries
            .iter()
            .all(|e| e.viewed_unix_ms.is_none())
    );
    let cmds = click(&mut app, &tokens, spot.center(), at(2_500));
    let id = app.clips.index.entries[last].id.clone();
    assert!(cmds.contains(&Cmd::Ask(glint_core::ipc::Request::EditClip {
        id: id.clone(),
        edit: ClipEdit::Viewed(1_700_000_002_500),
    })));
    assert_eq!(
        app.clips.index.entries[last].viewed_unix_ms,
        Some(1_700_000_002_500)
    );
    app.clips.prefs.clips = ClipOrder::Viewed;
    app.clips.prefs.by_game = false;
    let first = app.clips.order()[0];
    assert_eq!(app.clips.index.entries[first].id, id);
}

/// Phase B (Clips layout): every card is one size, at 960 x 600 as at the usual
/// size, and a game's short last row keeps the columns, its cards at the left and
/// the space after them left empty, never stretched to fill it.
#[test]
fn every_card_is_one_size_and_a_short_row_keeps_its_columns() {
    let (mut app, tokens) = with_library();
    let model = app.clips.index.entries[0].clone();
    for i in 0..2 {
        let mut e = model.clone();
        e.id = format!("Clips/Roblox/2026-12-06_0{i}-30-00.mp4");
        e.started_unix_ms = 100 + i;
        e.started_local = format!("2026-12-06T0{i}:30:00");
        app.clips.index.entries.push(e);
    }
    app.clips.index.sort();
    for size in [SIZE, (960.0, 600.0)] {
        let layout = Layout::new(&app, size, &tokens);
        let spots = &layout.clips.spots;
        assert!(
            spots.len() > layout.clips.columns,
            "more than a row at {size:?}: {} in {}",
            spots.len(),
            layout.clips.columns
        );
        let first = spots[0].rect;
        assert!(
            spots
                .iter()
                .all(|s| (s.rect.w, s.rect.h) == (first.w, first.h)),
            "one size at {size:?}"
        );
        // The columns' places, from the widest row.
        let mut columns: Vec<f64> = spots.iter().map(|s| s.rect.x).collect();
        columns.sort_by(f64::total_cmp);
        columns.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(columns.len(), layout.clips.columns, "{columns:?}");
        // A short row: its cards take the first columns, in order.
        let mut rows: Vec<Vec<f64>> = Vec::new();
        let mut last_y: Option<f64> = None;
        for s in spots {
            if last_y.is_none_or(|y| (s.rect.y - y).abs() > 1e-6) {
                rows.push(Vec::new());
                last_y = Some(s.rect.y);
            }
            rows.last_mut().expect("a row").push(s.rect.x);
        }
        let short: Vec<&Vec<f64>> = rows.iter().filter(|r| r.len() < columns.len()).collect();
        assert!(!short.is_empty(), "the library has a short row at {size:?}");
        for row in short {
            assert_eq!(row.as_slice(), &columns[..row.len()], "at the left");
        }
    }
}

/// a new order glides the cards on screen from where they are drawn to
/// their new places, and the first clip in view stays where it was.
#[test]
fn a_new_order_glides_the_cards_and_keeps_the_clip_in_view() {
    let (mut app, tokens) = two_games();
    let before = Layout::new(&app, SIZE, &tokens);
    let first = before.clips.spots[0].clone();
    let id = app.clips.index.entries[first.entry].id.clone();
    let sort = region(&app, &tokens, Target::Sort);
    click(&mut app, &tokens, sort, at(10));
    let line = Layout::new(&app, SIZE, &tokens)
        .clips
        .arranger
        .expect("laid out")
        .rows[2]
        .center();
    click(&mut app, &tokens, line, at(400));
    assert!(
        app.clips.glides.contains_key(&id),
        "it glides from where it was"
    );
    assert!(app.animating(&tokens, at(450)));
    let after = Layout::new(&app, SIZE, &tokens);
    let now = after
        .clips
        .spots
        .iter()
        .find(|s| app.clips.index.entries[s.entry].id == id)
        .expect("still in view");
    assert!((now.rect.y - first.rect.y).abs() < 1.0, "kept in place");
}

/// a search glides the cards that stay from where they are drawn to where
/// the finding puts them; a key pressed mid-glide starts the next glide from where
/// the card then is, never from a jump; the cards that come back when it is cleared
/// are simply there, with no entrance played; and reduced motion draws every card
/// in its place at once.
#[test]
fn a_search_glides_the_cards_that_stay_and_retargets_mid_glide() {
    let (mut app, tokens) = two_games();
    let rect_of = |app: &App, clip: &str| {
        let l = Layout::new(app, SIZE, &tokens);
        l.clips
            .spots
            .iter()
            .find(|s| app.clips.index.entries[s.entry].id == clip)
            .map(|s| s.rect)
    };
    let of_game = |app: &App, game: &str| {
        let l = Layout::new(app, SIZE, &tokens);
        let s = l
            .clips
            .spots
            .iter()
            .find(|s| app.clips.index.entries[s.entry].game == game)
            .expect("a card of the game")
            .clone();
        (app.clips.index.entries[s.entry].id.clone(), s.rect)
    };
    let (roblox, was) = of_game(&app, "Roblox");
    let (halo, halo_was) = of_game(&app, "Halo");
    let chip = region(&app, &tokens, Target::Search);
    click(&mut app, &tokens, chip, at(10));
    step(&mut app, &tokens, Msg::Text("roblox".into()), at(100));
    let target = rect_of(&app, &roblox).expect("found");
    assert!(target.y < was.y - 1.0, "it rises to where Halo was");
    assert_eq!(app.clips.glides.get(&roblox).map(|g| g.from), Some(was));
    assert!(app.animating(&tokens, at(150)));
    // Mid-glide, a key: the next glide starts where the card is drawn then.
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Backspace, Mods::default()),
        at(160),
    );
    let from = app.clips.glides.get(&roblox).expect("it glides on").from;
    assert!(
        from.y < was.y - 0.5 && from.y > target.y + 0.5,
        "from mid-way: {from:?}"
    );
    // Cleared: Halo's cards are back where they were, with no glide of their own.
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Escape, Mods::default()),
        at(170),
    );
    assert!(app.clips.query.text.is_empty());
    assert!(!app.clips.glides.contains_key(&halo), "no entrance played");
    assert_eq!(rect_of(&app, &halo), Some(halo_was));
    // Reduced motion: every card is drawn in its place at once, as if nothing
    // glided.
    assert!(app.clips.glides.contains_key(&roblox), "still gliding");
    app.reduced = true;
    let mut still = app.clone();
    still.clips.glides.clear();
    let mut fonts = Fonts::embedded();
    let cards = |app: &App, fonts: &mut Fonts| {
        let l = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &l, at(180), &tokens, Theme::Dark, 1.0, fonts);
        scene
            .items
            .into_iter()
            .filter(|i| i.id() == "thumb placeholder")
            .collect::<Vec<_>>()
    };
    let drawn = cards(&app, &mut fonts);
    assert!(!drawn.is_empty());
    assert_eq!(drawn, cards(&still, &mut fonts));
}

/// over the library the Island is its search. The search control (or
/// Ctrl+K) grows it into a capsule that takes what is typed, the library finding
/// as it is typed without moving; a clear empties it; Enter keeps the query, held
/// in the Island where the place's name was, and a press there goes back into it,
/// the query gliding from the Island into the capsule; Escape clears it and gives
/// the Island back.
#[test]
fn the_island_becomes_the_library_s_search_and_keeps_its_query() {
    use glint_app::clips::Field as ClipField;
    let (mut app, tokens) = with_library();
    let list = Layout::new(&app, SIZE, &tokens).clips.list;
    let chip = region(&app, &tokens, Target::Search);
    let cmds = click(&mut app, &tokens, chip, at(10));
    assert_eq!(app.clips.field, Some(ClipField::Search));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert!(app.seek_shows());
    assert!(app.animating(&tokens, at(20)));
    let mid = app.seek_openness(at(60));
    assert!(mid > 0.0 && mid < 1.0, "it grows: {mid}");
    assert_eq!(app.seek_openness(at(2_000)), 1.0);
    // next to no overshoot, and settled within the common tier.
    let most = (0..150)
        .map(|i| app.seek_openness(at(10 + 4 * i)))
        .fold(0.0, f64::max);
    assert!(most <= 1.005, "it grows past its width: {most}");
    let tier = tokens.beats(tokens.tiers.common.max_beats);
    let settled = app.seek_openness(at(10) + tier);
    assert!((settled - 1.0).abs() <= 0.02, "{settled}");
    step(&mut app, &tokens, Msg::Text("14:00".into()), at(100));
    assert_eq!(app.clips.order().len(), 1, "found as it is typed");
    let l = Layout::new(&app, SIZE, &tokens);
    assert_eq!(l.clips.list, list, "the library does not move for it");
    let seek = glint_app::palette_view::seek_layout(SIZE, &tokens);
    let (cx, cy) = seek.capsule.center();
    assert_eq!(l.hit(cx, cy), Target::Search);
    let (x, y) = seek.clear.center();
    assert_eq!(l.hit(x, y), Target::SearchClear);
    // Enter keeps the query: the Island holds it where its place's name was.
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Enter, Mods::default()),
        at(2_100),
    );
    assert_eq!(app.clips.field, None);
    assert_eq!(app.clips.query.text, "14:00");
    assert!(app.query_kept() && !app.seek_shows());
    let l = Layout::new(&app, SIZE, &tokens);
    let place = l.chrome.place.center();
    assert_eq!(l.hit(place.0, place.1), Target::Search);
    let mut fonts = Fonts::embedded();
    let scene = view(&app, &l, at(4_000), &tokens, Theme::Dark, 1.0, &mut fonts);
    let held = scene
        .items
        .iter()
        .find(|i| i.id() == "search text")
        .expect("the Island holds the query");
    assert!(held.bounds().x >= l.chrome.idle.x);
    // A press there goes back into it; the query glides out to the capsule.
    click(&mut app, &tokens, place, at(4_000));
    assert_eq!(app.clips.field, Some(ClipField::Search));
    let words = |app: &App, ms: u64, fonts: &mut Fonts| {
        let l = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &l, at(ms), &tokens, Theme::Dark, 1.0, fonts);
        scene
            .items
            .iter()
            .find(|i| i.id() == "search text")
            .map(|i| i.bounds().x)
    };
    let start = words(&app, 4_001, &mut fonts).expect("carried from the start");
    let between = words(&app, 4_060, &mut fonts).expect("on its way");
    let end = words(&app, 6_000, &mut fonts).expect("there");
    assert!(
        (start - held.bounds().x).abs() < 1.0,
        "from the Island's place"
    );
    assert!(between < start && between > end, "{start} {between} {end}");
    // The clear empties it, the whole library back; typing goes on.
    let cmds = click(&mut app, &tokens, seek.clear.center(), at(6_100));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)));
    assert_eq!(app.clips.query.text, "");
    assert_eq!(app.clips.order().len(), 5);
    assert_eq!(app.clips.field, Some(ClipField::Search));
    // Escape drops what was typed and gives the Island back.
    step(&mut app, &tokens, Msg::Text("13".into()), at(6_200));
    assert_eq!(app.clips.order().len(), 1);
    step(
        &mut app,
        &tokens,
        Msg::Key(Key::Escape, Mods::default()),
        at(6_300),
    );
    assert_eq!(
        (app.clips.field.clone(), app.clips.query.text.as_str()),
        (None, "")
    );
    assert!(!app.seeking());
    assert!(app.seek_openness(at(6_350)) > 0.0, "it shrinks back");
    assert_eq!(app.seek_openness(at(9_000)), 0.0);
}

/// Ctrl+K and Ctrl+F go into the library's search and out of it with
/// the query kept; without an Island to hold a kept query, the capsule stays.
#[test]
fn ctrl_k_searches_the_library_and_a_kept_query_shows_in_every_arrangement() {
    use glint_app::clips::Field as ClipField;
    use glint_core::config::Arrangement;
    let (mut app, tokens) = with_library();
    let key = |app: &mut App, c: char, ms: u64| {
        step(app, &tokens, Msg::Key(Key::Letter(c), ctrl()), at(ms))
    };
    key(&mut app, 'K', 10);
    assert_eq!(app.clips.field, Some(ClipField::Search));
    assert!(!app.palette.open);
    step(&mut app, &tokens, Msg::Text("12".into()), at(20));
    key(&mut app, 'F', 30);
    assert_eq!(app.clips.field, None, "again, typing ends");
    assert_eq!(app.clips.query.text, "12");
    assert!(app.query_kept());
    app.config.window.arrangement = Arrangement::Docks;
    assert!(app.seek_shows() && !app.query_kept());
    // With a clip open, Ctrl+K is the one question over everything again.
    app.config.window.arrangement = Arrangement::Island;
    let first = app.clips.order()[0];
    let spot = Layout::new(&app, SIZE, &tokens)
        .clips
        .spot(first)
        .expect("shown")
        .rect;
    click(&mut app, &tokens, spot.center(), at(100));
    assert!(app.clips.opened.is_some());
    key(&mut app, 'K', 200);
    assert!(app.palette.open);
    assert!(!app.seek_shows());
}

/// a game's name arriving after the library renames its heading,
/// moves it in A to Z, and finds it by the name shown; its icon stands beside the
/// name, and until one is known a quiet initial does.
#[test]
fn a_game_s_shown_name_and_icon_arrive_after_the_library() {
    use glint_app::identities::Identity;
    use glint_core::config::GameOrder;
    use glint_core::identity::Evidence;
    let (mut app, tokens) = two_games();
    app.clips.prefs.games = GameOrder::AToZ;
    let headings = |app: &App| -> Vec<String> {
        Layout::new(app, SIZE, &tokens)
            .clips
            .headings
            .iter()
            .map(|(h, _, _)| {
                let glint_app::clips_view::Heading::Game(name) = h;
                name.clone()
            })
            .collect()
    };
    assert_eq!(headings(&app), ["Halo", "Roblox"]);
    let mut fonts = Fonts::embedded();
    let drawn = |app: &App, id: &str, fonts: &mut Fonts| {
        let l = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &l, at(1_000), &tokens, Theme::Dark, 1.0, fonts);
        scene.items.iter().filter(|i| i.id() == id).count()
    };
    assert_eq!(
        drawn(&app, "game initial", &mut fonts),
        2,
        "a quiet initial each"
    );
    let picture = glint_ui::scene::Picture {
        key: 7,
        width: 2,
        height: 2,
        bgra: std::sync::Arc::from(vec![255u8; 16]),
    };
    let msg = Msg::Identified(Box::new(Identity {
        game: "Roblox".into(),
        exe: "RobloxPlayerBeta.exe".into(),
        name: "Adventure Roblox".into(),
        evidence: Evidence::Version,
        icon: Some(picture),
    }));
    step(&mut app, &tokens, msg, at(500));
    assert_eq!(
        headings(&app),
        ["Adventure Roblox", "Halo"],
        "A to Z by the name shown"
    );
    assert_eq!(drawn(&app, "game icon", &mut fonts), 1);
    assert_eq!(drawn(&app, "game initial", &mut fonts), 1);
    // Found by the name shown.
    app.clips.query.text = "adventure".into();
    assert_eq!(headings(&app), ["Adventure Roblox"]);
}

/// a card's picture is drawn whatever its pixels: footage that is dark
/// is never taken for a missing thumbnail; only no picture is.
#[test]
fn dark_footage_is_shown_and_only_a_missing_picture_is_a_placeholder() {
    let (mut app, tokens) = with_library();
    let first = app.clips.order()[0];
    let path = app.clips.index.entries[first]
        .thumbnail
        .clone()
        .expect("a thumbnail");
    let black = glint_ui::scene::Picture {
        key: 9,
        width: 16,
        height: 9,
        bgra: std::sync::Arc::from(vec![0u8; 16 * 9 * 4]),
    };
    app.clips.take_thumb(path, Some(black));
    let mut fonts = Fonts::embedded();
    let l = Layout::new(&app, SIZE, &tokens);
    let scene = view(&app, &l, at(1_000), &tokens, Theme::Dark, 1.0, &mut fonts);
    let count = |id: &str| scene.items.iter().filter(|i| i.id() == id).count();
    assert_eq!(count("thumb"), 1, "the dark picture, drawn");
    assert_eq!(count("thumb placeholder"), l.clips.spots.len() - 1);
    // Still being read, the others are the quiet well alone.
    assert_eq!(count("thumb glyph"), 0, "nothing reads as missing yet");
    // One that cannot be read, and one with none made, show Glint's mark; the dark
    // one is still its picture.
    let (second, third) = (app.clips.order()[1], app.clips.order()[2]);
    let unread = app.clips.index.entries[second]
        .thumbnail
        .clone()
        .expect("one");
    app.clips.take_thumb(unread.clone(), None);
    app.clips.index.entries[third].thumbnail = None;
    let l = Layout::new(&app, SIZE, &tokens);
    let scene = view(&app, &l, at(1_000), &tokens, Theme::Dark, 1.0, &mut fonts);
    let count = |id: &str| scene.items.iter().filter(|i| i.id() == id).count();
    assert_eq!(count("thumb"), 1);
    assert_eq!(count("thumb glyph"), 2, "the two with none to show");
    // Read after all: its picture, and no mark.
    let picture = glint_ui::scene::Picture {
        key: 10,
        ..app
            .clips
            .thumbs
            .values()
            .flatten()
            .next()
            .expect("the dark one")
            .clone()
    };
    app.clips.take_thumb(unread, Some(picture));
    let scene = view(&app, &l, at(1_000), &tokens, Theme::Dark, 1.0, &mut fonts);
    let count = |id: &str| scene.items.iter().filter(|i| i.id() == id).count();
    assert_eq!((count("thumb"), count("thumb glyph")), (2, 1));
}

// ---- What leaves animates ----------------------------------------------------------

/// How strongly everything named `id` is drawn at `now`, summed: what is shown and
/// what is going. Drawing records it, as each frame does.
fn light(app: &App, tokens: &Tokens, now: Timestamp, id: &str) -> f64 {
    drawn(app, tokens, now)
        .0
        .iter()
        .filter(|(i, _)| i == id)
        .map(|(_, o)| o)
        .sum()
}

/// The constant tier's longest, in ms.
fn tier(tokens: &Tokens) -> u64 {
    tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64
}

/// Studio's selection let go. The state changes at once: the layout has
/// no lens, so a press where it was goes to what is under it. The picture follows:
/// the lens goes back into its source and the box lets go of it, from where they
/// were drawn, within the constant tier. Chosen again on its way out, it turns back
/// from where it is.
#[test]
fn studio_s_selection_goes_from_where_it_was_takes_no_press_and_turns_back() {
    let (mut app, tokens) = app();
    let mut bare = app.clone();
    bare.studio.selected = None;
    app.studio.selected = Some(1);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(100));
    let lens = Layout::new(&app, SIZE, &tokens)
        .studio
        .lens
        .expect("the lens");
    assert!((light(&app, &tokens, at(1000), "lens") - 1.0).abs() < 1e-6);
    assert!((light(&app, &tokens, at(1000), "selection") - 1.0).abs() < 1e-6);
    app.studio.selected = None;
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(1000));
    let layout = Layout::new(&app, SIZE, &tokens);
    assert!(
        layout.studio.lens.is_none(),
        "no input from the moment it goes"
    );
    let (x, y) = lens.center();
    let under = Layout::new(&bare, SIZE, &tokens).hit(x, y);
    assert_eq!(layout.hit(x, y), under, "a press goes to what is under it");
    let lens_mid = light(&app, &tokens, at(1030), "lens");
    let box_mid = light(&app, &tokens, at(1030), "selection");
    assert!(lens_mid > 0.0 && lens_mid < 1.0, "{lens_mid}");
    assert!(box_mid > 0.0 && box_mid < 1.0, "{box_mid}");
    // Chosen again on its way out: from where it is, no restart.
    app.studio.selected = Some(1);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(1030));
    let back = light(&app, &tokens, at(1031), "lens");
    assert!((back - lens_mid).abs() < 0.05, "{back} {lens_mid}");
    assert!((light(&app, &tokens, at(1600), "lens") - 1.0).abs() < 1e-6);
    // Let go for good: gone within the constant tier, and then nothing moves.
    app.studio.selected = None;
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(2000));
    let gone = at(2000 + tier(&tokens));
    assert_eq!(light(&app, &tokens, gone, "lens"), 0.0);
    assert_eq!(light(&app, &tokens, gone, "selection"), 0.0);
    assert!(!app.animating(&tokens, at(3000)));
}

/// an arrow that cannot act (the front source's "forward", the
/// back one's "back", the first scene's "earlier", the last scene's "later") is
/// drawn faint and is disabled: no hover, so no lift or wash, though its tip still
/// names it; a press on it is refused and reaches nothing under it, so the
/// selection and the popover stay. One that can act lights.
#[test]
fn a_faint_arrow_takes_no_hover_and_refuses_a_press_and_a_live_one_lights() {
    let (mut app, tokens) = app();
    let n = app.studio.profile.sources().len();
    app.studio.selected = Some(n - 1);
    let profile = app.studio.profile.clone();
    let l = Layout::new(&app, SIZE, &tokens);
    let [forward, back, _] = l.studio.tools.expect("the lens's tools");
    assert_eq!(
        l.hit(forward.center().0, forward.center().1),
        Target::Reorder(true)
    );
    step(
        &mut app,
        &tokens,
        Msg::Pointer(forward.center().0, forward.center().1),
        at(100),
    );
    assert_eq!(app.hover, Target::None);
    assert_eq!(light(&app, &tokens, at(2000), "tool hover"), 0.0);
    assert!(
        !rects(&app, &tokens, at(2000), "tooltip").is_empty(),
        "its tip names it"
    );
    assert_eq!(
        step(&mut app, &tokens, Msg::Press, at(2100)),
        [Cmd::Cue(cue::FAILED)]
    );
    step(&mut app, &tokens, Msg::Release, at(2110));
    assert_eq!(app.studio.selected, Some(n - 1));
    assert_eq!(app.studio.profile, profile);
    // The live one lights under the hand.
    step(
        &mut app,
        &tokens,
        Msg::Pointer(back.center().0, back.center().1),
        at(3000),
    );
    assert_eq!(app.hover, Target::Reorder(false));
    assert!(light(&app, &tokens, at(5000), "tool hover") > 0.0);
    // The one scene's popover: neither way can go, and it cannot be removed.
    app.popover = Some(glint_app::app::Popover::Scene);
    let l = Layout::new(&app, SIZE, &tokens);
    let popover = l.studio.popover.as_ref().expect("the scene's popover");
    assert_eq!(app.studio.profile.scenes.len(), 1);
    assert_eq!(popover.scene_tools_live, [false; 3]);
    for r in popover.scene_tools.expect("its tools") {
        let (x, y) = r.center();
        step(&mut app, &tokens, Msg::Pointer(x, y), at(6000));
        assert_eq!(app.hover, Target::None);
        assert_eq!(
            step(&mut app, &tokens, Msg::Press, at(6000)),
            [Cmd::Cue(cue::FAILED)]
        );
        step(&mut app, &tokens, Msg::Release, at(6000));
        assert_eq!(app.popover, Some(glint_app::app::Popover::Scene));
        assert_eq!(app.studio.profile.scenes.len(), 1);
    }
}

/// a strip's exact gain shows only while its fader is looked at or
/// adjusted. At rest there is none. The hand on the fader brings the tag in over the
/// constant tier; held and carried off the meter, it stays; let go away from it, it
/// goes over the same tier. Turned back mid-way, it comes back from where it is. The
/// hand moving to the next fader takes the tag there. With reduced motion it fades
/// in place.
#[test]
fn a_fader_s_exact_gain_shows_while_it_is_looked_at_or_adjusted() {
    let (mut app, tokens) = app();
    let mut calm = app.clone();
    calm.reduced = true;
    let tier = tier(&tokens);
    let l = Layout::new(&app, SIZE, &tokens);
    let (game, mic) = (l.studio.strips[0].axis, l.studio.strips[1].axis);
    let away = (l.canvas.x + 10.0, l.canvas.y + 10.0);
    let tag = |app: &App, ms: u64| light(app, &tokens, at(ms), "strip gain");
    let point = |app: &mut App, (x, y): (f64, f64), ms: u64| {
        step(app, &tokens, Msg::Pointer(x, y), at(ms));
    };
    assert_eq!(tag(&app, 100), 0.0, "at rest, no number");
    // Looked at: it comes.
    point(&mut app, game.center(), 1000);
    assert_eq!(app.gain_shown(), Some(0));
    let coming = tag(&app, 1030);
    assert!(coming > 0.0 && coming < 1.0, "{coming}");
    assert!((tag(&app, 1000 + tier) - 1.0).abs() < 1e-3);
    // Held and carried off the meter: it stays.
    step(&mut app, &tokens, Msg::Press, at(1500));
    point(&mut app, (game.center().0 + 40.0, game.y - 60.0), 1600);
    assert_eq!(app.gain_shown(), Some(0));
    assert!((tag(&app, 1700) - 1.0).abs() < 1e-3);
    // Let go away from it: it goes.
    point(&mut app, away, 2000);
    step(&mut app, &tokens, Msg::Release, at(2000));
    assert_eq!(app.gain_shown(), None);
    let going = tag(&app, 2030);
    assert!(going > 0.0 && going < 1.0, "{going}");
    assert_eq!(tag(&app, 2000 + tier), 0.0);
    // Turned back each way mid-way: from where it is, never from nothing or whole.
    // (Each frame drawn, as the window draws them: what goes is what was drawn.)
    point(&mut app, game.center(), 3000);
    let coming = tag(&app, 3030);
    point(&mut app, away, 3030);
    let turned = tag(&app, 3030);
    assert!((turned - coming).abs() < 0.05, "{coming} {turned}");
    // Its speed kept, it rises a moment more before it turns, then goes.
    let going = tag(&app, 3090);
    assert!(going > 0.0 && going < coming, "{coming} {going}");
    point(&mut app, game.center(), 3090);
    let back = tag(&app, 3091);
    assert!((back - going).abs() < 0.1, "{going} {back}");
    assert!((tag(&app, 3090 + tier) - 1.0).abs() < 1e-3);
    // To the next fader: the tag goes with the hand.
    point(&mut app, mic.center(), 4000);
    assert_eq!(app.gain_shown(), Some(1));
    assert!(
        (tag(&app, 4000 + tier) - 1.0).abs() < 1e-3,
        "one tag, the mic's"
    );
    assert!(!app.animating(&tokens, at(4000 + 4 * tier)));
    // With reduced motion it fades in place: nothing about it moves.
    point(&mut calm, game.center(), 1000);
    let fading = tag(&calm, 1030);
    assert!(fading > 0.0 && fading < 1.0, "{fading}");
    let still = rects(&calm, &tokens, at(1030), "gain tag");
    assert_eq!(still, rects(&calm, &tokens, at(1000 + tier), "gain tag"));
}

// ---- Studio's keyboard ---------------------------------------------------------

/// Tab until the keyboard is on `target`, from `ms` on, a millisecond a key; the
/// time of the last key.
fn tab_to(app: &mut App, tokens: &Tokens, target: Target, ms: u64) -> u64 {
    for n in 0..400 {
        if app.focus.is_some_and(|f| f.same(target)) {
            return ms + n;
        }
        press_key(app, tokens, Key::Tab, Mods::default(), ms + n + 1);
    }
    panic!("the keys never come to {target:?}")
}

/// Studio's keyboard reads its controls as they are laid out. With the
/// sources open, the list's first line along (the game, its video, the fold, the
/// scenes, adding a scene, adding a source), then the rows line by line, each
/// along: a source's row and eye, and a sound's fader, mute, settings and tracks.
/// Then the source selected on the canvas, at its box with its handles, then its
/// lens's controls. Tab walks them, passing a control that cannot act, and round;
/// the ring comes to rest round each as it is drawn.
#[test]
fn studio_s_keyboard_reads_its_controls_in_order_and_rings_each() {
    let (mut app, tokens) = app();
    app.studio.selected = Some(1);
    let l = Layout::new(&app, SIZE, &tokens);
    let s = &l.studio;
    let targets: Vec<Target> = l.order.iter().map(|(_, t)| *t).collect();
    let mut first = vec![
        Target::Chooser,
        Target::Video,
        Target::Shown(Panel::Sources),
    ];
    first.extend(s.scenes[1].segments.iter().map(|(i, _)| Target::Scene(*i)));
    first.extend([Target::AddScene, Target::Plus]);
    assert_eq!(targets[..first.len()], first);
    let middle = |r: &Rect| r.y + r.h / 2.0;
    let canvas = targets
        .iter()
        .position(|t| *t == Target::Canvas)
        .expect("the selection");
    for pair in l.order[..canvas].windows(2) {
        let (a, b) = (pair[0].0, pair[1].0);
        let along = (middle(&a) - middle(&b)).abs() < 1e-6;
        assert!(
            if along {
                b.x > a.x
            } else {
                middle(&b) > middle(&a)
            },
            "{pair:?}"
        );
    }
    for row in &s.rows {
        let i = row.index;
        let at = |t: Target| targets.iter().position(|u| u.same(t));
        assert_eq!(
            at(Target::Eye(i)),
            at(Target::Source(i)).map(|n| n + 1),
            "a row, then its eye"
        );
    }
    for strip in &s.strips {
        let i = strip.index;
        for t in [
            Target::Fader(i, 0.0),
            Target::StripMute(i),
            Target::Strip(i),
        ] {
            assert!(targets[..canvas].iter().any(|u| u.same(t)), "{t:?}");
        }
    }
    assert_eq!(Some(l.order[canvas].0), s.around);
    let lens = &targets[canvas + 1..];
    assert!(lens.iter().any(|t| matches!(t, Target::Opacity(_))));
    assert_eq!(lens.last(), Some(&Target::Remove));
    // Tab walks them all, passing by the front source's way forward, then round.
    let able: Vec<(Rect, Target)> = l
        .order
        .iter()
        .copied()
        .filter(|(_, t)| glint_app::able::can(&app, *t))
        .collect();
    assert!(!able.iter().any(|(_, t)| *t == Target::Reorder(true)));
    let close = |a: Rect, b: Rect| {
        [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)]
            .iter()
            .all(|(p, q)| (p - q).abs() <= 1.0)
    };
    for (n, (r, t)) in able.iter().enumerate() {
        let ms = 1000 * (n as u64 + 1);
        press_key(&mut app, &tokens, Key::Tab, Mods::default(), ms);
        assert!(app.focus.is_some_and(|f| f.same(*t)), "{n}: {t:?}");
        let drawn = rings(&app, &tokens, at(ms + 500));
        assert_eq!(drawn.len(), 1, "{t:?}");
        let (ring, _, opacity) = drawn[0];
        assert!(close(ring, ring_round(*r, &tokens)), "{t:?} {ring:?} {r:?}");
        assert!((opacity - 1.0).abs() < 1e-6, "{t:?} {opacity}");
    }
    let ms = 1000 * (able.len() as u64 + 1);
    press_key(&mut app, &tokens, Key::Tab, Mods::default(), ms);
    assert!(app.focus.is_some_and(|f| f.same(able[0].1)), "round");
    // Closed into the handle: its glyph and meter, then its scenes.
    let (mut shut, _) = closed();
    let l = Layout::new(&shut, SIZE, &tokens);
    let mut handle = vec![Target::Shown(Panel::Sources)];
    handle.extend(
        l.studio.scenes[0]
            .segments
            .iter()
            .map(|(i, _)| Target::Scene(*i)),
    );
    handle.push(Target::AddScene);
    assert_eq!(l.order.iter().map(|(_, t)| *t).collect::<Vec<_>>(), handle);
    press_key(&mut shut, &tokens, Key::Tab, Mods::default(), 100);
    let drawn = rings(&shut, &tokens, at(600));
    assert!(close(drawn[0].0, ring_round(l.studio.opener, &tokens)));
}

/// the arrows move the selected source a nudge, `nudge_fast`
/// with Shift, wherever the keyboard is in Studio but on a slider: on a fader they
/// step its gain a twentieth of its travel, written, and back to as it was; on
/// the lens's opacity, the opacity a twentieth. The source stays put meanwhile.
#[test]
fn studio_s_arrows_move_the_selection_and_step_the_slider_the_keyboard_is_on() {
    let (mut app, tokens) = app();
    app.studio.selected = Some(1);
    let none = Mods::default();
    let shift = Mods {
        shift: true,
        ..none
    };
    let boxed = |app: &App| app.studio.layer_of(1).expect("selected").boxed;
    let (nudge, fast) = (tokens.layout.nudge as f32, tokens.layout.nudge_fast as f32);
    let t = tab_to(&mut app, &tokens, Target::Canvas, 100);
    let was = boxed(&app);
    assert!(!press_key(&mut app, &tokens, Key::Right, none, t + 1).is_empty());
    press_key(&mut app, &tokens, Key::Down, none, t + 2);
    let moved = boxed(&app);
    assert!((moved.x - was.x - nudge).abs() < 1e-3, "{was:?} {moved:?}");
    assert!((moved.y - was.y - nudge).abs() < 1e-3);
    press_key(&mut app, &tokens, Key::Left, shift, t + 3);
    assert!(
        (boxed(&app).x - (moved.x - fast)).abs() < 1e-3,
        "Shift: further"
    );
    // On a source's row they move the selection too.
    let t = tab_to(&mut app, &tokens, Target::Source(0), t + 10);
    let was = boxed(&app);
    press_key(&mut app, &tokens, Key::Up, none, t + 1);
    assert!((boxed(&app).y - (was.y - nudge)).abs() < 1e-3);
    // On a fader: its gain a step up, written, then back; the source stays.
    let t = tab_to(&mut app, &tokens, Target::Fader(0, 0.0), t + 10);
    let (was, gain) = (boxed(&app), app.strips()[0].1.gain);
    assert!(!press_key(&mut app, &tokens, Key::Right, none, t + 1).is_empty());
    let up = app.strips()[0].1.gain;
    let fraction = |g: f32| glint_ui::meter::fader_fraction(g, &tokens);
    assert!(
        (fraction(up) - fraction(gain) - 0.05).abs() < 0.01,
        "{gain} {up}"
    );
    assert_eq!(boxed(&app), was);
    press_key(&mut app, &tokens, Key::Left, none, t + 2);
    assert_eq!(app.strips()[0].1.gain, gain, "back as it was");
    // On the lens's opacity: a twentieth less.
    let t = tab_to(&mut app, &tokens, Target::Opacity(0.0), t + 10);
    let opacity = |app: &App| app.studio.profile.sources()[1].opacity;
    let (was, place) = (opacity(&app), boxed(&app));
    press_key(&mut app, &tokens, Key::Left, none, t + 1);
    assert!((opacity(&app) - (was - 0.05).max(0.0)).abs() < 1e-6);
    assert_eq!(boxed(&app), place);
}

/// a fader's exact gain shows while the keyboard is on it, as
/// while the hand is: it comes over the constant tier as Tab comes to the fader,
/// stays as the arrows step it, and goes over the same tier as Tab leaves.
#[test]
fn a_fader_s_exact_gain_shows_while_the_keyboard_is_on_it() {
    let (mut app, tokens) = app();
    let tier = tier(&tokens);
    let tag = |app: &App, ms: u64| light(app, &tokens, at(ms), "strip gain");
    assert_eq!(tag(&app, 10), 0.0, "at rest, no number");
    let t = tab_to(&mut app, &tokens, Target::Fader(0, 0.0), 100);
    assert_eq!(app.gain_shown(), Some(0));
    let coming = tag(&app, t + 30);
    assert!(coming > 0.0 && coming < 1.0, "{coming}");
    assert!((tag(&app, t + tier) - 1.0).abs() < 1e-3);
    let t = t + 1000;
    press_key(&mut app, &tokens, Key::Right, Mods::default(), t);
    assert_eq!(app.gain_shown(), Some(0));
    assert!((tag(&app, t + 30) - 1.0).abs() < 1e-3, "it stays");
    let t = t + 1000;
    press_key(&mut app, &tokens, Key::Tab, Mods::default(), t);
    assert_eq!(app.gain_shown(), None);
    let going = tag(&app, t + 30);
    assert!(going > 0.0 && going < 1.0, "{going}");
    assert_eq!(tag(&app, t + tier), 0.0);
}

/// Enter presses Studio's control the keyboard is on, as the hand does.
/// A source's row selects it, set down where it is rather than left lifted; its
/// eye hides it and shows it again; the glyph folds the list into its handle, the
/// keyboard kept on the glyph and its ring round it there. Escape lets go of the
/// keyboard first, then of the selection.
#[test]
fn enter_presses_studio_s_control_and_escape_lets_go_of_the_keys_then_the_selection() {
    let (mut app, tokens) = app();
    let none = Mods::default();
    let t = tab_to(&mut app, &tokens, Target::Source(0), 100);
    let cmds = press_key(&mut app, &tokens, Key::Enter, none, t + 1);
    assert_eq!(app.studio.selected, Some(0));
    assert!(cmds.contains(&Cmd::Cue(cue::SELECT)), "{cmds:?}");
    assert!(!app.studio.lifting(), "set down");
    let t = tab_to(&mut app, &tokens, Target::Eye(0), t + 10);
    let shown = |app: &App| app.studio.profile.sources()[0].visible;
    press_key(&mut app, &tokens, Key::Enter, none, t + 1);
    assert!(!shown(&app));
    press_key(&mut app, &tokens, Key::Enter, none, t + 2);
    assert!(shown(&app));
    let t = tab_to(&mut app, &tokens, Target::Shown(Panel::Sources), t + 10);
    press_key(&mut app, &tokens, Key::Enter, none, t + 1);
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(l.studio.list.is_none(), "folded");
    assert_eq!(app.focus, Some(Target::Shown(Panel::Sources)));
    let drawn = rings(&app, &tokens, at(t + 3000));
    assert_eq!(drawn.len(), 1);
    let want = ring_round(l.studio.opener, &tokens);
    assert!(
        (drawn[0].0.x - want.x).abs() < 1.0 && (drawn[0].0.y - want.y).abs() < 1.0,
        "{:?} {want:?}",
        drawn[0]
    );
    press_key(&mut app, &tokens, Key::Escape, none, t + 4000);
    assert_eq!((app.focus, app.studio.selected), (None, Some(0)));
    press_key(&mut app, &tokens, Key::Escape, none, t + 4001);
    assert_eq!(app.studio.selected, None);
}

/// Studio's keys bring what they come to into view
/// and act only on what is shown. In a list longer than its view, Shift+Tab from
/// nowhere comes to its last control and the list glides until it shows whole. On
/// the lens's control, with the selection gone, the lens goes and a key lets go
/// of it rather than pressing it.
#[test]
fn studio_s_keys_bring_a_row_into_view_and_never_act_on_a_control_gone() {
    let (mut app, tokens) = app();
    let more = app.studio.profile.sources()[0].clone();
    for _ in 0..12 {
        app.studio.profile.sources_mut().push(more.clone());
    }
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(
        l.studio.max_scroll() > 0.0,
        "the list is longer than its view"
    );
    let back = Mods {
        shift: true,
        ..Mods::default()
    };
    press_key(&mut app, &tokens, Key::Tab, back, 100);
    let (last, target) = *l.order.last().expect("controls");
    assert!(app.focus.is_some_and(|f| f.same(target)));
    assert!(
        last.y + last.h > l.studio.view.y + l.studio.view.h,
        "out of view"
    );
    assert!(app.animating(&tokens, at(110)), "it glides");
    app.frame(at(3000), &tokens);
    let l = Layout::new(&app, SIZE, &tokens);
    let (r, _) = *l
        .order
        .iter()
        .find(|(_, t)| t.same(target))
        .expect("laid out");
    let v = l.studio.view;
    assert!(
        r.y >= v.y - 1e-6 && r.y + r.h <= v.y + v.h + 1e-6,
        "{r:?} {v:?}"
    );
    // The lens's control, its selection gone: the keys let go of it.
    let (mut app, tokens) = self::app();
    app.studio.selected = Some(1);
    let t = tab_to(&mut app, &tokens, Target::Transform, 100);
    app.studio.selected = None;
    press_key(&mut app, &tokens, Key::Enter, Mods::default(), t + 1);
    assert_eq!((app.focus, app.popover), (None, None));
}

/// The scene as the window shows it at `now`: built, then kept by the hand's springs
/// as the shell keeps every scene (`main.rs`), so what fades through them fades here.
fn shown(app: &mut App, tokens: &Tokens, now: Timestamp) -> Vec<Item> {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, now, tokens, Theme::Dark, 1.0, &mut fonts);
    app.touch
        .keep(&scene.items, layout.regions(), app.hover, now, tokens);
    scene.items
}

/// a routing chip's chosen ground and its number fade in together as the
/// track is chosen and out together as it is not, on the hand's spring,
/// from the frame of the click: never whole for a frame first, the number never a
/// step ahead of its ground. Turned back mid-way, both go back from where they are.
#[test]
fn a_routing_chip_s_ground_and_number_fade_in_and_out_together() {
    let (mut app, tokens) = app();
    let tier = tier(&tokens);
    let strip = Layout::new(&app, SIZE, &tokens).studio.strips[0];
    let k = (1..=4)
        .find(|k| !app.strips()[0].1.routes(*k))
        .expect("a track the game is not in");
    let chip = strip.tracks[usize::from(k) - 1];
    // The chip's ground (its tint, as a share of chosen's) and its number's
    // accent and secondary inks.
    let looks = |app: &mut App, ms: u64| {
        let (mut ground, mut accent, mut plain) = (0.0, 0.0, 0.0);
        for item in shown(app, &tokens, at(ms)) {
            if !chip.holds(&item.bounds(), 1.0) {
                continue;
            }
            match item {
                Item::Fill {
                    id,
                    opacity,
                    stroke,
                    ..
                } if stroke == 0.0 && (id == "chip on" || id == "chosen fading") => {
                    ground += opacity / tokens.look.chosen;
                }
                Item::Text {
                    id: "track",
                    ink: Ink::Accent,
                    opacity,
                    ..
                } => accent += opacity,
                Item::Text {
                    id: "track",
                    ink: Ink::Secondary,
                    opacity,
                    ..
                } => plain += opacity,
                _ => {}
            }
        }
        (ground, accent, plain)
    };
    let toggle = |app: &mut App, ms: u64| {
        click(app, &tokens, chip.center(), at(ms));
    };
    assert_eq!(looks(&mut app, 100), (0.0, 0.0, 1.0));
    // Chosen: from nothing, the number with its ground.
    toggle(&mut app, 1000);
    let (g, a, p) = looks(&mut app, 1000);
    assert!(
        g < 0.05 && a < 0.05 && p > 0.95,
        "never whole first: {g} {a} {p}"
    );
    let (g, a, p) = looks(&mut app, 1030);
    assert!(g > 0.05 && g < 0.95, "{g}");
    assert!(
        (a - g).abs() < 1e-6 && (p - (1.0 - g)).abs() < 1e-6,
        "{g} {a} {p}"
    );
    let (g, a, p) = looks(&mut app, 1000 + 4 * tier);
    assert!(
        g == 1.0 && a == 1.0 && p == 0.0,
        "settled, as it is: {g} {a} {p}"
    );
    // Not chosen: out the same way.
    toggle(&mut app, 2000);
    let (g, a, _) = looks(&mut app, 2000);
    assert!(g > 0.95 && a > 0.95, "{g} {a}");
    let (g, a, p) = looks(&mut app, 2030);
    assert!(g > 0.05 && g < 0.95, "{g}");
    assert!(
        (a - g).abs() < 1e-6 && (p - (1.0 - g)).abs() < 1e-6,
        "{g} {a} {p}"
    );
    assert_eq!(looks(&mut app, 2000 + 4 * tier), (0.0, 0.0, 1.0));
    // Turned back mid-way: back from where it was, with no jump.
    toggle(&mut app, 3000);
    looks(&mut app, 3000);
    let (was, ..) = looks(&mut app, 3030);
    toggle(&mut app, 3030);
    let (g, ..) = looks(&mut app, 3030);
    assert!((g - was).abs() < 0.05, "{g} {was}");
    // Its speed kept, it rises a moment more before it turns, then goes.
    let (g, ..) = looks(&mut app, 3100);
    assert!(g < was, "{g} {was}");
    assert_eq!(looks(&mut app, 3030 + 4 * tier), (0.0, 0.0, 1.0));
}

/// A magnetic snap with a tiny spring; guides fade in and out. Dragged free, the camera follows the hand exactly. Brought
/// within the snap of the canvas's middle, it is on the line at once in the state;
/// in the picture it glides there from where the hand put it within the constant
/// tier, as the guide fades in. Pulled free mid-way, it goes on from where it is
/// drawn by the hand's step and glides to the hand, and the guide turns back from
/// where it is. Let go on the line, the guide fades out, and the app comes to rest.
/// With reduced motion, the snap and its guide are there at once.
#[test]
fn a_snap_takes_the_source_onto_its_line_on_a_tiny_spring_and_its_guide_fades() {
    use glint_core::studio::Guide;
    let (mut app, tokens) = app();
    app.studio.selected = Some(1);
    let calm = {
        let mut calm = app.clone();
        calm.reduced = true;
        calm
    };
    let state = |app: &App| Layout::new(app, SIZE, &tokens).to_screen(app.studio.layers()[1].dest);
    let drawn = |app: &App, ms: u64| rects(app, &tokens, at(ms), "camera off")[0];
    let guide = |app: &App, ms: u64| light(app, &tokens, at(ms), "guide");
    let canvas = Layout::new(&app, SIZE, &tokens).canvas;
    let middle = canvas.x + canvas.w / 2.0;
    let (fw, _) = app.studio.frame();
    let tier = tier(&tokens);
    // Taken by its middle, and dragged free.
    let (x0, y0) = state(&app).center();
    let take = |app: &mut App| {
        step(app, &tokens, Msg::Pointer(x0, y0), at(100));
        step(app, &tokens, Msg::Press, at(100));
        step(app, &tokens, Msg::Pointer(x0 - 200.0, y0 - 37.0), at(200));
    };
    take(&mut app);
    assert!(app.studio.guides.is_empty(), "{:?}", app.studio.guides);
    let free = state(&app);
    assert!(
        (drawn(&app, 200).x - free.x).abs() < 0.5,
        "free, it follows the hand"
    );
    // To 5 px left of the middle: the snap takes it.
    let (x, y) = (x0 - 200.0 + (middle - 5.0) - free.center().0, y0 - 37.0);
    step(&mut app, &tokens, Msg::Pointer(x, y), at(1000));
    assert_eq!(app.studio.guides, vec![Guide::Vertical(fw as f32 / 2.0)]);
    assert!(
        (state(&app).center().0 - middle).abs() < 0.5,
        "on the line at once"
    );
    let on = state(&app).center().0;
    let put = drawn(&app, 1000).center().0;
    assert!(
        (put - (middle - 5.0)).abs() < 0.5,
        "drawn where the hand put it: {put}"
    );
    let mid = drawn(&app, 1030).center().0;
    assert!(mid > middle - 5.0 && mid < middle, "{mid}");
    // Within the spring's 2% of the 5 px it travels by the tier's end.
    let end = drawn(&app, 1000 + tier).center().0;
    assert!((end - on).abs() < 0.11, "{end} {on}");
    let lit = guide(&app, 1030);
    assert!(lit > 0.0 && lit < 1.0, "{lit}");
    assert!((guide(&app, 1000 + tier) - 1.0).abs() < 0.02);
    // Pulled free mid-way: on from where it is drawn, by the hand's step.
    step(&mut app, &tokens, Msg::Pointer(x - 60.0, y), at(1030));
    assert!(app.studio.guides.is_empty());
    let moved = drawn(&app, 1030).center().0 - mid;
    assert!((moved + 60.0).abs() < 0.5, "{moved}");
    assert!(
        (guide(&app, 1031) - lit).abs() < 0.1,
        "the guide turns back from where it is"
    );
    let free = state(&app);
    assert!((drawn(&app, 1030 + tier).x - free.x).abs() < 0.11);
    assert!(guide(&app, 1030 + tier).abs() < 0.02);
    // On the line again and let go there: the guide fades out; then all rests.
    step(&mut app, &tokens, Msg::Pointer(x, y), at(2000));
    step(&mut app, &tokens, Msg::Release, at(2500));
    let going = guide(&app, 2530);
    assert!(going > 0.0 && going < 1.0, "{going}");
    assert!(guide(&app, 2500 + tier).abs() < 0.02);
    assert_eq!(guide(&app, 3000), 0.0, "forgotten at rest");
    assert!((drawn(&app, 2500 + tier).center().0 - on).abs() < 0.11);
    assert!(!app.animating(&tokens, at(4000)));
    // With reduced motion, at once.
    let mut calm = calm;
    take(&mut calm);
    step(&mut calm, &tokens, Msg::Pointer(x, y), at(1000));
    assert!((drawn(&calm, 1000).center().0 - on).abs() < 0.11);
    assert!((guide(&calm, 1000) - 1.0).abs() < 1e-3);
}

/// the lens, the Transform popover opened from it and the Turn menu
/// opened from that are one family. Their source let go (as a scene stepped or the
/// service's copy without it lets go of it), all of them go at once in the state and
/// the layout, and in the picture each from where it was, none snapping, within the
/// constant tier. Chosen again on the way out, the lens and the box turn back from
/// where they are; the popover stays shut until it is asked for.
#[test]
fn a_lens_s_popover_and_its_menu_go_with_the_lens_from_where_they_are() {
    use glint_app::app::Popover;
    use glint_app::field::Field;
    let (mut app, tokens) = app();
    app.studio.selected = Some(1);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(100));
    let l = Layout::new(&app, SIZE, &tokens);
    let button = l.studio.transform.expect("its transform button");
    click(&mut app, &tokens, button.center(), at(200));
    assert_eq!(app.popover, Some(Popover::Transform));
    let turn = Layout::new(&app, SIZE, &tokens)
        .studio
        .field(Field::Turn)
        .expect("its turn");
    // Its chevron opens its menu.
    let chevron = (turn.x + turn.w - turn.h / 2.0, turn.y + turn.h / 2.0);
    click(&mut app, &tokens, chevron, at(300));
    assert!(app.menu.is_some(), "the turn's menu");
    let family = ["lens", "selection", "popover", "menu"];
    for id in family {
        let k = light(&app, &tokens, at(1500), id);
        assert!((k - 1.0).abs() < 1e-3, "{id} {k}");
    }
    // Let go: everything at once in the state and the layout.
    app.studio.selected = None;
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(2000));
    assert!(app.popover.is_none() && app.menu.is_none());
    let l = Layout::new(&app, SIZE, &tokens);
    assert!(l.studio.lens.is_none() && l.studio.popover.is_none() && l.menu.is_none());
    // In the picture, each goes from where it was.
    let going = family.map(|id| light(&app, &tokens, at(2030), id));
    for (id, k) in family.iter().zip(going) {
        assert!(k > 0.0 && k < 1.0, "{id} snapped: {k}");
    }
    // Chosen again on the way out: the lens turns back from where it is; the
    // popover and its menu keep going.
    app.studio.selected = Some(1);
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(2030));
    let back = light(&app, &tokens, at(2031), "lens");
    assert!((back - going[0]).abs() < 0.05, "{back} {}", going[0]);
    assert!(app.popover.is_none() && app.menu.is_none());
    assert!((light(&app, &tokens, at(2600), "lens") - 1.0).abs() < 1e-3);
    assert_eq!(light(&app, &tokens, at(2600), "popover"), 0.0);
    // Let go for good: all gone within the constant tier, and then nothing moves.
    app.studio.selected = None;
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(3000));
    let gone = at(3000 + tier(&tokens));
    for id in family {
        assert_eq!(light(&app, &tokens, gone, id), 0.0, "{id}");
    }
    assert!(!app.animating(&tokens, at(4000)));
}

/// the popovers the lens opens keep clear of their source: the Transform
/// popover opens beside the camera rather than over it, and the Turn menu dropped
/// from it covers neither the camera nor the lens.
#[test]
fn the_lens_s_popover_and_its_menu_open_clear_of_the_source() {
    use glint_app::field::Field;
    let (mut app, tokens) = app();
    app.studio.selected = Some(1);
    let l = Layout::new(&app, SIZE, &tokens);
    let (lens, around) = (
        l.studio.lens.expect("lens"),
        l.studio.around.expect("source"),
    );
    assert!(!lens.meets(&around), "{lens:?} {around:?}");
    click(
        &mut app,
        &tokens,
        l.studio.transform.expect("button").center(),
        at(1),
    );
    let l = Layout::new(&app, SIZE, &tokens);
    let pop = l.studio.popover.as_ref().expect("open").rect;
    assert!(!pop.meets(&around) && !pop.meets(&lens), "{pop:?}");
    let turn = l.studio.field(Field::Turn).expect("its turn");
    let chevron = (turn.x + turn.w - turn.h / 2.0, turn.y + turn.h / 2.0);
    click(&mut app, &tokens, chevron, at(2));
    let menu = Layout::new(&app, SIZE, &tokens)
        .menu
        .expect("its menu")
        .rect;
    assert!(!menu.meets(&around) && !menu.meets(&lens), "{menu:?}");
}

/// a field's menu put away goes back into its field from where it was,
/// faster than it came; it takes no press as it goes; opened again on its way out it
/// turns back from where it is. Opened from the keys, it comes faster.
#[test]
fn a_field_s_menu_goes_back_into_its_field_faster_than_it_came_and_turns_back() {
    use glint_app::field::Field;
    let (mut app, tokens) = system();
    let none = Mods::default();
    let field = place(&mut app, &tokens, Target::Field(Field::Clean));
    let bare = app.clone();
    click(&mut app, &tokens, field, at(1000));
    let open = Layout::new(&app, SIZE, &tokens).menu.expect("open");
    let coming = light(&app, &tokens, at(1040), "menu");
    assert!(coming > 0.0 && coming < 1.0, "{coming}");
    assert!((light(&app, &tokens, at(1400), "menu") - 1.0).abs() < 1e-3);
    // Put away: at once in the state and the layout.
    press_key(&mut app, &tokens, Key::Escape, none, 1500);
    assert!(app.menu.is_none());
    let layout = Layout::new(&app, SIZE, &tokens);
    assert!(layout.menu.is_none());
    let (x, y) = open.items[2].center();
    let under = Layout::new(&bare, SIZE, &tokens).hit(x, y);
    assert_eq!(layout.hit(x, y), under, "a press goes to what is under it");
    // In the picture it goes, faster than it came.
    let going = light(&app, &tokens, at(1540), "menu");
    assert!(going > 0.0 && 1.0 - going > coming, "{going} {coming}");
    // Opened again on its way out: from where it is.
    click(&mut app, &tokens, field, at(1540));
    assert!(app.menu.is_some());
    let back = light(&app, &tokens, at(1541), "menu");
    assert!((back - going).abs() < 0.05, "{back} {going}");
    assert!((light(&app, &tokens, at(1900), "menu") - 1.0).abs() < 1e-3);
    press_key(&mut app, &tokens, Key::Escape, none, 2000);
    assert_eq!(light(&app, &tokens, at(2000 + tier(&tokens)), "menu"), 0.0);
    assert!(!app.animating(&tokens, at(3000)));
    // From the keys: faster.
    app.focus = Some(Target::Field(Field::Clean));
    press_key(&mut app, &tokens, Key::Space, none, 4000);
    assert!(app.menu.is_some());
    let keyed = light(&app, &tokens, at(4040), "menu");
    assert!(keyed > coming, "{keyed} {coming}");
}

/// a settings page left goes from where it was, under the page come in;
/// pages stepped through quickly leave nothing behind once they have gone, and the
/// app comes to rest.
#[test]
fn a_page_left_goes_under_the_one_come_and_quick_steps_leave_nothing() {
    let (mut app, tokens) = system();
    let cards = |app: &App, now| rects(app, &tokens, now, "card").len();
    let video = place(&mut app, &tokens, Target::Page(Page::Video));
    app.system.page = Page::General;
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(900));
    let general = cards(&app, at(1000));
    click(&mut app, &tokens, video, at(1000));
    assert_eq!(app.system.page, Page::Video);
    let own = Layout::new(&app, SIZE, &tokens).system.cards.len();
    assert_eq!(cards(&app, at(1030)), own + general, "the page left, going");
    let gone = 1000 + tier(&tokens);
    assert_eq!(cards(&app, at(gone)), own);
    // Quick steps through the pages, each drawn as it is left.
    let mut ms = 2000;
    for page in [Page::Encoder, Page::Audio, Page::General, Page::Video] {
        let at_px = place(&mut app, &tokens, Target::Page(page));
        app.system.page = Page::Video;
        click(&mut app, &tokens, at_px, at(ms));
        cards(&app, at(ms + 15));
        ms += 20;
    }
    let own = Layout::new(&app, SIZE, &tokens).system.cards.len();
    assert_eq!(cards(&app, at(ms + tier(&tokens))), own);
    assert!(!app.animating(&tokens, at(ms + 2000)));
}

/// a page's name is part of the page. Stepped to another page, the new
/// name rises in with the first card as the old one fades from where it was; turned
/// back midway, the name come back arrives again over the one going, and at rest
/// one name shows, whole, and nothing moves.
#[test]
fn a_page_s_name_comes_and_goes_with_its_page_both_ways() {
    let (mut app, tokens) = system();
    let names = |app: &App, now| -> Vec<(String, f64)> {
        let mut fonts = Fonts::embedded();
        let layout = Layout::new(app, SIZE, &tokens);
        let scene = view(app, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
        scene
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Text {
                    id: "page title",
                    run,
                    opacity,
                    ..
                } => Some((run.text.clone(), *opacity)),
                _ => None,
            })
            .collect()
    };
    let strength = |shown: &[(String, f64)], name: &str| {
        shown.iter().find(|(n, _)| n == name).map(|(_, o)| *o)
    };
    let midway = |o: Option<f64>| o.is_some_and(|o| o > 0.0 && o < 1.0);
    let entry = |app: &App, page: Page| {
        let l = Layout::new(app, SIZE, &tokens);
        let found = l.system.pages.iter().find(|(p, _)| *p == page);
        found.map(|(_, r)| r.center()).expect("listed")
    };
    step(&mut app, &tokens, Msg::Pointer(1.0, 1.0), at(900));
    assert_eq!(names(&app, at(1000)), [("General".to_owned(), 1.0)]);
    let video = entry(&app, Page::Video);
    click(&mut app, &tokens, video, at(1000));
    let shown = names(&app, at(1040));
    assert!(midway(strength(&shown, "General")), "{shown:?}");
    assert!(midway(strength(&shown, "Video")), "{shown:?}");
    // Turned back midway: General comes again, Video goes from where it was.
    let general = entry(&app, Page::General);
    click(&mut app, &tokens, general, at(1060));
    assert_eq!(app.system.page, Page::General, "at once");
    let shown = names(&app, at(1090));
    assert!(midway(strength(&shown, "General")), "{shown:?}");
    assert!(midway(strength(&shown, "Video")), "{shown:?}");
    assert_eq!(names(&app, at(2000)), [("General".to_owned(), 1.0)]);
    assert!(!app.animating(&tokens, at(3000)));
}

/// the keys move the chosen card on: the card come to has its lens and
/// edge at once, the card left lets go of them as hover does, and
/// only the chosen card's lens takes presses.
#[test]
fn the_card_the_keys_left_lets_go_of_its_lens_as_the_next_has_it_at_once() {
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    press_key(&mut app, &tokens, Key::Right, none, 1000);
    let first = app.clips.selected.clone().expect("chosen");
    assert_eq!(app.chosen_lens.at(&first, at(1000)), Some(1.0), "at once");
    press_key(&mut app, &tokens, Key::Right, none, 2000);
    let second = app.clips.selected.clone().expect("chosen");
    assert_ne!(first, second);
    assert_eq!(app.chosen_lens.at(&second, at(2000)), Some(1.0));
    assert_eq!(app.marked.at(&second, at(2000)), Some(1.0));
    for springs in [&app.chosen_lens, &app.marked] {
        let left = springs.at(&first, at(2030)).unwrap_or(0.0);
        assert!(left > 0.0 && left < 1.0, "{left}");
        let gone = springs.at(&first, at(2000 + tier(&tokens))).unwrap_or(0.0);
        assert!(gone.abs() < 0.02, "{gone}");
    }
    let lens = Layout::new(&app, SIZE, &tokens)
        .clips
        .lens
        .expect("its lens");
    assert_eq!(app.clips.index.entries[lens.entry].id, second);
    assert!(!app.animating(&tokens, at(4000)));
}

/// the undo toast taken back goes from where it was.
#[test]
fn the_toast_taken_back_goes_from_where_it_was() {
    let (mut app, tokens) = with_library();
    let none = Mods::default();
    press_key(&mut app, &tokens, Key::Right, none, 1000);
    press_key(&mut app, &tokens, Key::Delete, none, 1100);
    assert!(app.clips.toast.is_some());
    assert!((light(&app, &tokens, at(1600), "toast") - 1.0).abs() < 1e-6);
    press_key(&mut app, &tokens, Key::Letter('Z'), ctrl(), 1700);
    assert!(app.clips.toast.is_none(), "taken back at once");
    let going = light(&app, &tokens, at(1730), "toast");
    assert!(going > 0.0 && going < 1.0, "{going}");
    assert_eq!(light(&app, &tokens, at(1700 + tier(&tokens)), "toast"), 0.0);
}

/// The editor cut in three, 0 to 2 s, then a second's gap, 2 to 6 s and 6 to 10 s
/// of the clip, paused at 3 s: the second piece's head.
fn cut_in_three() -> (App, Tokens) {
    use glint_core::edits::{EditList, Piece};
    let piece = |gap: u64, from: u64, to: u64| Piece {
        gap_us: gap * 1_000_000,
        from_us: from * 1_000_000,
        to_us: to * 1_000_000,
        ..Default::default()
    };
    let mut edits = EditList::new("x", 10_000_000, 2);
    edits.pieces = vec![piece(0, 0, 2), piece(1, 2, 6), piece(0, 6, 10)];
    let (app, tokens, _) = editing(Some(edits));
    (app, tokens)
}

/// What the readout on the ruler says at `ms`.
fn readout_words(app: &App, tokens: &Tokens, ms: u64) -> Vec<String> {
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(app, SIZE, tokens);
    let scene = view(app, &layout, at(ms), tokens, Theme::Dark, 1.0, &mut fonts);
    scene
        .items
        .iter()
        .filter_map(|i| match i {
            Item::Text { id, run, .. } if *id == "readout time" => Some(run.text.clone()),
            _ => None,
        })
        .collect()
}

/// the timeline's ruler scrubs as the lanes do; while the hand drags the
/// playhead its time shows on the ruler, to the hundredth, following the hand in
/// the same frame. The readout comes on the mark's spring and goes, once let go,
/// from where it was on the leave spring; pressed again on its way out it turns
/// back from where it is; at rest nothing moves.
#[test]
fn a_scrub_shows_its_time_on_the_ruler_and_the_time_goes_when_let_go() {
    let (mut app, tokens) = cut_in_three();
    let p = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("player");
    assert!(
        p.ruler.h > 0.0 && p.ruler.y < p.film.y,
        "the ruler over the lanes"
    );
    let e = app.editor.as_ref().expect("editor");
    let x = e.x_of(4_500_000, p.film);
    let y = p.ruler.y + p.ruler.h / 2.0;
    assert_eq!(light(&app, &tokens, at(900), "readout"), 0.0);
    step(&mut app, &tokens, Msg::Pointer(x, y), at(1000));
    step(&mut app, &tokens, Msg::Press, at(1000));
    // The playhead is there at once.
    let position = app.playback.transport.position(at(1000)).as_micros() as u64;
    assert!(position.abs_diff(4_500_000) < 40_000, "{position}");
    let coming = light(&app, &tokens, at(1010), "readout");
    assert!(coming > 0.0 && coming < 1.0, "{coming}");
    let whole = light(&app, &tokens, at(1000 + tier(&tokens)), "readout");
    assert!((whole - 1.0).abs() < 1e-6, "{whole}");
    assert_eq!(
        readout_words(&app, &tokens, 1300),
        [glint_core::ruler::readout(position)]
    );
    // It follows the hand in the same frame.
    let to = app.editor.as_ref().expect("editor").x_of(8_250_000, p.film);
    step(&mut app, &tokens, Msg::Pointer(to, y), at(1300));
    // Beside the playhead's head, never over it.
    let pill = rects(&app, &tokens, at(1300), "readout")[0];
    let s = &tokens.space;
    let ends = (p.ruler.x, p.ruler.x + p.ruler.w);
    let beside = glint_core::ruler::beside(to, pill.w, (s.md, s.xs), ends);
    assert!((pill.x - beside).abs() < 1.0, "{pill:?} {to}");
    assert!(
        pill.x >= to + s.md / 2.0 || pill.x + pill.w <= to - s.md / 2.0,
        "{pill:?} covers the head at {to}"
    );
    let now = app.playback.transport.position(at(1300)).as_micros() as u64;
    assert_eq!(
        readout_words(&app, &tokens, 1300),
        [glint_core::ruler::readout(now)]
    );
    // Let go: the state has no readout at once; the picture goes from where it was.
    step(&mut app, &tokens, Msg::Release, at(1500));
    assert_eq!(app.dragged_at(at(1500)), None);
    let going = light(&app, &tokens, at(1520), "readout");
    assert!(going > 0.0 && going < 1.0, "{going}");
    // Pressed again on its way out: from where it is.
    step(&mut app, &tokens, Msg::Press, at(1520));
    let back = light(&app, &tokens, at(1521), "readout");
    assert!((back - going).abs() < 0.05, "{back} {going}");
    let again = light(&app, &tokens, at(1520 + tier(&tokens)), "readout");
    assert!((again - 1.0).abs() < 1e-6, "{again}");
    step(&mut app, &tokens, Msg::Release, at(2000));
    let gone = light(&app, &tokens, at(2000 + tier(&tokens)), "readout");
    assert_eq!(gone, 0.0);
    assert!(!app.animating(&tokens, at(3000)));
}

/// the selected piece's trim handles. Under the hand one widens as a
/// slider's bar does, and the pointer says the edge moves; left mid-way and come
/// back to, it turns from where it is. Held, wider still, and the edge follows the
/// hand at once, holding to the piece before's end with its guide and its time on
/// the ruler. Let go, it is one undo step, and the handle settles back from
/// wherever it is.
#[test]
fn a_trim_handle_widens_to_the_hand_and_its_edge_holds_with_a_guide() {
    let (mut app, tokens) = cut_in_three();
    let film = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("player")
        .film;
    let middle = app.editor.as_ref().expect("editor").x_of(5_000_000, film);
    click(&mut app, &tokens, (middle, film.y + film.h / 2.0), at(10));
    assert_eq!(app.editor.as_ref().expect("editor").selection(), Some(1));
    let trims = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("player")
        .trims;
    assert_eq!(trims.len(), 2, "a handle at each edge");
    let (_, head) = trims[0];
    let width = |app: &App, ms: u64| -> f64 {
        let r = rects(app, &tokens, at(ms), "trim");
        assert_eq!(r.len(), 2, "both handles drawn");
        r[0].w
    };
    let rest = width(&app, 500);
    assert!((rest - tokens.layout.trim).abs() < 1e-6, "{rest}");
    // Under the hand: it widens on the touch spring, and the pointer says so.
    let (x, y) = head.center();
    step(&mut app, &tokens, Msg::Pointer(x, y), at(1000));
    assert_eq!(app.hover, Target::Trim(false));
    let layout = Layout::new(&app, SIZE, &tokens);
    assert_eq!(
        glint_app::pointer::shape(&app, &layout, &tokens),
        glint_app::pointer::Shape::ResizeEw
    );
    let growing = width(&app, 1030);
    let hover = width(&app, 1000 + 2 * tier(&tokens));
    assert!(
        rest < growing && growing < hover,
        "{rest} {growing} {hover}"
    );
    // Left mid-way and come back to: from where it is.
    step(&mut app, &tokens, Msg::Pointer(x, film.y - 60.0), at(2000));
    let leaving = width(&app, 2030);
    assert!(leaving < hover && leaving > rest, "{leaving}");
    step(&mut app, &tokens, Msg::Pointer(x, y), at(2030));
    assert!((width(&app, 2031) - leaving).abs() < 0.5);
    // Held: wider still, and the head follows the hand back over its gap, holding
    // to the first piece's end.
    step(&mut app, &tokens, Msg::Press, at(3000));
    assert!(app.editor.as_ref().expect("editor").drag.is_some());
    let to = app.editor.as_ref().expect("editor").x_of(2_000_000, film) + tokens.layout.snap / 2.0;
    step(&mut app, &tokens, Msg::Pointer(to, y), at(3010));
    let e = app.editor.as_ref().expect("editor");
    assert_eq!(e.edits().spans()[1].start, 2_000_000, "the edge, at once");
    assert_eq!(app.dragged_at(at(3010)), Some((2_000_000, true)));
    assert_eq!(rects(&app, &tokens, at(3010), "readout").len(), 1);
    let held = width(&app, 3000 + 2 * tier(&tokens));
    assert!(held > hover, "{held} {hover}");
    // Let go: one undo step, saved; the handle settles back to rest.
    let cmds = step(&mut app, &tokens, Msg::Release, at(3500));
    assert_eq!(saved(&cmds).len(), 1);
    step(&mut app, &tokens, Msg::Pointer(x, film.y - 60.0), at(3500));
    let settling = width(&app, 3530);
    assert!(settling < held && settling > rest, "{settling}");
    let back = width(&app, 5000);
    assert!((back - rest).abs() < 1e-3, "{back} {rest}");
    assert!(!app.animating(&tokens, at(5000)));
}

/// A trim handle's drag is the hand's: Enter on a focused one began a
/// trim that a later press on the timeline carried out and saved. Now Enter does
/// nothing there, the arrows move its edge a frame, one undo step each (a step it
/// cannot take refused), and no key leaves a drag begun.
#[test]
fn the_keys_move_a_trim_handle_a_frame_and_never_leave_a_drag_begun() {
    let (mut app, tokens) = cut_in_three();
    let none = Mods::default();
    let film = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("player")
        .film;
    let x_of = |app: &App, us: u64| app.editor.as_ref().expect("editor").x_of(us, film);
    let y = film.y + film.h / 2.0;
    let x = x_of(&app, 5_000_000);
    click(&mut app, &tokens, (x, y), at(10));
    assert_eq!(app.editor.as_ref().expect("editor").selection(), Some(1));
    let mut n = 0;
    while app.focus != Some(Target::Trim(false)) && n < 200 {
        key(&mut app, &tokens, Key::Tab, none, at(20 + n));
        n += 1;
    }
    assert_eq!(
        app.focus,
        Some(Target::Trim(false)),
        "the head is in the order"
    );
    let before = app.editor.as_ref().expect("editor").edits().clone();
    // Enter: nothing, and nothing begun.
    assert!(key(&mut app, &tokens, Key::Enter, none, at(300)).is_empty());
    assert!(app.editor.as_ref().expect("editor").drag.is_none());
    // A press on the timeline away from the piece then only scrubs: no trim, no save.
    let (from, to) = (x_of(&app, 1_000_000), x_of(&app, 1_500_000));
    step(&mut app, &tokens, Msg::Pointer(from, y), at(400));
    step(&mut app, &tokens, Msg::Press, at(401));
    step(&mut app, &tokens, Msg::Pointer(to, y), at(402));
    let cmds = step(&mut app, &tokens, Msg::Release, at(403));
    assert!(saved(&cmds).is_empty(), "{cmds:?}");
    assert_eq!(app.editor.as_ref().expect("editor").edits(), &before);
    // Back on the second piece's head: the arrows move its edge a frame each.
    let x = x_of(&app, 5_000_000);
    click(&mut app, &tokens, (x, y), at(500));
    app.focus = Some(Target::Trim(false));
    let frame = app.editor.as_ref().expect("editor").grid.frame_us();
    let start = |app: &App| app.editor.as_ref().expect("editor").edits().spans()[1].start;
    let was = start(&app);
    let cmds = key(&mut app, &tokens, Key::Right, none, at(510));
    assert_eq!(saved(&cmds).len(), 1, "one step, saved");
    assert_eq!(start(&app), was + frame);
    key(&mut app, &tokens, Key::Left, none, at(520));
    key(&mut app, &tokens, Key::Left, none, at(530));
    assert_eq!(start(&app), was - frame, "into the gap before it");
    assert!(app.editor.as_ref().expect("editor").drag.is_none());
    // The tail: no gap after it, so later is refused.
    app.focus = Some(Target::Trim(true));
    assert_eq!(
        key(&mut app, &tokens, Key::Right, none, at(540)),
        [Cmd::Cue(cue::FAILED)]
    );
    // Ctrl+Z takes each step back.
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    for n in 0..3 {
        key(&mut app, &tokens, Key::Letter('Z'), ctrl, at(550 + n));
    }
    assert_eq!(app.editor.as_ref().expect("editor").edits(), &before);
}

/// a disabled control is one thing everywhere. Undo with nothing done is
/// faded where it is; the hand on it lights and lifts nothing, though its tip still
/// names it; a press or Enter on it is refused with the failed cue and nothing
/// changes; Tab passes it by. Once there is something to undo, it lights under the
/// still hand at once; undone back to nothing, it lets go of the hand again.
#[test]
fn a_disabled_control_lights_nothing_refuses_a_press_and_the_keys_pass_it_by() {
    use glint_app::editor::Tool;
    let (mut app, tokens, _) = editing(None);
    let none = Mods::default();
    let undo = region(&app, &tokens, Target::Tool(Tool::Undo));
    let fresh = app.editor.as_ref().expect("editor").edits().clone();
    step(&mut app, &tokens, Msg::Pointer(undo.0, undo.1), at(10));
    assert_eq!(app.hover, Target::None);
    assert!(
        !rects(&app, &tokens, at(3000), "tooltip").is_empty(),
        "its tip names it"
    );
    assert_eq!(
        step(&mut app, &tokens, Msg::Press, at(3010)),
        [Cmd::Cue(cue::FAILED)]
    );
    assert!(app.pressed.is_none(), "nothing gives under the hand");
    assert!(saved(&step(&mut app, &tokens, Msg::Release, at(3020))).is_empty());
    assert_eq!(app.editor.as_ref().expect("editor").edits(), &fresh);
    // Round the whole order: the keys never land on undo or redo.
    app.focus = None;
    let n = Layout::new(&app, SIZE, &tokens).order.len();
    for k in 0..=n as u64 {
        key(&mut app, &tokens, Key::Tab, none, at(3100 + k));
        assert!(
            !matches!(app.focus, Some(Target::Tool(Tool::Undo | Tool::Redo))),
            "{:?}",
            app.focus
        );
    }
    // Put there all the same (it turned disabled under the ring): Enter is refused.
    app.focus = Some(Target::Tool(Tool::Undo));
    assert_eq!(
        key(&mut app, &tokens, Key::Enter, none, at(3500)),
        [Cmd::Cue(cue::FAILED)]
    );
    app.focus = None;
    // A cut: undo can act, and lights under the still hand.
    let cut = saved(&key(&mut app, &tokens, Key::Letter('C'), none, at(4000)));
    assert_eq!(cut.len(), 1);
    assert_eq!(app.hover, Target::Tool(Tool::Undo));
    let cmds = click(&mut app, &tokens, undo, at(4100));
    assert_eq!(saved(&cmds), [fresh]);
    // Nothing left to undo: it lets go of the hand, and redo can act.
    assert_eq!(app.hover, Target::None);
    let redo = region(&app, &tokens, Target::Tool(Tool::Redo));
    step(&mut app, &tokens, Msg::Pointer(redo.0, redo.1), at(4200));
    assert_eq!(app.hover, Target::Tool(Tool::Redo));
}

/// the export panel open as the page changes is closed at once in the
/// state, so nothing of it takes a press, and its picture goes from where it was on
/// the leave spring, within the constant tier, rather than vanishing. Opened again
/// while it goes, the new one comes on its own spring from its button with no jump,
/// and at rest the one that went has left nothing.
#[test]
fn the_export_panel_goes_from_where_it_was_when_the_page_changes() {
    let (mut app, tokens, _) = editing(None);
    let button = place(&mut app, &tokens, Target::ExportPanel);
    click(&mut app, &tokens, button, at(100));
    assert!(app.editor.as_ref().expect("editor").panel);
    let whole = light(&app, &tokens, at(1000), "export panel");
    assert!((whole - 1.0).abs() < 1e-6, "{whole}");
    // Away to Studio: closed at once; its picture goes from where it was.
    step(&mut app, &tokens, Msg::Key(Key::Digit(1), ctrl()), at(2000));
    assert_eq!(app.tab, Tab::Studio);
    assert!(!app.editor.as_ref().expect("editor").panel);
    let going = light(&app, &tokens, at(2020), "export panel");
    assert!(going > 0.0 && going < 1.0, "{going}");
    let gone = light(&app, &tokens, at(2000 + tier(&tokens)), "export panel");
    assert_eq!(gone, 0.0);
    // Back, opened, away and back, and opened again while the last one goes: no
    // jump, and the new one comes.
    step(&mut app, &tokens, Msg::Key(Key::Digit(2), ctrl()), at(3000));
    let button = place(&mut app, &tokens, Target::ExportPanel);
    click(&mut app, &tokens, button, at(3000));
    assert!((light(&app, &tokens, at(3900), "export panel") - 1.0).abs() < 1e-6);
    step(&mut app, &tokens, Msg::Key(Key::Digit(1), ctrl()), at(4000));
    step(&mut app, &tokens, Msg::Key(Key::Digit(2), ctrl()), at(4010));
    let before = light(&app, &tokens, at(4020), "export panel");
    assert!(before > 0.0 && before < 1.0, "{before}");
    click(&mut app, &tokens, button, at(4020));
    let after = light(&app, &tokens, at(4021), "export panel");
    assert!((after - before).abs() < 0.1, "{before} {after}");
    let back = light(&app, &tokens, at(5000), "export panel");
    assert!((back - 1.0).abs() < 1e-6, "{back}");
    assert!(!app.animating(&tokens, at(7000)));
}

/// a cut's transition menu open as the page changes closes at once in
/// the state and goes from where it was, rather than vanishing; back on Clips it is
/// not open again.
#[test]
fn a_transition_menu_goes_from_where_it_was_when_the_page_changes() {
    use glint_app::editor::Knob;
    use glint_core::edits::{EditList, Piece};
    let piece = |from: u64, to: u64| Piece {
        gap_us: 0,
        from_us: from * 1_000_000,
        to_us: to * 1_000_000,
        ..Default::default()
    };
    let mut edits = EditList::new("x", 10_000_000, 2);
    edits.pieces = vec![piece(0, 2), piece(2, 10)];
    let (mut app, tokens, _) = editing(Some(edits));
    let here = Layout::new(&app, SIZE, &tokens)
        .clips
        .player
        .expect("player")
        .knobs
        .iter()
        .find(|(k, _)| {
            *k == Knob {
                piece: 1,
                out: false,
            }
        })
        .map(|(_, r)| r.center())
        .expect("its knob");
    click(&mut app, &tokens, here, at(100));
    let whole = light(&app, &tokens, at(1000), "transition menu");
    assert!((whole - 1.0).abs() < 1e-6, "{whole}");
    step(&mut app, &tokens, Msg::Key(Key::Digit(1), ctrl()), at(2000));
    assert!(app.editor.as_ref().expect("editor").knob.is_none());
    let going = light(&app, &tokens, at(2020), "transition menu");
    assert!(going > 0.0 && going < 1.0, "{going}");
    let gone = light(&app, &tokens, at(2000 + tier(&tokens)), "transition menu");
    assert_eq!(gone, 0.0);
    step(&mut app, &tokens, Msg::Key(Key::Digit(2), ctrl()), at(3000));
    assert_eq!(light(&app, &tokens, at(4000), "transition menu"), 0.0);
    assert!(!app.animating(&tokens, at(6000)));
}
