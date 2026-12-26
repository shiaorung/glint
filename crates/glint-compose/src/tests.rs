use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use glint_capture::apart::Apart;
use glint_capture::{CaptureError, CaptureSource, Frame};
use glint_core::clock::{FakeClock, Timestamp};
use glint_core::media::Bgra;
use glint_core::scene::{Anchor, Border, Kind, Placement, Shape, Source};

use crate::cpu::CpuCompositor;
use crate::{Composed, Stage, Stamped};

const BLUE: [u8; 4] = [255, 0, 0, 255];
const RED: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

fn solid(w: u32, h: u32, bgra: [u8; 4]) -> Bgra {
    Bgra {
        width: w,
        height: h,
        data: Arc::from(bgra.repeat((w * h) as usize)),
    }
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

/// Hands out queued frames, then nothing.
struct Queue(VecDeque<Frame<Bgra>>);

impl Queue {
    fn of(frames: Vec<Frame<Bgra>>) -> Self {
        Self(frames.into())
    }
}

impl CaptureSource for Queue {
    type Image = Bgra;

    fn describe(&self) -> String {
        "queue".into()
    }

    fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
        Ok(self.0.pop_front())
    }
}

fn game_frame(ms: u64, w: u32, h: u32) -> Frame<Bgra> {
    Frame {
        image: solid(w, h, BLUE),
        time: at(ms),
        width: w,
        height: h,
    }
}

/// A 64x36 frame with the camera (16x9 red) a quarter high in the bottom-right,
/// with a margin of 0.1 frame heights and square corners.
fn webcam_scene() -> Vec<Source> {
    let mut cam = Source::webcam();
    cam.placement = Placement {
        anchor: Anchor::BottomRight,
        x: 0.1,
        y: 0.1,
        height: 0.25,
        width: 0.0,
    };
    cam.mask.shape = Shape::Rect;
    vec![Source::game(), cam]
}

fn composed(
    frames: Vec<Frame<Bgra>>,
    sources: &[Source],
) -> (Composed<Queue, CpuCompositor>, Arc<Stage>) {
    let stage = Arc::new(Stage::new(sources));
    let c = Composed::new(
        Queue::of(frames),
        CpuCompositor::default(),
        Arc::clone(&stage),
        (64, 36),
    );
    (c, stage)
}

#[test]
fn the_game_alone_passes_through_untouched() {
    let game = game_frame(1, 64, 36);
    let data = Arc::clone(&game.image.data);
    let (mut c, _) = composed(vec![game], &[Source::game()]);
    let out = c.latest().unwrap().expect("a frame");
    assert!(c.passthrough());
    assert!(Arc::ptr_eq(&out.image.data, &data), "no copy, no pass");
    assert!(c.latest().unwrap().is_none(), "nothing changed");
}

/// a game larger than the output is drawn with the output's
/// downscale filter. A one-pixel checkerboard halved is flat gray under area and
/// the wide filters; bilinear, reading four pixels at each output pixel's center,
/// keeps a pattern of its own.
#[test]
fn a_game_drawn_smaller_is_resampled_with_the_output_s_filter() {
    use glint_core::config::ScaleFilter;
    let (w, h) = (128, 72);
    let data: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let v = if (i % w + i / w) % 2 == 0 { 255 } else { 0 };
            [v, v, v, 255]
        })
        .collect();
    let board = Bgra {
        width: w,
        height: h,
        data: Arc::from(data),
    };
    let spread = |filter: ScaleFilter| {
        let stage = Arc::new(Stage::new(&[Source::game()]));
        let frame = Frame {
            image: board.clone(),
            time: at(1),
            width: w,
            height: h,
        };
        // 128x72 into 48x27: 2.67 source pixels an output pixel.
        let mut c = Composed::new(
            Queue::of(vec![frame]),
            CpuCompositor { filter },
            stage,
            (48, 27),
        );
        let out = c.latest().unwrap().expect("a frame");
        assert!(!c.passthrough());
        let inner = (4..44).flat_map(|x| (4..23).map(move |y| (x, y)));
        let values: Vec<u8> = inner.map(|(x, y)| out.image.pixel(x, y)[0]).collect();
        let (lo, hi) = (values.iter().min().copied(), values.iter().max().copied());
        hi.unwrap_or(0) - lo.unwrap_or(0)
    };
    // Measured: bicubic 1, Lanczos 1, area 15 (its 2.67-pixel spans cover uneven
    // shares of black and white), bilinear 113.
    for (filter, most) in [
        (ScaleFilter::Bicubic, 4),
        (ScaleFilter::Lanczos, 4),
        (ScaleFilter::Area, 24),
    ] {
        assert!(spread(filter) <= most, "{filter:?}: {}", spread(filter));
    }
    assert!(
        spread(ScaleFilter::Bilinear) >= 64,
        "{}",
        spread(ScaleFilter::Bilinear)
    );
}

#[test]
fn the_camera_lands_where_the_layout_says() {
    let (mut c, stage) = composed(vec![game_frame(1, 64, 36)], &webcam_scene());
    stage.set_webcam(Some(Stamped {
        time: at(1),
        value: solid(16, 9, RED),
    }));
    let out = c.latest().unwrap().expect("a frame");
    assert!(!c.passthrough());
    // Camera: 9 px high (0.25 * 36), 16 px wide, 3.6 px from the right and bottom.
    // Its rectangle is x 44.4..60.4, y 23.4..32.4.
    assert_eq!(out.image.pixel(52, 28), RED);
    assert_eq!(out.image.pixel(10, 10), BLUE);
    assert_eq!(out.image.pixel(62, 34), BLUE);
    assert_eq!(out.time, at(1));
}

#[test]
fn a_scene_change_shows_on_the_next_frame_without_a_new_game_frame() {
    let (mut c, stage) = composed(vec![game_frame(1, 64, 36)], &webcam_scene());
    stage.set_webcam(Some(Stamped {
        time: at(1),
        value: solid(16, 9, RED),
    }));
    let before = c.latest().unwrap().expect("a frame");
    assert_eq!(before.image.pixel(5, 5), BLUE);

    // Studio drags the camera to the top-left.
    let mut moved = webcam_scene();
    moved[1].placement.anchor = Anchor::TopLeft;
    stage.set_sources(&moved);
    let after = c.latest().unwrap().expect("recomposited for the new scene");
    assert_eq!(after.image.pixel(10, 7), RED);
    assert_eq!(after.image.pixel(52, 28), BLUE);
    assert_eq!(after.time, at(1), "still the same game frame");
}

#[test]
fn a_new_camera_frame_recomposites_and_nothing_new_gives_nothing() {
    let (mut c, stage) = composed(vec![game_frame(1, 64, 36)], &webcam_scene());
    stage.set_webcam(Some(Stamped {
        time: at(1),
        value: solid(16, 9, RED),
    }));
    assert!(c.latest().unwrap().is_some());
    assert!(c.latest().unwrap().is_none());
    stage.set_webcam(Some(Stamped {
        time: at(34),
        value: solid(16, 9, GREEN),
    }));
    let out = c.latest().unwrap().expect("the camera moved on");
    assert_eq!(out.image.pixel(52, 28), GREEN);
    assert_eq!(out.time, at(1), "the game's time, so stalls still show");
    // The camera stops: it leaves the frame.
    stage.set_webcam(None);
    let out = c.latest().unwrap().expect("the camera left");
    assert!(c.passthrough());
    assert_eq!(out.image.pixel(52, 28), BLUE);
}

/// The output never follows the game's window: a resized window, or the next game,
/// is fitted into the same frame, so the buffer carries on.
#[test]
fn a_resized_window_keeps_the_output_and_the_layout_adapts() {
    let frames = vec![game_frame(1, 64, 36), game_frame(2, 80, 36)];
    let (mut c, _) = composed(frames, &webcam_scene());
    c.latest().unwrap();
    let out = c.latest().unwrap().expect("the layout adapts");
    assert_eq!((out.width, out.height), (64, 36));
}

#[test]
fn borders_are_drawn_inside_the_edge() {
    let mut scene = webcam_scene();
    scene[1].border = Border {
        width: 0.05, // the widest: 1.8 px of a 36 px frame
        color: "#00FF00".into(),
    };
    let (mut c, stage) = composed(vec![game_frame(1, 64, 36)], &scene);
    stage.set_webcam(Some(Stamped {
        time: at(1),
        value: solid(16, 9, RED),
    }));
    let out = c.latest().unwrap().expect("a frame");
    // The camera's left edge is at x 44.4; pixel 45 (center 45.5) is inside the
    // 1.8 px border, pixel 52 is not.
    assert_eq!(out.image.pixel(45, 28), GREEN);
    assert_eq!(out.image.pixel(52, 28), RED);
    assert!(scene[1].kind == Kind::Webcam);
}

#[test]
fn a_circle_mask_leaves_the_corners_to_the_game() {
    let mut scene = webcam_scene();
    scene[1].mask.shape = Shape::Circle;
    scene[1].placement.height = 0.5;
    let (mut c, stage) = composed(vec![game_frame(1, 64, 36)], &scene);
    stage.set_webcam(Some(Stamped {
        time: at(1),
        value: solid(16, 9, RED),
    }));
    let out = c.latest().unwrap().expect("a frame");
    // An 18 px circle: right 3.6 px in, bottom 3.6 px in, so x 42.4..60.4, y 14.4..32.4.
    assert_eq!(out.image.pixel(51, 23), RED);
    assert_eq!(out.image.pixel(43, 15), BLUE, "outside the circle");
}

/// A display that shows one colour, a new frame each time it is asked.
struct Screen {
    bgra: [u8; 4],
    ms: u64,
}

impl CaptureSource for Screen {
    type Image = Bgra;

    fn describe(&self) -> String {
        "screen".into()
    }

    fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
        self.ms += 1;
        Ok(Some(Frame {
            image: solid(32, 18, self.bgra),
            time: at(self.ms),
            width: 32,
            height: 18,
        }))
    }
}

/// The game, with a display half the frame high in its top-left corner, square.
fn display_scene(target: &str) -> Vec<Source> {
    let mut display = Source::display(target);
    display.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    vec![Source::game(), display]
}

/// Opens green displays, refusing the first `refuse` asks; counts every ask.
fn opener(refuse: usize, asked: &Arc<std::sync::Mutex<Vec<String>>>) -> crate::OpenCapture<Bgra> {
    let asked = Arc::clone(asked);
    Box::new(move |_kind: Kind, name: &str| {
        let mut asked = asked.lock().unwrap();
        asked.push(name.to_owned());
        if asked.len() <= refuse {
            return Err(CaptureError::Failed("not now".into()));
        }
        Ok(Box::new(Screen { bgra: GREEN, ms: 0 }) as Box<dyn CaptureSource<Image = Bgra>>)
    })
}

#[test]
fn a_display_lands_where_its_source_sits() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let (c, _) = composed(vec![game_frame(1, 64, 36)], &display_scene(r"\\.\DISPLAY2"));
    let mut c = c.with_captures(opener(0, &asked), Arc::new(clock));
    let out = c.latest().unwrap().expect("a frame");
    // 18 px high, 32 px wide, at the top-left: x 0..32, y 0..18.
    assert_eq!(out.image.pixel(10, 8), GREEN);
    assert_eq!(out.image.pixel(40, 8), BLUE);
    assert_eq!(out.image.pixel(10, 30), BLUE);
    assert_eq!(*asked.lock().unwrap(), [r"\\.\DISPLAY2"]);
    assert_eq!(c.captures(), [r"display:\\.\DISPLAY2"]);
    // The display moved on while the game did not: the frame is made again, still
    // at the game's time so stall detection watches the game.
    let out = c.latest().unwrap().expect("the display moved on");
    assert_eq!(out.time, at(1));
}

/// The desktop captured only for a display the scene shows: the game's place
/// stays empty, and the display alone is drawn, even where the game would fill
/// the frame by itself.
#[test]
fn a_hidden_game_leaves_its_place_empty_and_the_display_shows_alone() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let (c, _) = composed(vec![game_frame(1, 64, 36)], &display_scene(""));
    let mut c = c
        .with_game_shown(false)
        .with_captures(opener(0, &asked), Arc::new(clock));
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(10, 8), GREEN);
    assert_ne!(out.image.pixel(40, 8), BLUE);
    assert_ne!(out.image.pixel(10, 30), BLUE);
    assert!(!c.passthrough());
    // The game alone, hidden: never passed through as it is.
    let (c, _) = composed(vec![game_frame(1, 64, 36)], &[Source::game()]);
    let mut c = c.with_game_shown(false);
    let out = c.latest().unwrap().expect("a frame");
    assert!(!c.passthrough());
    assert_ne!(out.image.pixel(32, 18), BLUE);
}

/// A display source showing the display that is captured anyway takes its frames:
/// the display is not captured twice. Another display still gets its own.
#[test]
fn the_display_captured_already_is_not_captured_again() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let mut scene = display_scene("");
    let frames = vec![game_frame(1, 64, 36), game_frame(2, 64, 36)];
    let (c, stage) = composed(frames, &scene);
    let mut c = c
        .with_game_shown(false)
        .holding(vec!["display:".into(), r"display:\\.\DISPLAY1".into()])
        .with_captures(opener(0, &asked), Arc::new(clock));
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(10, 8), BLUE, "the capture's own picture");
    assert_ne!(out.image.pixel(40, 8), BLUE);
    assert!(asked.lock().unwrap().is_empty(), "nothing else opened");
    assert_eq!(c.captures(), ["display:"]);
    let out = c.latest().unwrap().expect("the display moved on");
    assert_eq!(out.time, at(2));
    scene[1].target = r"\\.\DISPLAY2".into();
    stage.set_sources(&scene);
    let out = c.latest().unwrap().expect("another display");
    assert_eq!(out.image.pixel(10, 8), GREEN);
    assert_eq!(*asked.lock().unwrap(), [r"\\.\DISPLAY2"]);
}

#[test]
fn a_display_that_fails_is_left_out_and_tried_again_later() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let (c, _) = composed(vec![game_frame(1, 64, 36)], &display_scene(""));
    let mut c = c.with_captures(opener(1, &asked), Arc::new(clock.clone()));
    let out = c.latest().unwrap().expect("the game goes on");
    assert!(c.passthrough(), "the display is left out");
    assert_eq!(out.image.pixel(10, 8), BLUE);
    clock.advance(crate::CAPTURE_RETRY / 2);
    assert!(c.latest().unwrap().is_none(), "not asked again so soon");
    assert_eq!(asked.lock().unwrap().len(), 1);
    clock.advance(crate::CAPTURE_RETRY);
    let out = c.latest().unwrap().expect("asked again, and it opened");
    assert_eq!(out.image.pixel(10, 8), GREEN);
    assert_eq!(asked.lock().unwrap().len(), 2);
}

#[test]
fn a_hidden_display_stops_its_capture() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let mut scene = display_scene("");
    let (c, stage) = composed(vec![game_frame(1, 64, 36)], &scene);
    let mut c = c.with_captures(opener(0, &asked), Arc::new(clock));
    c.latest().unwrap().expect("a frame");
    assert_eq!(c.captures().len(), 1);
    scene[1].visible = false;
    stage.set_sources(&scene);
    let out = c.latest().unwrap().expect("the display left");
    assert!(c.captures().is_empty(), "its capture closed");
    assert!(c.passthrough());
    assert_eq!(out.image.pixel(10, 8), BLUE);
}

#[test]
fn a_window_lands_where_its_source_sits() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let mut window = Source::window("Discord.exe");
    window.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    let (c, _) = composed(vec![game_frame(1, 64, 36)], &[Source::game(), window]);
    let mut c = c.with_captures(opener(0, &asked), Arc::new(clock));
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(10, 8), GREEN);
    // By its key: executables are named without case.
    assert_eq!(*asked.lock().unwrap(), ["discord.exe"]);
    assert_eq!(c.captures(), ["window:discord.exe"]);
}

#[test]
fn a_color_fills_its_place_in_the_frame_s_shape() {
    let mut color = Source::color("#00FF00");
    color.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    let (mut c, stage) = composed(
        vec![game_frame(1, 64, 36), game_frame(2, 64, 36)],
        &[Source::game(), color.clone()],
    );
    let out = c.latest().unwrap().expect("a frame");
    // The frame's shape at half its height: 32 by 18 px.
    assert_eq!(out.image.pixel(1, 1), GREEN);
    assert_eq!(out.image.pixel(30, 16), GREEN);
    assert_ne!(
        out.image.pixel(34, 16),
        GREEN,
        "no wider than the frame's shape"
    );
    assert_ne!(out.image.pixel(30, 20), GREEN);
    // A new color shows from the next frame.
    color.color = "#0000FF".into();
    stage.set_sources(&[Source::game(), color]);
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(1, 1), BLUE);
}

/// A title changed while nobody sees it is not shown with the words it had, not even
/// for the first frames, while the new ones are drawn. One only hidden and shown is
/// there at once.
#[test]
fn a_title_changed_while_hidden_never_shows_its_old_words() {
    let mut title = Source::text("A");
    title.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    let (mut c, stage) = composed(
        (1..=6).map(|i| game_frame(i, 64, 36)).collect(),
        &[Source::game(), title.clone()],
    );
    let drawing = || {
        Some(Stamped {
            time: Timestamp::from_nanos(5),
            value: Bgra {
                width: 2,
                height: 1,
                data: Arc::from([0, 255, 0, 255, 0, 255, 0, 255]),
            },
        })
    };
    let a = title.text_key().unwrap();
    stage.set_image(&a, drawing());
    let mut lit = |title: &Source| {
        stage.set_sources(&[Source::game(), title.clone()]);
        let out = c.latest().unwrap().expect("a frame");
        out.image.pixel(1, 1) == GREEN
    };
    assert!(lit(&title));
    // Hidden, its drawing leaves the stage; shown again, it is drawn anew.
    title.visible = false;
    stage.set_image(&a, None);
    assert!(!lit(&title));
    title.visible = true;
    assert!(lit(&title), "the same words, at once");
    title.opacity = 0.0;
    title.text.words = "B".into();
    assert!(!lit(&title));
    title.opacity = 1.0;
    assert!(!lit(&title), "nothing of A while B is drawn");
    stage.set_image(&title.text_key().unwrap(), drawing());
    assert!(lit(&title), "B");
}

#[test]
fn a_text_shows_its_drawing_and_its_last_while_drawn_again() {
    let mut title = Source::text("GG");
    title.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    let (mut c, stage) = composed(
        (1..=4).map(|i| game_frame(i, 64, 36)).collect(),
        &[Source::game(), title.clone()],
    );
    assert_eq!(stage.frame(), Some((64, 36)), "the stage knows the frame");
    // Not drawn yet: left out.
    let out = c.latest().unwrap().expect("a frame");
    assert_ne!(out.image.pixel(1, 1), GREEN);
    // Drawn (here, a green block 2:1): shown at its place, in its shape.
    let drawing = Stamped {
        time: Timestamp::from_nanos(5),
        value: Bgra {
            width: 2,
            height: 1,
            data: Arc::from([0, 255, 0, 255, 0, 255, 0, 255]),
        },
    };
    stage.set_image(&title.text_key().unwrap(), Some(drawing));
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(1, 1), GREEN);
    assert_eq!(out.image.pixel(34, 16), GREEN, "as wide as its drawing");
    // New words: the last drawing shows until they are drawn.
    title.text.words = "GG WP".into();
    stage.set_sources(&[Source::game(), title]);
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(1, 1), GREEN);
}

#[test]
fn a_slideshow_shows_its_canvas_by_its_key_in_its_shape() {
    let mut show = Source::slideshow("pictures");
    show.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    let (mut c, stage) = composed(
        (1..=3).map(|i| game_frame(i, 64, 36)).collect(),
        &[Source::game(), show.clone()],
    );
    let out = c.latest().unwrap().expect("a frame");
    assert_ne!(out.image.pixel(1, 1), GREEN, "nothing to show yet");
    let canvas = Stamped {
        time: Timestamp::from_nanos(5),
        value: Bgra {
            width: 2,
            height: 1,
            data: Arc::from([0, 255, 0, 255, 0, 255, 0, 255]),
        },
    };
    stage.set_image(&show.slides_key().unwrap(), Some(canvas));
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(1, 1), GREEN);
    assert_eq!(out.image.pixel(34, 16), GREEN, "as wide as its canvas");
    assert_ne!(out.image.pixel(40, 16), GREEN);
}

#[test]
fn a_video_plays_as_a_capture_opened_by_its_file_and_closed_while_hidden() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let mut video = Source::video("C:/Videos/Intro.mp4");
    video.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    let mut scene = vec![Source::game(), video];
    let (c, stage) = composed(vec![game_frame(1, 64, 36)], &scene);
    let mut c = c.with_captures(opener(0, &asked), Arc::new(clock));
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(10, 8), GREEN);
    // By its path, as written.
    assert_eq!(*asked.lock().unwrap(), ["C:/Videos/Intro.mp4"]);
    assert_eq!(c.captures(), ["video:C:/Videos/Intro.mp4"]);
    // Hidden: closed, so shown again it starts over.
    scene[1].visible = false;
    stage.set_sources(&scene);
    c.latest().unwrap().expect("the video left");
    assert!(c.captures().is_empty());
}

/// A source that opens, or not, as `works` says, and then gives green frames.
struct Flaky(Arc<AtomicBool>);

impl CaptureSource for Flaky {
    type Image = Bgra;

    fn describe(&self) -> String {
        "flaky".into()
    }

    fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
        if !self.0.load(Ordering::SeqCst) {
            return Err(CaptureError::Failed("not plugged in".into()));
        }
        Ok(Some(Frame {
            image: solid(16, 9, GREEN),
            time: at(1),
            width: 16,
            height: 9,
        }))
    }
}

/// A capture card that is not plugged in opens at once and fails its first frame. It
/// is tried every five seconds for as long as the scene shows it, and told once.
#[test]
fn a_source_that_opens_and_fails_is_told_once_until_it_shows() {
    let clock = FakeClock::new();
    let works = Arc::new(AtomicBool::new(false));
    let card = Arc::clone(&works);
    let (c, _) = composed(
        vec![game_frame(1, 64, 36)],
        &[Source::game(), Source::device("Card")],
    );
    let mut c = c.with_captures(
        Box::new(move |_, _| Ok(Box::new(Flaky(Arc::clone(&card))))),
        Arc::new(clock.clone()),
    );
    let mut told = || {
        c.latest().expect("the game goes on");
        clock.advance(crate::CAPTURE_RETRY);
        c.screens.values().next().expect("the card").told
    };
    assert!(told() && told() && told(), "told, and not again");
    works.store(true, Ordering::SeqCst);
    assert!(!told(), "it shows: the next time it goes is news");
    works.store(false, Ordering::SeqCst);
    assert!(told());
}

/// A video on a share that is off takes many seconds to say so. The game's frames go
/// on meanwhile, and the video joins them once it is open.
#[test]
fn a_video_slow_to_open_never_holds_the_game_up() {
    let long = Duration::from_secs(3);
    let (word, wait) = channel::<()>();
    let mut wait = Some(wait);
    let mut video = Source::video("//nas/intro.mp4");
    video.placement.height = 1.0;
    let (c, _) = composed(vec![game_frame(1, 64, 36)], &[Source::game(), video]);
    let mut c = c.with_captures(
        Box::new(move |_, name| {
            let wait = wait.take().expect("opened once");
            let video = Apart::open(name, move || {
                let _ = wait.recv_timeout(long);
                Ok(Flaky(Arc::new(AtomicBool::new(true))))
            })?;
            Ok(Box::new(video))
        }),
        Arc::new(FakeClock::new()),
    );
    let began = Instant::now();
    let out = c.latest().unwrap().expect("the game's frame");
    assert!(began.elapsed() < long / 2, "it waited for the video");
    assert_eq!(out.image.pixel(32, 18), BLUE);
    drop(word);
    let late = Instant::now() + long * 2;
    let out = loop {
        if let Some(out) = c.latest().unwrap() {
            break out;
        }
        assert!(Instant::now() < late, "the video never came");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(out.image.pixel(32, 18), GREEN);
}

/// A camera recorded to its own file but hidden in the scene changes nothing the
/// frame shows: its frames draw none.
#[test]
fn a_hidden_webcam_s_frames_draw_nothing() {
    let mut scene = webcam_scene();
    scene[1].visible = false;
    let mut title = Source::color("#00FF00");
    title.placement.height = 0.25;
    scene.push(title);
    let (mut c, stage) = composed(vec![game_frame(1, 64, 36)], &scene);
    let camera = |ms| {
        Some(Stamped {
            time: at(ms),
            value: solid(16, 9, RED),
        })
    };
    stage.set_webcam(camera(1));
    assert!(c.latest().unwrap().is_some());
    stage.set_webcam(camera(34));
    assert!(c.latest().unwrap().is_none(), "nothing seen changed");
    scene[1].visible = true;
    stage.set_sources(&scene);
    assert!(c.latest().unwrap().is_some());
    stage.set_webcam(camera(67));
    assert!(c.latest().unwrap().is_some());
}

#[test]
fn a_device_opens_by_its_name_unless_the_webcam_records_it() {
    let clock = FakeClock::new();
    let asked = Arc::default();
    let mut card = Source::device("USB Camera");
    card.placement = Placement {
        anchor: Anchor::TopLeft,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    let (c, stage) = composed(vec![game_frame(1, 64, 36)], &[Source::game(), card]);
    let mut c = c.with_captures(opener(0, &asked), Arc::new(clock));
    let out = c.latest().unwrap().expect("a frame");
    assert_eq!(out.image.pixel(10, 8), GREEN);
    assert_eq!(*asked.lock().unwrap(), ["USB Camera"]);
    assert_eq!(c.captures(), ["device:USB Camera"]);
    // The webcam starts on that camera: the device closes, and the webcam's frames
    // take its place, so the camera is opened once.
    stage.set_webcam_camera(Some("usb camera".into()));
    c.latest().unwrap().expect("the scene changed");
    assert!(c.captures().is_empty(), "its capture closed");
    assert_eq!(stage.webcam_camera().as_deref(), Some("usb camera"));
    // The webcam stops: the device opens again.
    stage.set_webcam_camera(None);
    c.latest().unwrap().expect("the scene changed back");
    assert_eq!(c.captures(), ["device:USB Camera"]);
    assert_eq!(asked.lock().unwrap().len(), 2);
}

// ---- Transform ---------------------------------------------------------------------

/// A 16x9 camera picture, its left half red and its right half green.
fn halves() -> Bgra {
    let data: Vec<u8> = (0..9)
        .flat_map(|_| (0..16).flat_map(|x| if x < 8 { RED } else { GREEN }))
        .collect();
    Bgra {
        width: 16,
        height: 9,
        data: Arc::from(data),
    }
}

/// The game, and the camera half the frame high in its middle (x 16..48, y 9..27),
/// square, as `edit` leaves it; composited once.
fn turned(edit: impl FnOnce(&mut Source)) -> Bgra {
    let mut cam = Source::webcam();
    cam.placement = Placement {
        anchor: Anchor::Center,
        x: 0.0,
        y: 0.0,
        height: 0.5,
        width: 0.0,
    };
    cam.mask.shape = Shape::Rect;
    edit(&mut cam);
    let (mut c, stage) = composed(vec![game_frame(1, 64, 36)], &[Source::game(), cam]);
    stage.set_webcam(Some(Stamped {
        time: at(1),
        value: halves(),
    }));
    let out = c.latest().unwrap().expect("a frame");
    assert!(!c.passthrough());
    out.image
}

#[test]
fn a_mirrored_source_shows_its_picture_the_other_way_round() {
    let plain = turned(|_| {});
    assert_eq!((plain.pixel(20, 18), plain.pixel(44, 18)), (RED, GREEN));
    let mirrored = turned(|cam| cam.transform.flip_x = true);
    assert_eq!(
        (mirrored.pixel(20, 18), mirrored.pixel(44, 18)),
        (GREEN, RED)
    );
}

#[test]
fn a_turned_source_is_drawn_about_its_middle() {
    // A half turn is both mirrors.
    let half = turned(|cam| cam.transform.rotation = 180.0);
    assert_eq!((half.pixel(20, 18), half.pixel(44, 18)), (GREEN, RED));
    // A quarter turn clockwise: 18 wide and 32 tall about (32, 18), its left half
    // on top.
    let quarter = turned(|cam| cam.transform.rotation = 90.0);
    assert_eq!(quarter.pixel(32, 4), RED, "the left, turned to the top");
    assert_eq!(quarter.pixel(32, 32), GREEN);
    assert_eq!(
        quarter.pixel(18, 18),
        BLUE,
        "past its turned side: the game"
    );
    assert_eq!(quarter.pixel(32, 1), BLUE, "past its turned top");
}

#[test]
fn a_source_in_a_bounding_box_fits_or_fills_it_from_where_it_is_held() {
    use glint_core::scene::Bounds;
    // A square box, 18 px a side, in the middle: x 23..41, y 9..27.
    let boxed = |bounds: Bounds, align: Anchor| {
        turned(move |cam| {
            cam.placement.width = 0.5;
            cam.transform.bounds = bounds;
            cam.transform.align = align;
        })
    };
    // Fitted: 18 by 10.1, letterboxed in the box's middle; the game above it.
    let fit = boxed(Bounds::Fit, Anchor::Center);
    assert_eq!(fit.pixel(32, 10), BLUE);
    assert_eq!((fit.pixel(25, 18), fit.pixel(39, 18)), (RED, GREEN));
    // Filled from the left: 32 by 18, cut at the box's right edge, so its left half
    // fills most of the box and nothing shows past it.
    let fill = boxed(Bounds::Fill, Anchor::Left);
    assert_eq!(fill.pixel(25, 10), RED);
    assert_eq!(fill.pixel(40, 18), GREEN);
    assert_eq!(fill.pixel(44, 18), BLUE, "cut to the box");
    // Stretched: the box's shape exactly, each half 9 px wide.
    let stretch = boxed(Bounds::Stretch, Anchor::Center);
    assert_eq!((stretch.pixel(27, 10), stretch.pixel(37, 25)), (RED, GREEN));
}
