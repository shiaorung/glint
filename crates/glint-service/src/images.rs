//! Image and text sources for the compositor: each image in the scene is
//! read from its file, decoded once, and played into the stage on this thread, an
//! animated one frame by frame on its own delays. A file that cannot be read leaves
//! its source empty (the compositor leaves it out) and is logged. Each text is drawn
//! here too, as tall as its place in the frame, and again when the frame's size
//! changes. A slideshow plays on a thread of its own, as its folder may be on a share
//! that is off: the folder is listed once, and again while it or a picture in it
//! cannot be read; only the picture shown and the next are held, fitted to its canvas.

use std::collections::HashMap;
use std::io;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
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
/// How long a slideshow waits to look at a folder that was away again, as a capture
/// that cannot be opened is tried again.
const LOOK_AGAIN: Duration = glint_compose::CAPTURE_RETRY;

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

/// What `sources` show that this thread draws: nobody sees a hidden one, so it is not
/// decoded, faded or held.
pub fn wanted(sources: &[Source]) -> Wanted {
    let shown: Vec<Source> = sources
        .iter()
        .filter(|s| s.visible && s.opacity > 0.0)
        .cloned()
        .collect();
    let sources = shown.as_slice();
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

/// Lists a slideshow's folder.
type List = fn(&str) -> io::Result<Vec<String>>;

/// Where a slideshow's pictures go: the stage, under its key, until the show leaves.
/// Its thread may still wait for the network then, and must not put back a picture, or
/// take away one of the same show started since.
struct Place {
    key: String,
    stage: Arc<Stage>,
    /// Held while the stage is touched.
    open: Mutex<bool>,
}

impl Place {
    fn new(key: String, stage: Arc<Stage>) -> Self {
        Self {
            key,
            stage,
            open: Mutex::new(true),
        }
    }

    fn put(&self, picture: Option<Stamped<Bgra>>) {
        if let Ok(open) = self.open.lock()
            && *open
        {
            self.stage.set_image(&self.key, picture);
        }
    }

    /// The show left the scene.
    fn close(&self) {
        if let Ok(mut open) = self.open.lock() {
            *open = false;
            self.stage.set_image(&self.key, None);
        }
    }
}

/// Plays `source` into `place` on a thread of its own, until what this returns is
/// dropped. What is sent there is the scene's slideshow from then on.
fn play_show(
    source: Source,
    place: Arc<Place>,
    clock: Arc<dyn Clock>,
    list: List,
) -> Sender<Source> {
    let (tx, rx) = mpsc::channel::<Source>();
    let spawned = std::thread::Builder::new()
        .name("glint-slides".into())
        .spawn(move || {
            let mut show = Show::open(source, clock.now(), list);
            loop {
                let due = show.step(&place, clock.now()).unwrap_or(IDLE);
                match rx.recv_timeout(due.max(Duration::from_millis(1))) {
                    Ok(source) => show.update(source, clock.now()),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "slideshow thread not started");
    }
    tx
}

/// Why a picture of a slideshow cannot be shown.
#[derive(Clone, Copy, Debug)]
enum Unshown {
    /// Its file cannot be read now.
    Unread,
    /// Its file is no picture.
    Broken,
}

/// Whether the file at `path` can be read now, as far as opening it tells: a whole
/// folder asked by reading would come over the network at once.
fn readable(path: &str) -> bool {
    std::fs::File::open(path).is_ok()
}

/// A slideshow playing into its place.
struct Show {
    source: Source,
    list: List,
    files: Vec<String>,
    /// When the folder was last listed.
    listed: Timestamp,
    /// The folder had no pictures, or one of them could not be read: the drive it is on
    /// may come back, so the folder is listed again.
    away: bool,
    /// The pictures that left as they could not be read: each comes back once it can.
    unread: Vec<String>,
    /// The ones that are no picture, left out for good.
    broken: Vec<String>,
    /// That the folder cannot be read is in the log: told once until it can.
    told: bool,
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
    /// `source`'s folder, listed by `list`, starting at `now`.
    fn open(source: Source, now: Timestamp, list: List) -> Self {
        let mut show = Self {
            source,
            list,
            away: true,
            files: Vec::new(),
            listed: now,
            unread: Vec::new(),
            broken: Vec::new(),
            told: false,
            clock: ShowClock::new(now),
            canvas: None,
            ready: HashMap::new(),
            drawn: None,
        };
        show.look(now);
        show
    }

    /// The scene's slideshow now: a new pace goes on from the picture shown.
    fn update(&mut self, source: Source, now: Timestamp) {
        if source.slides != self.source.slides {
            self.clock = self.clock.repaced(now, &self.source.slides);
        }
        self.source = source;
    }

    /// Lists the folder again when it was away and it is time to.
    fn look_again(&mut self, now: Timestamp) {
        if self.away && now.saturating_since(self.listed) >= LOOK_AGAIN {
            self.look(now);
        }
    }

    /// Lists the folder. The pictures held show on while it is away. One that left stays
    /// out until it can be read: where the show is follows from how many it has, so it
    /// would jump each time one came back only to leave again.
    fn look(&mut self, now: Timestamp) {
        self.listed = now;
        let listed = (self.list)(&self.source.path);
        if let Err(error) = &listed
            && !self.told
        {
            tracing::warn!(%error, folder = %self.source.path, "slideshow folder not read");
        }
        self.told = listed.is_err();
        let mut files = listed.unwrap_or_default();
        if files.is_empty() {
            return;
        }
        files.retain(|path| !self.broken.contains(path));
        let left = |path: &String| self.unread.contains(path) && !readable(path);
        let (unread, files) = files.into_iter().partition(left);
        if self.files.is_empty() {
            self.canvas = None;
        }
        self.files = files;
        self.unread = unread;
        self.away = !self.unread.is_empty();
    }

    /// The picture at `index` cannot be shown: it leaves the show.
    fn leave(&mut self, index: usize, why: Unshown) {
        let gone = self.files.remove(index);
        tracing::warn!(path = %gone, "slide not read");
        match why {
            // The drive it is on may come back.
            Unshown::Unread => {
                self.unread.push(gone);
                self.away = true;
            }
            Unshown::Broken => self.broken.push(gone),
        }
    }

    /// Puts where the show is at `now` into `place`. Returns how long until it changes;
    /// `None` when it never will.
    fn step(&mut self, place: &Place, now: Timestamp) -> Option<Duration> {
        let stage = &*place.stage;
        self.look_again(now);
        let again = |show: &Self| {
            let waited = now.saturating_since(show.listed);
            show.away.then(|| LOOK_AGAIN.saturating_sub(waited))
        };
        let elapsed = self.clock.elapsed(now, &self.source.slides);
        // The folder's first picture sets the canvas, as in the app.
        while self.canvas.is_none() && !self.files.is_empty() {
            if let Err(why) = self.prepare(0, stage) {
                self.leave(0, why);
            }
        }
        let at = loop {
            let Some(at) = self.source.slide_at(elapsed, self.files.len()) else {
                if self.drawn.take().is_some() {
                    place.put(None);
                }
                return again(self);
            };
            let unshown = [at.shown, at.next]
                .into_iter()
                .find_map(|i| Some((i, self.prepare(i, stage).err()?)));
            match unshown {
                Some((i, why)) => self.leave(i, why),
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
            place.put(Some(Stamped {
                time: now,
                value: picture,
            }));
            self.drawn = Some(now_drawn);
        }
        let due = at
            .due
            .map(|due| if due.is_zero() { FADE_STEP } else { due });
        due.into_iter().chain(again(self)).min()
    }

    /// Reads and fits the picture at `index`, if it is not ready. The first read
    /// sets the canvas.
    fn prepare(&mut self, index: usize, stage: &Stage) -> Result<(), Unshown> {
        let path = &self.files[index];
        if self.ready.contains_key(path) {
            return Ok(());
        }
        let bytes = std::fs::read(path).map_err(|_| Unshown::Unread)?;
        let picture = still(&bytes).map_err(|_| Unshown::Broken)?;
        let canvas = *self.canvas.get_or_insert_with(|| {
            canvas_for(
                (picture.width, picture.height),
                stage.frame().unwrap_or(SLIDES_FRAME),
            )
        });
        self.ready.insert(path.clone(), fit_into(&picture, canvas));
        Ok(())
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
        let fonts = fonts.get_or_insert_with(|| Fonts::with_system(glint_ui::text::FAMILY));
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
        Self::listing(stage, clock, glint_core::fsx::slides_in)
    }

    /// As [`Self::start`], a slideshow's folder listed by `list`.
    fn listing(stage: Arc<Stage>, clock: Arc<dyn Clock>, list: List) -> Self {
        let (tx, rx) = mpsc::channel::<Wanted>();
        let thread = std::thread::Builder::new()
            .name("glint-images".into())
            .spawn(move || {
                let mut playing: HashMap<String, Playing> = HashMap::new();
                let mut texts: Vec<TextWanted> = Vec::new();
                let mut drawn: HashMap<String, u32> = HashMap::new();
                let mut fonts: Option<Fonts> = None;
                let mut shows: HashMap<String, (Arc<Place>, Sender<Source>)> = HashMap::new();
                let mut wait = IDLE;
                loop {
                    match rx.recv_timeout(wait) {
                        Ok(Wanted {
                            paths: wanted,
                            texts: words,
                            slides,
                        }) => {
                            shows.retain(|key, (place, _)| {
                                let keep = slides.iter().any(|s| &s.key == key);
                                if !keep {
                                    place.close();
                                }
                                keep
                            });
                            for SlidesWanted { key, source } in slides {
                                if let Some((_, show)) = shows.get(&key) {
                                    let _ = show.send(source);
                                } else {
                                    let place = Place::new(key.clone(), Arc::clone(&stage));
                                    let place = Arc::new(place);
                                    let to = Arc::clone(&place);
                                    let show = play_show(source, to, Arc::clone(&clock), list);
                                    shows.insert(key, (place, show));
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
    use glint_core::fsx::slides_in;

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
        let stage = Arc::new(Stage::default());
        stage.set_frame((16, 9));
        let place = Place::new(key.clone(), Arc::clone(&stage));
        let ms = |t: u64| Timestamp::from_nanos(t * 1_000_000);
        let mut show = Show::open(source, ms(0), slides_in);
        assert_eq!(show.files.len(), 3, "pictures only");
        let shown = |stage: &Stage| stage.images()[&key].value.clone();

        // The first: its own shape, the canvas every other fits in.
        assert_eq!(show.step(&place, ms(0)), Some(Duration::from_millis(4400)));
        let first = shown(&stage);
        assert_eq!((first.width, first.height), (8, 4));
        assert_eq!(first.pixel(0, 0), [0, 0, 255, 255]);
        // Halfway through the fade: the square, half the light of the red;
        // beside it, the red half seen.
        assert_eq!(show.step(&place, ms(4700)), Some(FADE_STEP));
        let fading = shown(&stage);
        assert_eq!(fading.pixel(4, 2), [0, 188, 188, 255]);
        assert_eq!(fading.pixel(0, 0), [0, 0, 255, 128]);
        // The square alone, centered in the canvas, clear beside.
        show.step(&place, ms(5000));
        let second = shown(&stage);
        assert_eq!(second.pixel(4, 2), [0, 255, 0, 255]);
        assert_eq!(second.pixel(0, 0)[3], 0);
        assert_eq!(show.ready.len(), 2, "the shown and the next only");
        // A slower pace goes on from the square, its time starting again.
        let mut slower = show.source.clone();
        slower.slides.every_ms = 10_000;
        show.update(slower, ms(6000));
        assert_eq!(
            show.step(&place, ms(6000)),
            Some(Duration::from_millis(9400))
        );
        assert_eq!(shown(&stage).pixel(4, 2), [0, 255, 0, 255]);
        // The unreadable one leaves; the show goes on with the rest.
        show.step(&place, ms(16_000));
        assert_eq!(show.files.len(), 2);
        assert_eq!(shown(&stage).pixel(4, 2), [0, 0, 255, 255]);
    }

    /// Its folder is on a drive that is not there yet when Glint starts with Windows,
    /// or goes for a minute: the show comes back with it, whole.
    #[test]
    fn a_slideshow_looks_for_a_folder_that_was_away_again() {
        let drive = tempfile::tempdir().expect("dir");
        let folder = drive.path().join("slides");
        let fill = || {
            std::fs::create_dir(&folder).expect("made");
            save(&folder, "a.png", 8, 4, [255, 0, 0, 255]);
            save(&folder, "b.png", 8, 4, [0, 255, 0, 255]);
            save(&folder, "c.png", 8, 4, [0, 0, 255, 255]);
        };
        let source = Source::slideshow(folder.to_string_lossy());
        let key = source.slides_key().unwrap();
        let stage = Arc::new(Stage::default());
        let place = Place::new(key.clone(), Arc::clone(&stage));
        let s = |t: u64| Timestamp::from_nanos(t * 1_000_000_000);
        let mut show = Show::open(source, s(0), slides_in);
        let wait = show.step(&place, s(0));
        assert_eq!(wait, Some(Duration::from_secs(5)), "it looks again");
        fill();
        show.step(&place, s(1));
        assert!(!stage.images().contains_key(&key), "not before its time");
        show.step(&place, s(5));
        assert_eq!(stage.images()[&key].value.width, 8, "back with its folder");
        assert_eq!(show.files.len(), 3);

        // The drive goes in the middle: the two pictures held go on alone, and the rest
        // come back with it.
        std::fs::remove_dir_all(&folder).expect("gone");
        let wait = show.step(&place, s(10)).expect("it looks again");
        assert!(wait <= Duration::from_secs(5), "{wait:?}");
        assert_eq!(show.files.len(), 2);
        show.step(&place, s(16));
        assert!(
            stage.images().contains_key(&key),
            "the ones held still show"
        );
        fill();
        show.step(&place, s(22));
        assert_eq!(show.files.len(), 3);
    }

    /// A folder of photos whose drive is back is not read whole to see that it is, over
    /// the network in the middle of a game: each is only opened. Here one opens and
    /// cannot be read, as another program holds its bytes.
    #[cfg(windows)]
    #[test]
    fn a_picture_that_is_back_is_opened_and_not_read() {
        let dir = tempfile::tempdir().expect("dir");
        save(dir.path(), "a.png", 2, 2, [255, 0, 0, 255]);
        let path = dir.path().join("a.png");
        let path = path.to_str().expect("utf-8");
        assert!(readable(path));
        let held = std::fs::File::open(path).expect("open");
        held.lock().expect("held");
        assert!(std::fs::read(path).is_err(), "its bytes are held");
        assert!(readable(path));
        assert!(!readable(&format!("{path}.gone")));
    }

    /// A picture that is listed but cannot be read, or is none, is left out: the others
    /// go round in order however often it is tried, and it comes back once it opens.
    #[test]
    fn a_picture_that_cannot_be_read_never_moves_the_show() {
        let dir = tempfile::tempdir().expect("dir");
        save(dir.path(), "a.png", 2, 2, [255, 0, 0, 255]);
        std::fs::write(dir.path().join("b.png"), "not a png").expect("written");
        save(dir.path(), "d.png", 2, 2, [0, 255, 0, 255]);
        save(dir.path(), "e.png", 2, 2, [0, 0, 255, 255]);
        // The third is listed and held open by another program, as far as a read tells.
        let list = |folder: &str| {
            let path = |name| std::path::Path::new(folder).join(name);
            let names = ["a.png", "b.png", "c.png", "d.png", "e.png"];
            Ok(names.map(|n| path(n).to_string_lossy().into_owned()).into())
        };
        let source = Source::slideshow(dir.path().to_string_lossy());
        let key = source.slides_key().unwrap();
        let stage = Arc::new(Stage::default());
        let place = Place::new(key.clone(), Arc::clone(&stage));
        let s = |t: u64| Timestamp::from_nanos(t * 1_000_000_000);
        let mut show = Show::open(source, s(0), list);
        let mut shown = |from: u64, to: u64| -> Vec<[u8; 4]> {
            (from..to)
                .filter_map(|t| {
                    show.step(&place, s(t));
                    (t % 5 == 1).then(|| stage.images()[&key].value.pixel(0, 0))
                })
                .collect()
        };
        let [a, c, d, e] = [
            [0, 0, 255, 255],
            [9, 9, 9, 255],
            [0, 255, 0, 255],
            [255, 0, 0, 255],
        ];
        assert_eq!(shown(0, 60), [a, d, e].repeat(4));
        save(dir.path(), "c.png", 2, 2, [9, 9, 9, 255]);
        shown(60, 80);
        assert_eq!(shown(80, 100), [a, c, d, e], "it opens now");
    }

    /// A picture nobody sees is not decoded, faded or held.
    #[test]
    fn a_hidden_picture_is_not_wanted() {
        let mut logo = Source::image("logo.png");
        let mut show = Source::slideshow("slides");
        let mut title = Source::text("GG");
        let scene = [logo.clone(), show.clone(), title.clone()];
        let all = wanted(&scene);
        assert_eq!(
            (all.paths.len(), all.slides.len(), all.texts.len()),
            (1, 1, 1)
        );
        logo.visible = false;
        show.visible = false;
        title.opacity = 0.0;
        assert_eq!(wanted(&[logo.clone(), show, title]), Wanted::default());
        // Shown twice and hidden once, it is shown.
        let seen = Source::image("logo.png");
        assert_eq!(wanted(&[logo, seen]).paths.len(), 1);
    }

    /// A folder on a share that is off holds up its own show and nothing else: an
    /// animation beside it plays on, and the show leaves the scene when asked to.
    #[test]
    fn a_slideshow_whose_folder_does_not_answer_holds_up_nothing_else() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("dance.gif");
        let frame = |v: u8| {
            let picture = image::RgbaImage::from_pixel(4, 4, image::Rgba([v, v, v, 255]));
            let delay = image::Delay::from_numer_denom_ms(50, 1);
            image::Frame::from_parts(picture, 0, 0, delay)
        };
        let mut gif = Vec::new();
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
        encoder
            .set_repeat(image::codecs::gif::Repeat::Infinite)
            .and_then(|()| encoder.encode_frames([frame(0), frame(255)]))
            .expect("a gif");
        drop(encoder);
        std::fs::write(&path, gif).expect("written");
        let path = path.to_string_lossy().into_owned();
        let stage = Arc::new(Stage::default());
        let player = ImagePlayer::listing(Arc::clone(&stage), Arc::new(SystemClock::new()), |_| {
            std::thread::sleep(Duration::from_secs(20));
            Err(io::ErrorKind::TimedOut.into())
        });
        let scene = [Source::slideshow("share"), Source::image(path.clone())];
        player.show(wanted(&scene));
        let began = std::time::Instant::now();
        let mut seen = std::collections::HashSet::new();
        while seen.len() < 4 {
            assert!(began.elapsed() < Duration::from_secs(5), "{seen:?} shown");
            seen.extend(stage.images().get(&path).map(|shown| shown.time));
            std::thread::sleep(Duration::from_millis(5));
        }
        player.show(Wanted::default());
        while stage.images().contains_key(&path) {
            assert!(began.elapsed() < Duration::from_secs(10), "never left");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(player);
        assert!(began.elapsed() < Duration::from_secs(10), "it waits");
    }

    /// What a show's thread does after it left is not seen.
    #[test]
    fn a_show_that_left_puts_nothing_back() {
        let stage = Arc::new(Stage::default());
        let picture = || {
            Some(Stamped {
                time: Timestamp::ZERO,
                value: Bgra {
                    width: 1,
                    height: 1,
                    data: vec![0; 4].into(),
                },
            })
        };
        let left = Place::new("show".into(), Arc::clone(&stage));
        left.put(picture());
        assert_eq!(stage.images().len(), 1);
        left.close();
        left.put(picture());
        assert!(stage.images().is_empty());
        let next = Place::new("show".into(), Arc::clone(&stage));
        next.put(picture());
        left.put(None);
        assert_eq!(stage.images().len(), 1, "the one started since stays");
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
