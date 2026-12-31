//! The compositor: draws every Studio source into the frame the
//! encoder takes, with a fast path when only the game is shown.
//!
//! [`Composed`] wraps a [`CaptureSource`]: the game's frames go in, composited frames
//! come out, so the pipeline, encoder, buffer and saver need no change. It reads the
//! scene and the camera's newest frame from a shared [`Stage`] on every call, so a
//! scene change swaps in on the next frame. It runs a capture of each display and window the
//! scene shows beside the game's, on the same device, so their frames never
//! leave the GPU either. A [`Compositor`] does the drawing:
//! [`cpu::CpuCompositor`] on any OS (tests, self-test), `d3d11::D3d11Compositor` on
//! Windows, on the device capture and encode already share.

pub mod cpu;
#[cfg(windows)]
pub mod d3d11;
pub mod filter;
pub mod images;
pub mod mask;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use glint_capture::{CaptureError, CaptureSource, Frame, Reading, THUMBNAIL};
use glint_core::clock::{Clock, Timestamp};
use glint_core::media::Bgra;
use glint_core::scene::{self, Kind, Layer, Source};

/// A value and when it was made, so a consumer can tell a new one from the last.
#[derive(Clone, Debug)]
pub struct Stamped<T> {
    /// When.
    pub time: Timestamp,
    /// What.
    pub value: T,
}

/// What the compositor draws besides the game, shared with the threads that feed it.
#[derive(Debug, Default)]
pub struct Stage {
    /// The scene as drawn and how many times it changed.
    sources: Mutex<(u64, Arc<[Source]>)>,
    /// The scene as given, and the camera the webcam records: together they make
    /// the scene as drawn ([`scene::webcam_shared`]).
    given: Mutex<(Arc<[Source]>, Option<String>)>,
    webcam: Mutex<Option<Stamped<Bgra>>>,
    images: Mutex<BTreeMap<String, Stamped<Bgra>>>,
    /// The frame's size, once a compositor draws it: words are drawn to fit it.
    frame: Mutex<Option<(u32, u32)>>,
}

impl Stage {
    /// A stage showing `sources`.
    pub fn new(sources: &[Source]) -> Self {
        Self {
            sources: Mutex::new((0, sources.into())),
            given: Mutex::new((sources.into(), None)),
            ..Self::default()
        }
    }

    /// Swaps in a new scene; the next frame shows it.
    pub fn set_sources(&self, sources: &[Source]) {
        if let Ok(mut given) = self.given.lock() {
            given.0 = sources.into();
            self.draw(&given.0, given.1.as_deref());
        }
    }

    /// The camera the webcam records, by name, from before it opens until it stops
    /// (`None`): a device source naming it shows the webcam's frames.
    pub fn set_webcam_camera(&self, camera: Option<String>) {
        if let Ok(mut given) = self.given.lock()
            && given.1 != camera
        {
            given.1 = camera;
            self.draw(&given.0, given.1.as_deref());
        }
    }

    /// The camera the webcam records, if it does.
    pub fn webcam_camera(&self) -> Option<String> {
        self.given.lock().ok().and_then(|g| g.1.clone())
    }

    fn draw(&self, sources: &[Source], camera: Option<&str>) {
        if let Ok(mut slot) = self.sources.lock() {
            *slot = (slot.0 + 1, scene::webcam_shared(sources, camera).into());
        }
    }

    /// The scene now, and its generation (bumped by every [`Stage::set_sources`]).
    pub fn sources(&self) -> (u64, Arc<[Source]>) {
        self.sources
            .lock()
            .map(|s| (s.0, Arc::clone(&s.1)))
            .unwrap_or_else(|_| (0, Arc::from(Vec::new())))
    }

    /// The camera's newest frame, from the camera thread.
    pub fn set_webcam(&self, frame: Option<Stamped<Bgra>>) {
        if let Ok(mut slot) = self.webcam.lock() {
            *slot = frame;
        }
    }

    /// The camera's newest frame, if it runs.
    pub fn webcam(&self) -> Option<Stamped<Bgra>> {
        self.webcam.lock().ok().and_then(|w| w.clone())
    }

    /// The camera's newest frame where `sources` show it: recorded but hidden there,
    /// it changes nothing the frame shows.
    fn webcam_in(&self, sources: &[Source]) -> Option<Stamped<Bgra>> {
        let shown = |s: &Source| s.kind == Kind::Webcam && s.visible && s.opacity > 0.0;
        sources.iter().any(shown).then(|| self.webcam())?
    }

    /// An image's current frame, by its path; `None` removes it.
    pub fn set_image(&self, path: &str, frame: Option<Stamped<Bgra>>) {
        if let Ok(mut images) = self.images.lock() {
            match frame {
                Some(frame) => images.insert(path.to_owned(), frame),
                None => images.remove(path),
            };
        }
    }

    /// Every image's current frame, by path.
    pub fn images(&self) -> BTreeMap<String, Stamped<Bgra>> {
        self.images.lock().map(|i| i.clone()).unwrap_or_default()
    }

    /// The size of the frames drawn, from the compositor.
    pub fn set_frame(&self, size: (u32, u32)) {
        if let Ok(mut slot) = self.frame.lock() {
            *slot = Some(size);
        }
    }

    /// The size of the frames drawn, once a compositor has said.
    pub fn frame(&self) -> Option<(u32, u32)> {
        self.frame.lock().ok().and_then(|f| *f)
    }
}

/// Why compositing failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ComposeError {
    /// The GPU refused. Carries the reason.
    #[error("compositor: {0}")]
    Failed(String),
}

impl From<ComposeError> for CaptureError {
    fn from(error: ComposeError) -> Self {
        CaptureError::Graphics(error.to_string())
    }
}

/// Captured pictures that stay where they were captured (on the GPU on Windows): the
/// game's, and each shown display's and window's by its capture key.
pub struct Live<'a, I> {
    /// The game's frame.
    pub game: &'a I,
    /// Each display's and window's newest frame, by capture key.
    pub captures: &'a BTreeMap<String, I>,
}

impl<'a, I> Live<'a, I> {
    /// The captured picture a layer of `sources` shows, if it shows one.
    pub fn of(&self, layer: &Layer, sources: &[Source]) -> Option<&'a I> {
        match layer.kind {
            Kind::Game => Some(self.game),
            Kind::Display | Kind::Window | Kind::Video | Kind::Device => sources
                .get(layer.index)
                .and_then(Source::capture_key)
                .and_then(|key| self.captures.get(&key)),
            Kind::Webcam | Kind::Image | Kind::Color | Kind::Text | Kind::Slideshow => None,
        }
    }
}

/// Where a color source's pixel is kept among the images: never a file's path.
pub fn color_key(color: &str) -> String {
    format!("\0color:{color}")
}

/// One pixel of `color`, sampled stretched to fill a color source's place.
fn color_pixel(color: &str) -> Stamped<Bgra> {
    let [r, g, b, _] = scene::parse_color(color);
    Stamped {
        time: Timestamp::ZERO,
        value: Bgra {
            width: 1,
            height: 1,
            data: Arc::from([b, g, r, 255]),
        },
    }
}

/// Pixels for the layers that are not the game, by layer kind and image path.
pub struct Inputs<'a> {
    /// The camera's frame.
    pub webcam: Option<&'a Stamped<Bgra>>,
    /// Each image's frame, by path.
    pub images: &'a BTreeMap<String, Stamped<Bgra>>,
    /// The scene the layers came from, for image paths.
    pub sources: &'a [Source],
}

impl Inputs<'_> {
    /// The pixels of a non-game layer, if it has any.
    pub fn of(&self, layer: &Layer) -> Option<&Stamped<Bgra>> {
        match layer.kind {
            Kind::Webcam => self.webcam,
            Kind::Image => self
                .sources
                .get(layer.index)
                .and_then(|s| self.images.get(&s.path)),
            Kind::Color => self
                .sources
                .get(layer.index)
                .and_then(|s| self.images.get(&color_key(&s.color))),
            Kind::Text => self
                .sources
                .get(layer.index)
                .and_then(Source::text_key)
                .and_then(|key| self.images.get(&key)),
            Kind::Slideshow => self
                .sources
                .get(layer.index)
                .and_then(Source::slides_key)
                .and_then(|key| self.images.get(&key)),
            Kind::Game | Kind::Display | Kind::Window | Kind::Video | Kind::Device => None,
        }
    }
}

/// Draws layers into one frame.
pub trait Compositor: Send {
    /// The frame type, the same as the capture source's and the encoder's.
    type Image: Clone;

    /// Draws `layers` (back to front) into a new `frame`-sized image. The game's and
    /// the captures' layers sample `live`; the others sample `inputs`.
    fn compose(
        &mut self,
        frame: (u32, u32),
        layers: &[Layer],
        live: &Live<'_, Self::Image>,
        inputs: &Inputs<'_>,
    ) -> Result<Self::Image, ComposeError>;

    /// The game is shown alone and nothing is drawn: what was kept to draw with goes.
    fn release(&mut self) {}
}

/// Starts capturing what a source names: a display by its device name (empty: the
/// main display), a window by its app's executable.
pub type OpenCapture<I> =
    Box<dyn FnMut(Kind, &str) -> Result<Box<dyn CaptureSource<Image = I>>, CaptureError> + Send>;

/// How captures are opened, and the clock their retries are timed by.
struct Opener<I> {
    open: OpenCapture<I>,
    clock: Arc<dyn Clock>,
}

/// A capture that failed to open, or stopped, is tried again after this long.
pub const CAPTURE_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

/// One display or window the scene shows: its capture, its newest frame, when it
/// last failed, and whether that was logged.
struct Screen<I> {
    capture: Option<Box<dyn CaptureSource<Image = I>>>,
    frame: Option<Frame<I>>,
    failed: Option<Timestamp>,
    told: bool,
}

impl<I> Default for Screen<I> {
    fn default() -> Self {
        Self {
            capture: None,
            frame: None,
            failed: None,
            told: false,
        }
    }
}

/// What the last composite was made from, to tell whether anything changed.
#[derive(Clone, Debug, Default, PartialEq)]
struct Made {
    game: Option<Timestamp>,
    captures: Vec<(String, Timestamp)>,
    webcam: Option<Timestamp>,
    images: Vec<(String, Timestamp)>,
    sources: u64,
}

/// A capture source whose frames are the scene composited over the game.
pub struct Composed<C, K>
where
    C: CaptureSource,
    C::Image: Send,
    K: Compositor<Image = C::Image>,
{
    capture: C,
    compositor: K,
    stage: Arc<Stage>,
    output: (u32, u32),
    game: Option<Frame<C::Image>>,
    /// Whether the scene's game source shows the capture: not for the desktop
    /// captured only because the scene shows a display.
    game_shown: bool,
    made: Made,
    passthrough: bool,
    opener: Option<Opener<C::Image>>,
    screens: BTreeMap<String, Screen<C::Image>>,
    /// The displays `capture` itself captures, by key: a source showing one shows
    /// its frames, and no second capture of the same display runs beside it.
    held: Vec<String>,
    texts: Drawn,
}

impl<C, K> Composed<C, K>
where
    C: CaptureSource,
    C::Image: Clone + Send,
    K: Compositor<Image = C::Image>,
{
    /// Composites `stage` over `capture` into `output`-sized frames. The output
    /// never follows the game's window: a resized window is fitted into the same
    /// frame by the scene, so the stream and the buffer carry on.
    pub fn new(capture: C, compositor: K, stage: Arc<Stage>, output: (u32, u32)) -> Self {
        stage.set_frame(output);
        Self {
            capture,
            compositor,
            stage,
            output,
            game: None,
            game_shown: true,
            made: Made::default(),
            passthrough: false,
            opener: None,
            screens: BTreeMap::new(),
            held: Vec::new(),
            texts: BTreeMap::new(),
        }
    }

    /// `capture` is of the display these keys name ([`scene::Source::capture_key`]).
    #[must_use]
    pub fn holding(mut self, displays: Vec<String>) -> Self {
        self.held = displays;
        self
    }

    /// Lets the scene show displays and windows, each captured by `open` while it is
    /// shown; `clock` times the retries of one that fails.
    #[must_use]
    pub fn with_captures(mut self, open: OpenCapture<C::Image>, clock: Arc<dyn Clock>) -> Self {
        self.opener = Some(Opener { open, clock });
        self
    }

    /// Whether the scene's game source shows what `capture` captures. Hidden,
    /// the capture still paces the frames, and the rest of the scene shows alone.
    #[must_use]
    pub fn with_game_shown(mut self, shown: bool) -> Self {
        self.game_shown = shown;
        self
    }

    /// Keeps a capture running for each display and window `sources` show, and
    /// takes their newest frames. One that cannot be opened, or stops, is left out and
    /// tried again after [`CAPTURE_RETRY`]; the game's capture goes on regardless.
    fn poll_captures(&mut self, sources: &[Source]) {
        let mut wanted = scene::captures_shown(sources);
        self.screens.retain(|key, _| wanted.contains(key));
        for key in self.held.iter().filter(|key| wanted.remove(*key)) {
            let screen = self.screens.entry(key.clone()).or_default();
            screen.frame.clone_from(&self.game);
        }
        let Some(opener) = &mut self.opener else {
            return;
        };
        let now = opener.clock.now();
        for key in wanted {
            let Some((kind, target)) = scene::capture_of(&key) else {
                continue;
            };
            let screen = self.screens.entry(key.clone()).or_default();
            let due = screen
                .failed
                .is_none_or(|at| now.saturating_since(at) >= CAPTURE_RETRY);
            if screen.capture.is_none() && due {
                match (opener.open)(kind, target) {
                    Ok(capture) => {
                        screen.capture = Some(capture);
                        screen.failed = None;
                    }
                    Err(error) => {
                        // Told once until it shows: an app closed for an hour, or a
                        // card left unplugged, which opens and fails its first frame,
                        // would otherwise fill the log every few seconds.
                        if !std::mem::replace(&mut screen.told, true) {
                            tracing::warn!(%key, %error, "not captured");
                        }
                        screen.failed = Some(now);
                    }
                }
            }
            if let Some(capture) = &mut screen.capture {
                match capture.latest() {
                    Ok(Some(frame)) => {
                        screen.frame = Some(frame);
                        screen.told = false;
                    }
                    Ok(None) => {}
                    Err(error) => {
                        if !std::mem::replace(&mut screen.told, true) {
                            tracing::warn!(%key, %error, "capture stopped");
                        }
                        screen.capture = None;
                        screen.frame = None;
                        screen.failed = Some(now);
                    }
                }
            }
        }
    }

    /// The captures shown now, by key.
    pub fn captures(&self) -> Vec<String> {
        self.screens.keys().cloned().collect()
    }

    /// The wrapped source.
    pub fn inner(&self) -> &C {
        &self.capture
    }

    /// Whether the last frame was the game's own.
    pub fn passthrough(&self) -> bool {
        self.passthrough
    }
}

/// Each text source's last drawing and its key, by its place in the scene: shown
/// while changed words are drawn again, so they never drop out of a frame.
type Drawn = BTreeMap<usize, (String, Stamped<Bgra>)>;

/// Puts each text's last drawing among the `images` while its new one is made. One
/// changed while nobody sees it has none: its old words would be recorded when it
/// shows again.
fn stand_in(texts: &mut Drawn, sources: &[Source], images: &mut BTreeMap<String, Stamped<Bgra>>) {
    texts.retain(|index, (drawn, _)| {
        sources.get(*index).is_some_and(|s| {
            let seen = s.visible && s.opacity > 0.0;
            s.kind == Kind::Text && (seen || s.text_key().as_ref() == Some(drawn))
        })
    });
    for (index, source) in sources.iter().enumerate() {
        let Some(key) = source.text_key() else {
            continue;
        };
        match images.get(&key) {
            Some(drawn) => {
                texts.insert(index, (key, drawn.clone()));
            }
            None => {
                if let Some((_, last)) = texts.get(&index) {
                    images.insert(key, last.clone());
                }
            }
        }
    }
}

impl<C, K> CaptureSource for Composed<C, K>
where
    C: CaptureSource,
    C::Image: Clone + Send,
    K: Compositor<Image = C::Image>,
{
    type Image = C::Image;

    fn describe(&self) -> String {
        self.capture.describe()
    }

    fn latest(&mut self) -> Result<Option<Frame<Self::Image>>, CaptureError> {
        if let Some(frame) = self.capture.latest()? {
            self.game = Some(frame);
        }
        let (generation, sources) = self.stage.sources();
        self.poll_captures(&sources);
        let Some(game) = &self.game else {
            return Ok(None);
        };
        let webcam = self.stage.webcam_in(&sources);
        let mut images = self.stage.images();
        for source in sources.iter().filter(|s| s.kind == Kind::Color) {
            images
                .entry(color_key(&source.color))
                .or_insert_with(|| color_pixel(&source.color));
        }
        stand_in(&mut self.texts, &sources, &mut images);
        let shown: BTreeMap<String, C::Image> = self
            .screens
            .iter()
            .filter_map(|(name, s)| Some((name.clone(), s.frame.as_ref()?.image.clone())))
            .collect();
        let made = Made {
            game: Some(game.time),
            captures: self
                .screens
                .iter()
                .filter_map(|(name, s)| Some((name.clone(), s.frame.as_ref()?.time)))
                .collect(),
            webcam: webcam.as_ref().map(|w| w.time),
            images: images.iter().map(|(p, f)| (p.clone(), f.time)).collect(),
            sources: generation,
        };
        if made == self.made {
            return Ok(None);
        }
        self.made = made;

        let game_size = (game.width, game.height);
        let inputs = Inputs {
            webcam: webcam.as_ref(),
            images: &images,
            sources: &sources,
        };
        let screens = &self.screens;
        let game_shown = self.game_shown;
        let layers = scene::layers(&sources, self.output, |index, source| match source.kind {
            Kind::Game => game_shown.then_some(game_size),
            Kind::Display | Kind::Window | Kind::Video | Kind::Device => source
                .capture_key()
                .and_then(|key| screens.get(&key))
                .and_then(|s| s.frame.as_ref())
                .map(|f| (f.width, f.height)),
            Kind::Webcam => inputs.webcam.map(|w| (w.value.width, w.value.height)),
            Kind::Image => sources
                .get(index)
                .and_then(|s| images.get(&s.path))
                .map(|f| (f.value.width, f.value.height)),
            // The frame's shape: filling it, or a part of it.
            Kind::Color => Some(self.output),
            Kind::Text => source
                .text_key()
                .and_then(|key| images.get(&key))
                .map(|f| (f.value.width, f.value.height)),
            // Its canvas: the first picture's shape.
            Kind::Slideshow => source
                .slides_key()
                .and_then(|key| images.get(&key))
                .map(|f| (f.value.width, f.value.height)),
        });
        self.passthrough = scene::is_passthrough(&layers, self.output, game_size);
        if self.passthrough {
            self.compositor.release();
            return Ok(Some(game.clone()));
        }
        let live = Live {
            game: &game.image,
            captures: &shown,
        };
        let image = self
            .compositor
            .compose(self.output, &layers, &live, &inputs)?;
        Ok(Some(Frame {
            image,
            // The game's capture time: a frame recomposited for the camera alone is
            // not new game content, so stall detection still watches the game.
            time: game.time,
            width: self.output.0,
            height: self.output.1,
        }))
    }

    fn thumbnail(&mut self, image: &Self::Image, least: (u32, u32)) -> Option<Reading> {
        self.capture.thumbnail(image, least)
    }

    fn source_thumbnail(&mut self, least: (u32, u32)) -> Option<Reading> {
        let image = self.game.as_ref()?.image.clone();
        self.capture.thumbnail(&image, least)
    }

    fn capture_thumbnail(&mut self, key: &str) -> Option<Reading> {
        let screen = self.screens.get_mut(key)?;
        let image = screen.frame.as_ref()?.image.clone();
        match screen.capture.as_mut() {
            Some(capture) => capture.thumbnail(&image, THUMBNAIL),
            None => self.capture.thumbnail(&image, THUMBNAIL),
        }
    }
}

#[cfg(test)]
mod tests;
