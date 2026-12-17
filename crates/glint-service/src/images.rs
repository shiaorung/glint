//! Image and text sources for the compositor: each image in the scene is
//! read from its file, decoded once, and played into the stage on this thread, an
//! animated one frame by frame on its own delays. A file that cannot be read leaves
//! its source empty (the compositor leaves it out) and is logged. Each text is drawn
//! here too, as tall as its place in the frame, and again when the frame's size
//! changes. A slideshow's folder is listed once; only the picture shown
//! and the next are held, fitted to its canvas, and each fade is drawn here.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_compose::images::{Animation, canvas_for, cross_fade, fit_into, still};
use glint_compose::{Stage, Stamped};
use glint_core::clock::{Clock, Timestamp};
use glint_core::media::Bgra;
use glint_core::scene::{Kind, ShowClock, Source};
use glint_ui::text::{Caption, Fonts};

/// Longest the thread sleeps with nothing to animate.
const IDLE: Duration = Duration::from_secs(3600);
/// How often shown words look again at the frame's size.
const TEXT_CHECK: Duration = Duration::from_secs(1);
/// The frame's height words are drawn for before a compositor has said, px.
const TEXT_FRAME: u32 = 1080;
/// The frame a slideshow's canvas fits before a compositor has said.
const SLIDES_FRAME: (u32, u32) = (1920, 1080);
/// How often a fade between slides is drawn: a 60 fps recording's frame.
const FADE_STEP: Duration = Duration::from_millis(16);

/// A slideshow the scene shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SlidesWanted {
    /// Its key among the stage's images.
    pub key: String,
    /// The source: its folder, pace and order.
    pub source: Source,
}

/// A text the scene shows: where its drawing is kept, its look, and its height in
/// frame heights (the tallest, where several show the same words).
#[derive(Clone, Debug, PartialEq)]
pub struct TextWanted {
    /// Its key among the stage's images.
    pub key: String,
    /// Its words and look.
    pub caption: Caption,
    /// Its height, in frame heights.
    pub height: f32,
}

/// What a scene shows that this thread draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    /// Image files.
    pub paths: Vec<String>,
    /// Words.
    pub texts: Vec<TextWanted>,
    /// Slideshows.
    pub slides: Vec<SlidesWanted>,
}

/// What `sources` show that this thread draws.
pub fn wanted(sources: &[Source]) -> Wanted {
    let mut texts: Vec<TextWanted> = Vec::new();
    for source in sources {
        let Some(key) = source.text_key() else {
            continue;
        };
        let height = source.placement.height;
        match texts.iter_mut().find(|t| t.key == key) {
            Some(t) => t.height = t.height.max(height),
            None => texts.push(TextWanted {
                key,
                caption: Caption::of(source),
                height,
            }),
        }
    }
    let mut slides: Vec<SlidesWanted> = Vec::new();
    for source in sources {
        if let Some(key) = source.slides_key()
            && !slides.iter().any(|s| s.key == key)
        {
            slides.push(SlidesWanted {
                key,
                source: source.clone(),
            });
        }
    }
    Wanted {
        paths: paths(sources),
        texts,
        slides,
    }
}

/// The pictures a slideshow's folder holds, by name, as paths. A folder that cannot
/// be read holds none, and is logged.
fn list_slides(folder: &str) -> Vec<String> {
    let names = match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect(),
        Err(error) => {
            tracing::warn!(%error, %folder, "slideshow folder not read");
            Vec::new()
        }
    };
    glint_core::scene::slides_of(names)
        .into_iter()
        .map(|name| {
            std::path::Path::new(folder)
                .join(name)
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// A slideshow playing into the stage.
struct Show {
    source: Source,
    files: Vec<String>,
    clock: ShowClock,
    /// The folder's first picture's shape, fitted to the frame: every picture fits
    /// in it.
    canvas: Option<(u32, u32)>,
    /// The pictures shown and next, fitted to the canvas, by path.
    ready: HashMap<String, Bgra>,
    /// What the stage holds: the picture shown, the next, and the fade's weight.
    drawn: Option<(String, String, u32)>,
}

impl Show {
    /// `source`'s folder, listed once, starting at `now`.
    fn open(source: Source, now: Timestamp) -> Self {
        let files = list_slides(&source.path);
        Self {
            source,
            files,
            clock: ShowClock::new(now),
            canvas: None,
            ready: HashMap::new(),
            drawn: None,
        }
    }

    /// The scene's slideshow now: a new pace goes on from the picture shown.
    fn update(&mut self, source: Source, now: Timestamp) {
        if source.slides != self.source.slides {
            self.clock = self.clock.repaced(now, &self.source.slides);
        }
        self.source = source;
    }

    /// Puts where the show is at `now` into the stage under `key`. Returns how long
    /// until it changes; `None` when it never will.
    fn step(&mut self, key: &str, stage: &Stage, now: Timestamp) -> Option<Duration> {
        let elapsed = self.clock.elapsed(now, &self.source.slides);
        // The folder's first picture sets the canvas, as in the app.
        while self.canvas.is_none() && !self.files.is_empty() {
            if !self.prepare(0, stage) {
                let gone = self.files.remove(0);
                tracing::warn!(path = %gone, "slide not read");
            }
        }
        let at = loop {
            let Some(at) = self.source.slide_at(elapsed, self.files.len()) else {
                if self.drawn.take().is_some() {
                    stage.set_image(key, None);
                }
                return None;
            };
            // A picture that cannot be read leaves the show.
            match [at.shown, at.next]
                .into_iter()
                .find(|i| !self.prepare(*i, stage))
            {
                Some(i) => {
                    let gone = self.files.remove(i);
                    tracing::warn!(path = %gone, "slide not read");
                }
                None => break at,
            }
        };
        let (shown, next) = (&self.files[at.shown], &self.files[at.next]);
        self.ready.retain(|path, _| path == shown || path == next);
        let weight = (at.fade * 256.0).round() as u32;
        let now_drawn = (shown.clone(), next.clone(), weight);
        if self.drawn.as_ref() != Some(&now_drawn) {
            let picture = if weight == 0 {
                self.ready[shown].clone()
            } else {
                cross_fade(&self.ready[shown], &self.ready[next], at.fade)
            };
            stage.set_image(
                key,
                Some(Stamped {
                    time: now,
                    value: picture,
                }),
            );
            self.drawn = Some(now_drawn);
        }
        at.due
            .map(|due| if due.is_zero() { FADE_STEP } else { due })
    }

    /// Reads and fits the picture at `index`, if it is not ready. The first read
    /// sets the canvas. False when it cannot be read.
    fn prepare(&mut self, index: usize, stage: &Stage) -> bool {
        let path = &self.files[index];
        if self.ready.contains_key(path) {
            return true;
        }
        let Ok(picture) = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| still(&bytes).map_err(|e| e.to_string()))
        else {
            return false;
        };
        let canvas = *self.canvas.get_or_insert_with(|| {
            canvas_for(
                (picture.width, picture.height),
                stage.frame().unwrap_or(SLIDES_FRAME),
            )
        });
        self.ready.insert(path.clone(), fit_into(&picture, canvas));
        true
    }
}

/// How tall, px, words `height` frame heights high are drawn, in a frame `frame`
/// px in size (or not yet known).
pub fn text_px(height: f32, frame: Option<(u32, u32)>) -> u32 {
    glint_core::scene::text_px(height, frame.map_or(TEXT_FRAME, |f| f.1))
}

/// Draws each wanted text that is not drawn at its size now, into the stage.
fn draw_texts(
    texts: &[TextWanted],
    drawn: &mut HashMap<String, u32>,
    fonts: &mut Option<Fonts>,
    stage: &Stage,
    now: Timestamp,
) {
    for text in texts {
        let px = text_px(text.height, stage.frame());
        if drawn.get(&text.key) == Some(&px) {
            continue;
        }
        // The system's fonts, read once, the first time words are shown: a letter
        // the app's face lacks falls back to one of them.
        let fonts = fonts.get_or_insert_with(Fonts::with_system);
        let drawing = fonts.caption(&text.caption, px).map(|c| Stamped {
            time: now,
            value: Bgra {
                width: c.width,
                height: c.height,
                data: c.bgra.into(),
            },
        });
        stage.set_image(&text.key, drawing);
        drawn.insert(text.key.clone(), px);
    }
}

/// The image paths a scene shows.
pub fn paths(sources: &[Source]) -> Vec<String> {
    let mut out: Vec<String> = sources
        .iter()
        .filter(|s| s.kind == Kind::Image && !s.path.is_empty())
        .map(|s| s.path.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

struct Playing {
    animation: Animation,
    start: Timestamp,
    shown: usize,
}

/// Opens the image at `path` and shows its first frame.
fn open_image(path: &str, stage: &Stage, clock: &dyn Clock) -> Option<Playing> {
    let loaded = std::fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| Animation::decode(&bytes).map_err(|e| e.to_string()));
    match loaded {
        Ok(animation) => {
            let now = clock.now();
            stage.set_image(
                path,
                Some(Stamped {
                    time: now,
                    value: animation.frames[0].0.clone(),
                }),
            );
            Some(Playing {
                animation,
                start: now,
                shown: 0,
            })
        }
        Err(error) => {
            tracing::warn!(%error, %path, "image source not loaded");
            None
        }
    }
}

/// The thread that keeps the stage's images current.
pub struct ImagePlayer {
    tx: Option<Sender<Wanted>>,
    thread: Option<JoinHandle<()>>,
}

impl ImagePlayer {
    /// Starts the thread, feeding `stage`.
    pub fn start(stage: Arc<Stage>, clock: Arc<dyn Clock>) -> Self {
        let (tx, rx) = mpsc::channel::<Wanted>();
        let thread = std::thread::Builder::new()
            .name("glint-images".into())
            .spawn(move || {
                let mut playing: HashMap<String, Playing> = HashMap::new();
                let mut texts: Vec<TextWanted> = Vec::new();
                let mut drawn: HashMap<String, u32> = HashMap::new();
                let mut fonts: Option<Fonts> = None;
                let mut shows: HashMap<String, Show> = HashMap::new();
                let mut wait = IDLE;
                loop {
                    match rx.recv_timeout(wait) {
                        Ok(Wanted {
                            paths: wanted,
                            texts: words,
                            slides,
                        }) => {
                            shows.retain(|key, _| {
                                let keep = slides.iter().any(|s| &s.key == key);
                                if !keep {
                                    stage.set_image(key, None);
                                }
                                keep
                            });
                            for wanted in slides {
                                if let Some(show) = shows.get_mut(&wanted.key) {
                                    show.update(wanted.source, clock.now());
                                } else {
                                    let show = Show::open(wanted.source, clock.now());
                                    shows.insert(wanted.key, show);
                                }
                            }
                            drawn.retain(|key, _| {
                                let keep = words.iter().any(|t| &t.key == key);
                                if !keep {
                                    stage.set_image(key, None);
                                }
                                keep
                            });
                            texts = words;
                            playing.retain(|path, _| {
                                let keep = wanted.contains(path);
                                if !keep {
                                    stage.set_image(path, None);
                                }
                                keep
                            });
                            for path in wanted {
                                if playing.contains_key(&path) {
                                    continue;
                                }
                                if let Some(p) = open_image(&path, &stage, &*clock) {
                                    playing.insert(path, p);
                                }
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    let now = clock.now();
                    draw_texts(&texts, &mut drawn, &mut fonts, &stage, now);
                    wait = if texts.is_empty() { IDLE } else { TEXT_CHECK };
                    for (key, show) in &mut shows {
                        if let Some(due) = show.step(key, &stage, now) {
                            wait = wait.min(due.max(Duration::from_millis(1)));
                        }
                    }
                    for (path, p) in &mut playing {
                        let elapsed = now.saturating_since(p.start);
                        let index = p.animation.index_at(elapsed);
                        if index != p.shown {
                            p.shown = index;
                            stage.set_image(
                                path,
                                Some(Stamped {
                                    time: now,
                                    value: p.animation.frames[index].0.clone(),
                                }),
                            );
                        }
                        if let Some(next) = p.animation.until_next(elapsed) {
                            wait = wait.min(next.max(Duration::from_millis(1)));
                        }
                    }
                }
            })
            .ok();
        Self {
            tx: Some(tx),
            thread,
        }
    }

    /// The scene now shows these images and words.
    pub fn show(&self, wanted: Wanted) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(wanted);
        }
    }
}

impl Drop for ImagePlayer {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::clock::SystemClock;

    #[test]
    fn a_scene_s_images_reach_the_stage_and_leave_with_it() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("logo.png");
        let img = image::RgbaImage::from_pixel(8, 4, image::Rgba([1, 2, 3, 255]));
        img.save(&path).expect("saved");
        let path = path.to_string_lossy().into_owned();

        let stage = Arc::new(Stage::default());
        let player = ImagePlayer::start(Arc::clone(&stage), Arc::new(SystemClock::new()));
        let scene = vec![
            Source::game(),
            Source::image(path.clone()),
            Source::image("missing.png"),
        ];
        assert_eq!(paths(&scene).len(), 2);
        player.show(wanted(&scene));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !stage.images().contains_key(&path) {
            assert!(std::time::Instant::now() < deadline, "image never arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        let shown = stage.images()[&path].value.clone();
        assert_eq!((shown.width, shown.height), (8, 4));
        assert!(!stage.images().contains_key("missing.png"));
        player.show(Wanted::default());
        while stage.images().contains_key(&path) {
            assert!(std::time::Instant::now() < deadline, "image never left");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn words_are_drawn_as_tall_as_their_place_in_the_frame() {
        let mut title = Source::text("GG");
        title.placement.height = 0.25;
        let mut twice = title.clone();
        twice.placement.height = 0.5;
        let scene = vec![Source::game(), title.clone(), twice];
        let want = wanted(&scene);
        assert_eq!(want.texts.len(), 1, "the same words, drawn once");
        assert_eq!(want.texts[0].height, 0.5, "as tall as the tallest");
        assert_eq!(text_px(0.25, None), 270);
        assert_eq!(text_px(0.25, Some((1280, 720))), 180);

        let stage = Arc::new(Stage::default());
        let player = ImagePlayer::start(Arc::clone(&stage), Arc::new(SystemClock::new()));
        let key = title.text_key().unwrap();
        player.show(wanted(&[title]));
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let height = |stage: &Stage| stage.images().get(&key).map(|d| d.value.height);
        while height(&stage) != Some(270) {
            assert!(std::time::Instant::now() < deadline, "words never drawn");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The compositor says its frame: drawn again to fit it.
        stage.set_frame((1280, 720));
        while height(&stage) != Some(180) {
            assert!(std::time::Instant::now() < deadline, "never drawn again");
            std::thread::sleep(Duration::from_millis(5));
        }
        player.show(Wanted::default());
        while stage.images().contains_key(&key) {
            assert!(std::time::Instant::now() < deadline, "words never left");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn save(dir: &std::path::Path, name: &str, w: u32, h: u32, rgba: [u8; 4]) {
        image::RgbaImage::from_pixel(w, h, image::Rgba(rgba))
            .save(dir.join(name))
            .expect("saved");
    }

    #[test]
    fn a_slideshow_holds_fades_and_moves_on_leaving_out_what_it_cannot_read() {
        let dir = tempfile::tempdir().expect("dir");
        save(dir.path(), "a.png", 8, 4, [255, 0, 0, 255]);
        save(dir.path(), "b.png", 4, 4, [0, 255, 0, 255]);
        std::fs::write(dir.path().join("c.txt"), "not a picture").expect("written");
        std::fs::write(dir.path().join("d.png"), "not a png").expect("written");
        let source = Source::slideshow(dir.path().to_string_lossy());
        let key = source.slides_key().unwrap();
        let stage = Stage::default();
        stage.set_frame((16, 9));
        let ms = |t: u64| Timestamp::from_nanos(t * 1_000_000);
        let mut show = Show::open(source, ms(0));
        assert_eq!(show.files.len(), 3, "pictures only");
        let shown = |stage: &Stage| stage.images()[&key].value.clone();

        // The first: its own shape, the canvas every other fits in.
        assert_eq!(
            show.step(&key, &stage, ms(0)),
            Some(Duration::from_millis(4400))
        );
        let first = shown(&stage);
        assert_eq!((first.width, first.height), (8, 4));
        assert_eq!(first.pixel(0, 0), [0, 0, 255, 255]);
        // Halfway through the fade: the square, half the light of the red;
        // beside it, the red half seen.
        assert_eq!(show.step(&key, &stage, ms(4700)), Some(FADE_STEP));
        let fading = shown(&stage);
        assert_eq!(fading.pixel(4, 2), [0, 188, 188, 255]);
        assert_eq!(fading.pixel(0, 0), [0, 0, 255, 128]);
        // The square alone, centered in the canvas, clear beside.
        show.step(&key, &stage, ms(5000));
        let second = shown(&stage);
        assert_eq!(second.pixel(4, 2), [0, 255, 0, 255]);
        assert_eq!(second.pixel(0, 0)[3], 0);
        assert_eq!(show.ready.len(), 2, "the shown and the next only");
        // A slower pace goes on from the square, its time starting again.
        let mut slower = show.source.clone();
        slower.slides.every_ms = 10_000;
        show.update(slower, ms(6000));
        assert_eq!(
            show.step(&key, &stage, ms(6000)),
            Some(Duration::from_millis(9400))
        );
        assert_eq!(shown(&stage).pixel(4, 2), [0, 255, 0, 255]);
        // The unreadable one leaves; the show goes on with the rest.
        show.step(&key, &stage, ms(16_000));
        assert_eq!(show.files.len(), 2);
        assert_eq!(shown(&stage).pixel(4, 2), [0, 0, 255, 255]);
    }

    #[test]
    fn a_scene_s_slideshow_reaches_the_stage_and_leaves_with_it() {
        let dir = tempfile::tempdir().expect("dir");
        save(dir.path(), "a.png", 4, 2, [1, 2, 3, 255]);
        let source = Source::slideshow(dir.path().to_string_lossy());
        let key = source.slides_key().unwrap();
        let scene = vec![Source::game(), source.clone(), source];
        assert_eq!(wanted(&scene).slides.len(), 1, "one show for one folder");
        let stage = Arc::new(Stage::default());
        let player = ImagePlayer::start(Arc::clone(&stage), Arc::new(SystemClock::new()));
        player.show(wanted(&scene));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !stage.images().contains_key(&key) {
            assert!(std::time::Instant::now() < deadline, "never shown");
            std::thread::sleep(Duration::from_millis(5));
        }
        player.show(Wanted::default());
        while stage.images().contains_key(&key) {
            assert!(std::time::Instant::now() < deadline, "never left");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
