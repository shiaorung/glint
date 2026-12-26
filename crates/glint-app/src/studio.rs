//! Studio, as pure state: the profile being edited, the selection,
//! direct manipulation with snapping, and undo. Positions are in frame pixels (the
//! clip's own pixels); the view maps them to the screen. The math is glint-core's
//! (`scene`, `studio`), the same the service composites with.

use glint_core::config::{Webcam, pick_camera};
use glint_core::ipc::{AppWindow, Display, display_named};
use glint_core::profiles::{MAX_SCENES, Output, Profile, Scene};
use glint_core::scene::{
    self, Anchor, Bounds, HEIGHT_RANGE, Kind, Layer, PxRect, SAFE_MARGIN, Shape, Source, WIDTH_MAX,
    wrap_degrees,
};

use crate::field::Field;
use glint_core::studio::{self, Corner, Guide, History, Targets};

/// What a press on the canvas took hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grab {
    /// The whole source.
    Move,
    /// A corner, to resize.
    Resize(Corner),
    /// The turn handle above it.
    Turn,
}

/// How near the selection's handles a press takes hold of them, frame px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// How far from a handle's center a press still takes it.
    pub handle: f32,
    /// How far the turn handle stands above the box's top edge.
    pub turn: f32,
}

/// What undo keeps: every scene, and the one that shows. An edit to one
/// scene comes back to that scene, wherever the profile has switched since.
type Snapshot = (Vec<Scene>, u32);

#[derive(Clone, Debug)]
struct Drag {
    index: usize,
    grab: Grab,
    /// Its box when taken.
    start: PxRect,
    /// Its turn when taken, degrees.
    degrees: f32,
    /// Whether it has a bounding box, whose sides resize on their own.
    boxed: bool,
    pointer: (f32, f32),
    before: Snapshot,
    moved: bool,
    /// Its box at the last step, and where the hand alone put it: unsnapped.
    last: Option<(PxRect, PxRect)>,
}

/// What an edit changed, for the caller to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Nothing to send.
    None,
    /// The scene: hot, shows on the next frame.
    Scene,
    /// The output: cold, restarts the encoder.
    Output,
}

/// Most characters a scene's name keeps.
pub const SCENE_NAME_MAX: usize = 32;

/// The camera's size when it is off, so it can still be placed.
pub const WEBCAM_PLACEHOLDER: (u32, u32) = (1280, 720);
/// A display's size before the service has said, so it can still be placed.
pub const DISPLAY_PLACEHOLDER: (u32, u32) = (1920, 1080);
/// One of a text source's looks, each on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Bold letters.
    Bold,
    /// An edge around them.
    Outline,
    /// A shadow under them.
    Shadow,
}

/// A text's looks, in the order offered.
pub const LOOKS: [Look; 3] = [Look::Bold, Look::Outline, Look::Shadow];

/// How long a slideshow's pictures can each show, ms: quick, the default, slow,
/// and nearly still.
pub const PACES: [u32; 4] = [3000, 5000, 10_000, 30_000];

/// A window's shape before its first frame, so it can still be placed.
pub const WINDOW_PLACEHOLDER: (u32, u32) = (1280, 720);

/// A video's shape before its first frame: most are 16:9.
pub const VIDEO_PLACEHOLDER: (u32, u32) = (1920, 1080);

/// A video capture device's shape before its first frame: most send 16:9.
pub const DEVICE_PLACEHOLDER: (u32, u32) = (1920, 1080);
/// The game's size before anything is known about it.
pub const GAME_FALLBACK: (u32, u32) = (1920, 1080);

/// What Studio's live preview asks the service for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewPlan {
    /// How often a frame is asked for.
    pub every: std::time::Duration,
    /// The box each frame is fitted within (never enlarged).
    pub size: (u32, u32),
}

/// The preview choices Studio offers: frames a second and height, where 0 follows the
/// output. The lightest is the old fixed preview.
pub const PREVIEWS: [(u32, u32); 4] = [(15, 540), (30, 720), (60, 1080), (0, 0)];

/// Studio's state.
#[derive(Clone, Debug)]
pub struct Studio {
    /// The profile being edited.
    pub profile: Profile,
    /// The selected source.
    pub selected: Option<usize>,
    /// Lines the dragged source lines up with.
    pub guides: Vec<Guide>,
    /// The game's size, from the service or its reference frame.
    pub game: (u32, u32),
    /// The camera's size, while it runs.
    pub webcam: Option<(u32, u32)>,
    /// Each loaded image's size, by path.
    pub images: std::collections::BTreeMap<String, (u32, u32)>,
    /// The displays connected, from the service.
    pub displays: Vec<Display>,
    /// The apps with a window that can be added, from the service.
    pub windows: Vec<AppWindow>,
    /// The video capture devices, by name, from the service.
    pub devices: Vec<String>,
    /// The apps with sound open, from the service.
    pub sounding: Vec<AppWindow>,
    /// The camera the webcam records while it does, from the service: a device
    /// source naming it shows the webcam.
    pub webcam_camera: Option<String>,
    /// Each display's and window's picture size, by capture key, from the preview.
    pub captured: std::collections::BTreeMap<String, (u32, u32)>,
    /// Each text source's drawn size, by its words' key.
    pub texts: std::collections::BTreeMap<String, (u32, u32)>,
    /// Each slideshow's canvas, its folder's first picture's size, by its key.
    pub shows: std::collections::BTreeMap<String, (u32, u32)>,
    /// The config's frame rate, for an output that leaves it at 0.
    pub config_fps: u32,
    /// The config's recorded height, for an output that sets no size (0: the game's).
    pub config_height: u32,
    drag: Option<Drag>,
    /// A source's row being dragged in the layers panel: the order before it.
    lifted: Option<(usize, Snapshot)>,
    history: History<Snapshot>,
    /// The selected source moved along the list, forward, back or by its row:
    /// where it was and where it is, until [`Studio::take_moved`] reads it, so its
    /// lens and box stay its own.
    moved: Option<(usize, usize)>,
}

/// One thing a source can capture, in its chooser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    /// What it is, as the source or the camera's setting names it; none is the camera
    /// off.
    pub target: Option<String>,
    /// Whether it is what the source captures now.
    pub on: bool,
}

/// Whether what a source of `kind` captures is chosen.
pub fn chooses(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Webcam | Kind::Device | Kind::Display | Kind::Window
    )
}

impl Studio {
    /// Studio editing `profile`.
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            selected: None,
            guides: Vec::new(),
            game: GAME_FALLBACK,
            webcam: None,
            images: std::collections::BTreeMap::new(),
            displays: Vec::new(),
            windows: Vec::new(),
            devices: Vec::new(),
            sounding: Vec::new(),
            webcam_camera: None,
            captured: std::collections::BTreeMap::new(),
            texts: std::collections::BTreeMap::new(),
            shows: std::collections::BTreeMap::new(),
            config_fps: 60,
            config_height: 0,
            drag: None,
            lifted: None,
            history: History::new(),
            moved: None,
        }
    }

    /// Where the selected source was and is, if it moved along the list since this
    /// was last asked: the same source at another place.
    pub fn take_moved(&mut self) -> Option<(usize, usize)> {
        self.moved.take()
    }

    /// The selected source went from `from` to `to`: after any move not yet read,
    /// from where it first was.
    fn went(&mut self, from: usize, to: usize) {
        let first = self.moved.map_or(from, |(was, _)| was);
        self.moved = Some((first, to));
    }

    /// Adds a source and selects it: the game at the back (it fills the frame),
    /// anything else on top.
    pub fn add(&mut self, source: Source) -> Edit {
        let back = source.kind == Kind::Game;
        let edit = self.change(|sources, _| {
            if back {
                sources.insert(0, source);
            } else {
                sources.push(source);
            }
            true
        });
        self.selected = Some(if back {
            0
        } else {
            self.profile.sources().len() - 1
        });
        edit
    }

    fn size_of(&self, s: &Source) -> Option<(u32, u32)> {
        match s.kind {
            Kind::Game => Some(self.game),
            Kind::Webcam => Some(self.webcam.unwrap_or(WEBCAM_PLACEHOLDER)),
            Kind::Image => self.images.get(&s.path).copied(),
            Kind::Display => Some(
                display_named(&self.displays, &s.target)
                    .map_or(DISPLAY_PLACEHOLDER, |d| (d.width.max(1), d.height.max(1))),
            ),
            Kind::Window => Some(
                s.capture_key()
                    .and_then(|key| self.captured.get(&key).copied())
                    .unwrap_or(WINDOW_PLACEHOLDER),
            ),
            Kind::Video => Some(
                s.capture_key()
                    .and_then(|key| self.captured.get(&key).copied())
                    .unwrap_or(VIDEO_PLACEHOLDER),
            ),
            Kind::Device => Some(
                s.capture_key()
                    .and_then(|key| self.captured.get(&key).copied())
                    .unwrap_or(DEVICE_PLACEHOLDER),
            ),
            Kind::Color => Some(self.frame()),
            Kind::Text => s.text_key().and_then(|key| self.texts.get(&key).copied()),
            Kind::Slideshow => s.slides_key().and_then(|key| self.shows.get(&key).copied()),
        }
    }

    /// The clip's frame size: against the main display, as the service records it,
    /// whatever the game's own size.
    pub fn frame(&self) -> (u32, u32) {
        let output = self
            .profile
            .output
            .with_defaults(self.config_height, self.config_fps);
        let canvas = glint_core::profiles::canvas(&self.displays).unwrap_or(self.game);
        let (w, h, _) = output.resolve(canvas, self.config_fps);
        (w, h)
    }

    fn frame_f(&self) -> (f32, f32) {
        let (w, h) = self.frame();
        (w as f32, h as f32)
    }

    /// Every source's layer in the frame. Unlike the clip, the camera is laid out
    /// even while off, so it can be placed; images without pixels are left out.
    pub fn layers(&self) -> Vec<Layer> {
        scene::layers(&self.drawn(), self.frame(), |_, s| self.size_of(s))
    }

    /// The scene as the service draws it: a device source naming the camera the
    /// webcam records is that webcam.
    fn drawn(&self) -> Vec<Source> {
        scene::webcam_shared(self.profile.sources(), self.webcam_camera.as_deref())
    }

    /// Hidden sources too (drawn faintly), so they can be selected and shown again.
    pub fn all_layers(&self) -> Vec<Layer> {
        let mut sources = self.drawn();
        for s in &mut sources {
            s.visible = true;
            s.opacity = s.opacity.max(0.01);
        }
        scene::layers(&sources, self.frame(), |_, s| self.size_of(s))
    }

    /// Source `index`'s layer, hidden or not.
    pub fn layer_of(&self, index: usize) -> Option<Layer> {
        self.all_layers().into_iter().find(|l| l.index == index)
    }

    fn rect_of(&self, index: usize) -> Option<PxRect> {
        self.layer_of(index).map(|l| l.boxed)
    }

    /// Whether source `index` is locked: held still on the canvas and from
    /// the keys.
    pub fn locked(&self, index: usize) -> bool {
        self.profile
            .sources()
            .get(index)
            .is_some_and(|s| s.transform.locked)
    }

    /// Where the selection's turn handle is drawn, frame px: `reach` above the
    /// middle of its box's top edge, turned with it.
    pub fn turn_handle(layer: &Layer, reach: f32) -> (f32, f32) {
        let b = layer.boxed;
        layer.turned((b.x + b.w / 2.0, b.y - reach))
    }

    /// What is at `p` (frame px): a handle of the selection within `reach`, unless
    /// it is locked, else the topmost source's box as drawn.
    pub fn hit(&self, p: (f32, f32), reach: Reach) -> Option<(usize, Grab)> {
        if let Some(index) = self.selected
            && !self.locked(index)
            && let Some(layer) = self.layer_of(index)
        {
            let near = |(cx, cy): (f32, f32)| {
                (p.0 - cx).abs() <= reach.handle && (p.1 - cy).abs() <= reach.handle
            };
            if near(Self::turn_handle(&layer, reach.turn)) {
                return Some((index, Grab::Turn));
            }
            // Clockwise from the top-left, as `corners` gives them.
            let corners = [
                Corner::TopLeft,
                Corner::TopRight,
                Corner::BottomRight,
                Corner::BottomLeft,
            ];
            for (corner, at) in corners.into_iter().zip(layer.corners()) {
                if near(at) {
                    return Some((index, Grab::Resize(corner)));
                }
            }
        }
        self.all_layers()
            .iter()
            .rev()
            .find(|l| l.contains(p))
            .map(|l| (l.index, Grab::Move))
    }

    /// A press at `p`: selects and takes hold of what is there, or clears the
    /// selection. A locked source is selected and stays put. Returns whether the
    /// selection changed.
    pub fn press(&mut self, p: (f32, f32), reach: Reach) -> bool {
        let before = self.selected;
        match self.hit(p, reach) {
            Some((index, grab)) => {
                self.selected = Some(index);
                if !self.locked(index)
                    && let Some(layer) = self.layer_of(index)
                {
                    let boxed = self
                        .profile
                        .sources()
                        .get(index)
                        .is_some_and(|s| s.transform.bounds != Bounds::None);
                    self.drag = Some(Drag {
                        index,
                        grab,
                        start: layer.boxed,
                        degrees: layer.rotation,
                        boxed,
                        pointer: p,
                        before: self.snapshot(),
                        moved: false,
                        last: None,
                    });
                }
            }
            None => self.selected = None,
        }
        before != self.selected
    }

    /// Whether a source is being dragged.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Whether a source dragged has moved: pressed and held still, it has not.
    pub fn carrying(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moved)
    }

    /// What the drag holds, while a source is dragged.
    pub fn grabbed(&self) -> Option<Grab> {
        self.drag.as_ref().map(|d| d.grab)
    }

    /// The pointer moved to `p` while pressed. An upright source's edges snap
    /// within `snap` frame px; a turned one lines up with nothing. The turn handle
    /// holds to `steps` (a step and how near, degrees) unless it is `None`.
    pub fn drag_to(&mut self, p: (f32, f32), snap: f32, steps: Option<(f32, f32)>) {
        let frame = self.frame_f();
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let delta = (p.0 - drag.pointer.0, p.1 - drag.pointer.1);
        if !drag.moved && delta.0.abs() < 1.0 && delta.1.abs() < 1.0 {
            return;
        }
        drag.moved = true;
        let (index, grab, start, degrees) = (drag.index, drag.grab, drag.start, drag.degrees);
        let (boxed, pointer) = (drag.boxed, drag.pointer);
        let min = HEIGHT_RANGE.0 * frame.1;
        if grab == Grab::Turn {
            let turn = studio::turn_to(start.center(), pointer, p, degrees, steps);
            self.guides.clear();
            if let Some(source) = self.profile.sources_mut().get_mut(index) {
                source.transform.rotation = turn;
            }
            return;
        }
        let (rect, guides, free) = if degrees == 0.0 {
            let others: Vec<PxRect> = self
                .layers()
                .iter()
                .filter(|l| l.index != index)
                .map(Layer::drawn)
                .collect();
            let targets = Targets::new(frame, SAFE_MARGIN * frame.1, &others);
            // Where the snap puts it, and where the hand alone would.
            let place = |targets: &Targets, snap: f32| match grab {
                Grab::Resize(corner) if boxed => {
                    studio::stretch(start, corner, delta, targets, snap, min)
                }
                Grab::Resize(corner) => studio::resize(start, corner, delta, targets, snap, min),
                Grab::Move | Grab::Turn => studio::drag(start, delta, targets, snap),
            };
            let (rect, guides) = place(&targets, snap);
            (rect, guides, place(&Targets::default(), 0.0).0)
        } else {
            let rect = match grab {
                Grab::Resize(corner) => {
                    studio::resize_turned(start, degrees, corner, delta, boxed, min)
                }
                Grab::Move | Grab::Turn => {
                    PxRect::new(start.x + delta.0, start.y + delta.1, start.w, start.h)
                }
            };
            (rect, Vec::new(), rect)
        };
        self.guides = guides;
        if let Some(drag) = self.drag.as_mut() {
            drag.last = Some((rect, free));
        }
        if let Some(source) = self.profile.sources_mut().get_mut(index) {
            source.placement = studio::place(rect, frame);
        }
    }

    /// The source being dragged, its box at the last step, and where the hand alone
    /// put it (unsnapped): what the magnet glides between.
    pub fn pull(&self) -> Option<(usize, PxRect, PxRect)> {
        let drag = self.drag.as_ref()?;
        drag.last.map(|(snapped, free)| (drag.index, snapped, free))
    }

    /// The pointer let go. A move, a resize or a new order is recorded for undo (one
    /// step for the whole drag) and sent.
    pub fn release(&mut self) -> Edit {
        self.guides.clear();
        if let Some((_, before)) = self.lifted.take()
            && before != self.snapshot()
        {
            self.history.record(&before);
            return Edit::Scene;
        }
        match self.drag.take() {
            Some(drag) if drag.moved => {
                self.history.record(&drag.before);
                Edit::Scene
            }
            _ => Edit::None,
        }
    }

    /// The drag is called off: the source is back where, and on the layer, it was
    /// taken, still selected; nothing is recorded or sent. Which one, and its box
    /// where it was let go of and where it is, for one moved on the canvas.
    pub fn call_off(&mut self) -> Option<(usize, PxRect, PxRect)> {
        self.guides.clear();
        if let Some((from, before)) = self.lifted.take() {
            if let Some(at) = self.selected.filter(|at| *at != from) {
                self.went(at, from);
            }
            self.restore(before);
            self.selected = Some(from);
            return None;
        }
        let drag = self.drag.take()?;
        self.restore(drag.before);
        drag.last.map(|(at, _)| (drag.index, at, drag.start))
    }

    /// A press on source `index`'s row in the layers panel: selects it, ready to be
    /// dragged to another layer.
    pub fn lift(&mut self, index: usize) {
        if index < self.profile.sources().len() {
            self.selected = Some(index);
            self.lifted = Some((index, self.snapshot()));
        }
    }

    /// The lifted source moves to layer `to` (0 the back), the others closing up and
    /// the selection following. Whether it moved.
    pub fn lift_to(&mut self, to: usize) -> bool {
        let (Some(from), Some(_)) = (self.selected, &self.lifted) else {
            return false;
        };
        let n = self.profile.sources().len();
        if from >= n || to >= n || from == to {
            return false;
        }
        let source = self.profile.sources_mut().remove(from);
        self.profile.sources_mut().insert(to, source);
        self.selected = Some(to);
        self.went(from, to);
        true
    }

    /// Whether a source's row is being dragged.
    pub fn lifting(&self) -> bool {
        self.lifted.is_some()
    }

    fn change(&mut self, f: impl FnOnce(&mut Vec<Source>, Option<usize>) -> bool) -> Edit {
        let before = self.snapshot();
        if f(self.profile.sources_mut(), self.selected) && self.snapshot() != before {
            self.history.record(&before);
            Edit::Scene
        } else {
            Edit::None
        }
    }

    /// The scenes and the one that shows, as undo keeps them.
    fn snapshot(&self) -> Snapshot {
        (self.profile.scenes.clone(), self.profile.scene)
    }

    /// Puts back the scenes undo or redo kept. The scene that shows stays unless it
    /// is gone, then the one that showed then shows: undo never switches the picture
    /// for its own sake.
    fn restore(&mut self, (scenes, scene): Snapshot) {
        let shown = self.profile.shown().map(|s| s.id);
        self.profile.scenes = scenes;
        if !self.profile.scenes.iter().any(|s| Some(s.id) == shown) {
            self.profile.scene = scene;
        }
        if self.profile.shown().map(|s| s.id) != shown {
            self.selected = None;
        }
        self.clamp_selection();
    }

    /// Shows the scene at `index`: hot, and not an edit, so undo
    /// does not step through switches. The selection was the other scene's.
    pub fn show_scene(&mut self, index: usize) -> Edit {
        let Some(id) = self.profile.scenes.get(index).map(|s| s.id) else {
            return Edit::None;
        };
        if !self.profile.show(id) {
            return Edit::None;
        }
        self.selected = None;
        Edit::Scene
    }

    /// Adds a scene after the one that shows, a copy of it, and shows it:
    /// the picture does not change until the new scene is edited, and the selection
    /// stays on its copy. Nothing past [`MAX_SCENES`].
    pub fn add_scene(&mut self) -> Edit {
        if self.profile.scenes.len() >= MAX_SCENES {
            return Edit::None;
        }
        let before = self.snapshot();
        let at = self.profile.shown_index().map_or(0, |i| i + 1);
        let id = self.profile.next_scene_id();
        let sources = self.profile.sources().to_vec();
        self.profile.scenes.insert(
            at,
            Scene {
                id,
                name: String::new(),
                sources,
            },
        );
        self.profile.scene = id;
        self.history.record(&before);
        Edit::Scene
    }

    /// Moves the selection by `(dx, dy)` frame px (the arrow keys), unless it is
    /// locked.
    pub fn nudge(&mut self, dx: f32, dy: f32) -> Edit {
        let frame = self.frame_f();
        let rect = self
            .selected
            .filter(|i| !self.locked(*i))
            .and_then(|i| self.rect_of(i));
        self.change(|sources, selected| {
            let (Some(i), Some(r)) = (selected, rect) else {
                return false;
            };
            let moved = PxRect::new(r.x + dx, r.y + dy, r.w, r.h);
            sources[i].placement = studio::place(moved, frame);
            true
        })
    }

    /// Turns the selection to the next `step` of a whole turn clockwise (`ahead`) or
    /// back (R and Shift+R), unless it is locked: from a turn between steps,
    /// the nearest step that way.
    pub fn turn_by(&mut self, step: f32, ahead: bool) -> Edit {
        if step <= 0.0 || self.selected.is_none_or(|i| self.locked(i)) {
            return Edit::None;
        }
        self.change(|sources, selected| {
            let Some(source) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            let steps = source.transform.rotation / step;
            // A turn a hair off a step is on it.
            let steps = if (steps - steps.round()).abs() < 1e-3 {
                steps.round()
            } else {
                steps
            };
            let next = if ahead {
                steps.floor() + 1.0
            } else {
                steps.ceil() - 1.0
            };
            source.transform.rotation = wrap_degrees(next * step);
            true
        })
    }

    /// Mirrors the selection across (`across`: left for right) or upside down (M
    /// and Shift+M).
    pub fn mirror(&mut self, across: bool) -> Edit {
        self.change(|sources, selected| {
            let Some(source) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            let flip = if across {
                &mut source.transform.flip_x
            } else {
                &mut source.transform.flip_y
            };
            *flip = !*flip;
            true
        })
    }

    /// The selected source's transform number for `field`: its box's left,
    /// top, width and height in frame px, its turn in degrees, or its bounding box's
    /// place in [`Bounds::ALL`]. 0 with nothing selected.
    pub fn part(&self, field: Field) -> f64 {
        let Some(i) = self.selected else {
            return 0.0;
        };
        let (Some(source), Some(layer)) = (self.profile.sources().get(i), self.layer_of(i)) else {
            return 0.0;
        };
        let b = layer.boxed;
        let t = &source.transform;
        f64::from(match field {
            Field::Left => b.x,
            Field::Top => b.y,
            Field::Width => b.w,
            Field::Tall => b.h,
            Field::Turn => t.rotation,
            Field::Bounds => Bounds::ALL.iter().position(|b| *b == t.bounds).unwrap_or(0) as f32,
            _ => 0.0,
        })
    }

    /// Sets the selected source's transform number for `field` (as [`Self::part`]
    /// reads it), locked or not: numbers are how a locked source is still placed.
    /// Without a bounding box a width or height keeps the picture's shape; with one
    /// it sets that side alone. Sizes are kept to what a placement holds; a turn
    /// comes round to within a half turn.
    pub fn set_part(&mut self, field: Field, value: f64) -> Edit {
        let frame = self.frame_f();
        let Some(i) = self.selected else {
            return Edit::None;
        };
        let Some(layer) = self.layer_of(i) else {
            return Edit::None;
        };
        let v = value as f32;
        let (least, tall, wide) = (
            HEIGHT_RANGE.0 * frame.1,
            HEIGHT_RANGE.1 * frame.1,
            WIDTH_MAX * frame.1,
        );
        self.change(|sources, _| {
            let Some(source) = sources.get_mut(i) else {
                return false;
            };
            let mut r = layer.boxed;
            let free = source.transform.bounds != Bounds::None;
            let aspect = r.w / r.h.max(1.0);
            match field {
                Field::Left => r.x = v,
                Field::Top => r.y = v,
                Field::Width if free => r.w = v.clamp(least, wide),
                Field::Width => {
                    r.h = (v / aspect.max(1e-3)).clamp(least, tall);
                    r.w = r.h * aspect;
                }
                Field::Tall => {
                    r.h = v.clamp(least, tall);
                    if !free {
                        r.w = r.h * aspect;
                    }
                }
                Field::Turn => {
                    source.transform.rotation = wrap_degrees(v);
                    return true;
                }
                Field::Bounds => {
                    let Some(bounds) = Bounds::ALL.get(value.round().max(0.0) as usize) else {
                        return false;
                    };
                    source.transform.bounds = *bounds;
                    return true;
                }
                _ => return false,
            }
            source.placement = studio::place(r, frame);
            true
        })
    }

    /// Holds the selection's picture in its box by `align`.
    pub fn set_align(&mut self, align: Anchor) -> Edit {
        self.change(|sources, selected| {
            let Some(source) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            source.transform.align = align;
            true
        })
    }

    /// Locks the selection, or frees it (L).
    pub fn toggle_lock(&mut self) -> Edit {
        self.change(|sources, selected| {
            let Some(source) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            source.transform.locked = !source.transform.locked;
            true
        })
    }

    /// Brings the selected source one layer forward (`forward`) or back. The
    /// selection follows it. One in the hand is let go of first: the hand holds what is
    /// at its place.
    pub fn reorder(&mut self, forward: bool) -> Edit {
        let moved = self.release();
        let Some(i) = self.selected else {
            return moved;
        };
        let n = self.profile.sources().len();
        let j = match forward {
            true if i + 1 < n => i + 1,
            false if i > 0 && i < n => i - 1,
            _ => return moved,
        };
        let edit = self.change(|sources, _| {
            sources.swap(i, j);
            true
        });
        self.selected = Some(j);
        self.went(i, j);
        edit
    }

    /// Whether the profile has a source of `kind` (one game and one camera at most
    /// can be added).
    pub fn has(&self, kind: Kind) -> bool {
        self.profile.sources().iter().any(|s| s.kind == kind)
    }

    /// The kind of the source selected.
    pub fn selected_kind(&self) -> Option<Kind> {
        self.profile.sources().get(self.selected?).map(|s| s.kind)
    }

    /// What the selected source can capture, where that is chosen: `webcam` is the
    /// camera's own setting, as the config has it. None for any other source.
    pub fn captures(&self, webcam: &Webcam) -> Vec<Capture> {
        let Some((at, source)) = self
            .selected
            .and_then(|i| Some((i, self.profile.sources().get(i)?)))
        else {
            return Vec::new();
        };
        // Each is shown once: what another source has is not offered.
        let taken = |name: &str| {
            let mut others = self.profile.sources().iter().enumerate();
            others.any(|(i, s)| {
                i != at && s.kind == source.kind && s.target.eq_ignore_ascii_case(name)
            })
        };
        let named = |names: Vec<String>| {
            let mut names: Vec<String> = names.into_iter().filter(|n| !taken(n)).collect();
            let same = |n: &String| n.eq_ignore_ascii_case(&source.target);
            // One not connected now stays the choice, last.
            if !names.iter().any(same) {
                names.push(source.target.clone());
            }
            names
                .into_iter()
                .map(|n| Capture {
                    on: same(&n),
                    target: Some(n),
                })
                .collect()
        };
        match source.kind {
            Kind::Webcam => {
                let mut names = self.devices.clone();
                let mut on = pick_camera(&webcam.device, &names);
                if on.is_none() && !webcam.device.is_empty() {
                    on = Some(names.len());
                    names.push(webcam.device.clone());
                }
                let on = on.filter(|_| webcam.enabled);
                let off = Capture {
                    target: None,
                    on: !webcam.enabled,
                };
                let each = names.into_iter().enumerate().map(|(i, n)| Capture {
                    on: on == Some(i),
                    target: Some(n),
                });
                std::iter::once(off).chain(each).collect()
            }
            Kind::Device => named(self.devices.clone()),
            Kind::Display => {
                let each = self.displays.iter();
                named(
                    each.map(|d| {
                        if d.primary {
                            String::new()
                        } else {
                            d.name.clone()
                        }
                    })
                    .collect(),
                )
            }
            Kind::Window => named(self.windows.iter().map(|w| w.exe.clone()).collect()),
            _ => Vec::new(),
        }
    }

    /// Points the selected source at `target`, where it stands.
    pub fn capture(&mut self, target: String) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            s.target = target;
            true
        })
    }

    /// The video capture devices that can be added: each not yet shown, in
    /// Windows' order.
    pub fn addable_devices(&self) -> Vec<&str> {
        self.devices
            .iter()
            .filter(|d| {
                !self
                    .profile
                    .sources()
                    .iter()
                    .any(|s| s.kind == Kind::Device && s.target.eq_ignore_ascii_case(d))
            })
            .map(String::as_str)
            .collect()
    }

    /// The apps whose window can be added: each with a window, not yet
    /// shown, by name.
    pub fn addable_windows(&self) -> Vec<&AppWindow> {
        self.windows
            .iter()
            .filter(|w| {
                !self
                    .profile
                    .sources()
                    .iter()
                    .any(|s| s.kind == Kind::Window && s.target.eq_ignore_ascii_case(&w.exe))
            })
            .collect()
    }

    /// The displays a new display source can show, each as its source names it:
    /// the main one first (named by nothing, so it stays the main one when
    /// displays are renumbered), then each other display not yet shown, in
    /// order. Empty once every display is.
    pub fn addable_displays(&self) -> Vec<String> {
        let shown: Vec<&str> = self
            .profile
            .sources()
            .iter()
            .filter(|s| s.kind == Kind::Display)
            .map(|s| {
                display_named(&self.displays, &s.target).map_or(s.target.as_str(), |d| &d.name)
            })
            .collect();
        if self.displays.is_empty() {
            return if self.has(Kind::Display) {
                Vec::new()
            } else {
                vec![String::new()]
            };
        }
        self.displays
            .iter()
            .filter(|d| !shown.iter().any(|n| n.eq_ignore_ascii_case(&d.name)))
            .map(|d| {
                if d.primary {
                    String::new()
                } else {
                    d.name.clone()
                }
            })
            .collect()
    }

    /// Removes the selected source; undo brings it back. One in the hand is let go of
    /// first, so the hand never holds the source that takes its place.
    pub fn delete(&mut self) -> Edit {
        let moved = self.release();
        let edit = self.change(|sources, selected| match selected {
            Some(i) if i < sources.len() => {
                sources.remove(i);
                true
            }
            _ => false,
        });
        if edit == Edit::None {
            return moved;
        }
        self.selected = None;
        edit
    }

    /// The selected source's outline; a new corner starts at `radius`.
    pub fn set_shape(&mut self, shape: Shape, radius: f32) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            if s.mask.shape != shape && s.mask.radius == 0.0 {
                s.mask.radius = radius;
            }
            s.mask.shape = shape;
            true
        })
    }

    /// Shows or hides the selected source.
    pub fn toggle_visible(&mut self) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            s.visible = !s.visible;
            true
        })
    }

    /// Sets the selected source's opacity, 0 to 1.
    pub fn set_opacity(&mut self, opacity: f32) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            s.opacity = opacity.clamp(0.0, 1.0);
            true
        })
    }

    /// Sets the selected color source's color, `#RRGGBB`.
    pub fn set_color(&mut self, color: String) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            if !matches!(s.kind, Kind::Color | Kind::Text) || s.color == color {
                return false;
            }
            s.color = color;
            true
        })
    }

    /// Sets the selected text source's words.
    pub fn set_words(&mut self, words: String) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            if s.kind != Kind::Text || s.text.words == words {
                return false;
            }
            s.text.words = words;
            true
        })
    }

    /// Sets how long each of the selected slideshow's pictures shows, ms.
    pub fn set_pace(&mut self, every_ms: u32) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            if s.kind != Kind::Slideshow || s.slides.every_ms == every_ms {
                return false;
            }
            s.slides.every_ms = every_ms;
            true
        })
    }

    /// Turns the selected slideshow's shuffled order on or off.
    pub fn toggle_shuffle(&mut self) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            if s.kind != Kind::Slideshow {
                return false;
            }
            s.slides.shuffle = !s.slides.shuffle;
            true
        })
    }

    /// Turns one of the selected text source's looks on or off.
    pub fn toggle_look(&mut self, look: Look) -> Edit {
        self.change(|sources, selected| {
            let Some(s) = selected.and_then(|i| sources.get_mut(i)) else {
                return false;
            };
            if s.kind != Kind::Text {
                return false;
            }
            let flag = match look {
                Look::Bold => &mut s.text.bold,
                Look::Outline => &mut s.text.outline,
                Look::Shadow => &mut s.text.shadow,
            };
            *flag = !*flag;
            true
        })
    }

    /// Names the scene at `index`: `name` without its outer spaces, kept
    /// to [`SCENE_NAME_MAX`] characters; empty, it shows its number again.
    pub fn rename_scene(&mut self, index: usize, name: &str) -> Edit {
        let name: String = name.trim().chars().take(SCENE_NAME_MAX).collect();
        let before = self.snapshot();
        let Some(scene) = self.profile.scenes.get_mut(index) else {
            return Edit::None;
        };
        if scene.name == name {
            return Edit::None;
        }
        scene.name = name;
        self.history.record(&before);
        Edit::Scene
    }

    /// Moves the scene at `index` a place later (`forward`) or earlier in the row.
    /// It keeps its id, so it still shows if it did.
    pub fn move_scene(&mut self, index: usize, forward: bool) -> Edit {
        let n = self.profile.scenes.len();
        let to = if forward {
            index + 1
        } else {
            index.wrapping_sub(1)
        };
        if index >= n || to >= n {
            return Edit::None;
        }
        let before = self.snapshot();
        self.profile.scenes.swap(index, to);
        self.history.record(&before);
        Edit::Scene
    }

    /// Removes the scene at `index`, but the last one. Removing the one that shows
    /// shows the one after it (or before, at the end): the picture changes.
    pub fn remove_scene(&mut self, index: usize) -> Edit {
        let n = self.profile.scenes.len();
        if index >= n || n < 2 {
            return Edit::None;
        }
        let before = self.snapshot();
        let shown = self.profile.shown_index() == Some(index);
        self.profile.scenes.remove(index);
        if shown {
            let next = index.min(n - 2);
            self.profile.scene = self.profile.scenes[next].id;
            self.selected = None;
        }
        self.history.record(&before);
        Edit::Scene
    }

    /// Steps back through edits. A drag under way ends first, a step of its own: going
    /// on, it would write over what this went back to, or hold another source.
    pub fn undo(&mut self) -> Edit {
        let moved = self.release();
        match self.history.undo(&self.snapshot()) {
            Some(before) => {
                self.restore(before);
                Edit::Scene
            }
            None => moved,
        }
    }

    /// Steps forward again; a drag under way ends first, as in [`Self::undo`].
    pub fn redo(&mut self) -> Edit {
        let moved = self.release();
        match self.history.redo(&self.snapshot()) {
            Some(after) => {
                self.restore(after);
                Edit::Scene
            }
            None => moved,
        }
    }

    fn clamp_selection(&mut self) {
        if self
            .selected
            .is_some_and(|i| i >= self.profile.sources().len())
        {
            self.selected = None;
        }
    }

    /// A new output size and rate: a cold change.
    pub fn set_output(&mut self, output: Output) -> Edit {
        if self.profile.output == output {
            return Edit::None;
        }
        self.profile.output = output;
        Edit::Output
    }

    /// The service's copy of the profile. While a source is dragged on the canvas or
    /// by its row the local one wins; the drop sends it.
    pub fn replace(&mut self, profile: Profile) {
        if self.drag.is_some() || self.lifted.is_some() {
            return;
        }
        if profile.exe != self.profile.exe {
            self.history = History::new();
            self.selected = None;
        }
        // Another scene, stepped to by a hotkey: the selection was the other's.
        if profile.shown().map(|s| s.id) != self.profile.shown().map(|s| s.id) {
            self.selected = None;
        }
        self.profile = profile;
        self.clamp_selection();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_place_size_and_turn_the_selection_and_bound_its_box() {
        let mut s = studio();
        s.selected = Some(1);
        let cam = s.rect_of(1).expect("camera");
        assert_eq!(s.set_part(Field::Left, 100.0), Edit::Scene);
        assert_eq!(s.set_part(Field::Top, -20.0), Edit::Scene);
        assert!(near(s.part(Field::Left) as f32, 100.0) && near(s.part(Field::Top) as f32, -20.0));
        // Without a box a width keeps the picture's shape, from the same corner.
        s.set_part(Field::Width, 640.0);
        let r = s.rect_of(1).expect("camera");
        assert!(
            near(r.w, 640.0) && near(r.h, 360.0) && near(r.x, 100.0),
            "{r:?}"
        );
        assert!(near(cam.w / cam.h, r.w / r.h));
        // With one, each side is its own.
        s.set_part(Field::Bounds, 1.0);
        assert_eq!(s.profile.sources()[1].transform.bounds, Bounds::Fit);
        s.set_part(Field::Tall, 500.0);
        let r = s.rect_of(1).expect("camera");
        assert!(near(r.w, 640.0) && near(r.h, 500.0), "{r:?}");
        s.set_part(Field::Turn, 270.0);
        assert_eq!(s.part(Field::Turn), -90.0, "round to within a half turn");
        assert_eq!(s.set_align(Anchor::TopLeft), Edit::Scene);
        // A locked source is still placed by its numbers.
        s.toggle_lock();
        assert_eq!(s.set_part(Field::Left, 0.0), Edit::Scene);
        // Each is one step back.
        s.undo();
        assert!(near(s.part(Field::Left) as f32, 100.0));
    }

    /// Handles taken within 10 frame px; the turn handle 30 px above.
    const REACH: Reach = Reach {
        handle: 10.0,
        turn: 30.0,
    };
    use glint_core::scene::Anchor;

    fn studio() -> Studio {
        Studio::new(Profile::default())
    }

    #[test]
    fn dragging_the_camera_snaps_to_the_margin_re_anchors_and_undoes() {
        let mut s = studio();
        let cam = s.rect_of(1).expect("camera");
        // Grab the camera's middle and drag it to the top-left, 4 px off the margin.
        let grab = cam.center();
        assert!(s.press(grab, REACH));
        assert_eq!(s.selected, Some(1));
        let margin = SAFE_MARGIN * 1080.0;
        let target = (grab.0 - cam.x + margin + 4.0, grab.1 - cam.y + margin - 3.0);
        s.drag_to(target, 8.0, None);
        assert!(!s.guides.is_empty());
        assert_eq!(s.release(), Edit::Scene);
        let moved = s.rect_of(1).expect("camera");
        assert!(
            (moved.x - margin).abs() < 0.01 && (moved.y - margin).abs() < 0.01,
            "{moved:?}"
        );
        assert_eq!(s.profile.sources()[1].placement.anchor, Anchor::TopLeft);
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(s.rect_of(1), Some(cam));
        assert_eq!(s.redo(), Edit::Scene);
        assert_eq!(s.rect_of(1), Some(moved));
    }

    #[test]
    fn a_click_without_movement_selects_but_sends_nothing() {
        let mut s = studio();
        let cam = s.rect_of(1).expect("camera");
        s.press(cam.center(), REACH);
        assert_eq!(s.release(), Edit::None);
        assert_eq!(s.selected, Some(1));
        // Empty space is the game; outside the frame there is nothing.
        s.press((-50.0, -50.0), REACH);
        assert_eq!(s.selected, None);
    }

    #[test]
    fn a_corner_resizes_keeping_the_aspect() {
        let mut s = studio();
        let cam = s.rect_of(1).expect("camera");
        s.press(cam.center(), REACH);
        s.release();
        assert_eq!(
            s.hit((cam.x, cam.y), REACH),
            Some((1, Grab::Resize(Corner::TopLeft)))
        );
        s.press((cam.x, cam.y), REACH);
        s.drag_to((cam.x - 160.0, cam.y - 90.0), 0.0, None);
        s.release();
        let big = s.rect_of(1).expect("camera");
        assert!((big.right() - cam.right()).abs() < 0.01);
        assert!((big.w / big.h - 16.0 / 9.0).abs() < 1e-3);
        assert!(big.h > cam.h);
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn the_turn_handle_turns_the_selection_holding_to_steps_unless_freed() {
        let mut s = studio();
        let cam = s.rect_of(1).expect("camera");
        s.press(cam.center(), REACH);
        s.release();
        let layer = s.layer_of(1).expect("camera");
        let handle = Studio::turn_handle(&layer, REACH.turn);
        assert!(near(handle.0, cam.center().0) && near(handle.1, cam.y - 30.0));
        assert_eq!(s.hit(handle, REACH), Some((1, Grab::Turn)));
        // Carried a quarter round clockwise, 2 degrees short: it holds to 90.
        let c = cam.center();
        let r = c.1 - handle.1;
        let short = 88.0_f32.to_radians();
        s.press(handle, REACH);
        s.drag_to(
            (c.0 + r * short.sin(), c.1 - r * short.cos()),
            0.0,
            Some((15.0, 4.0)),
        );
        assert_eq!(s.profile.sources()[1].transform.rotation, 90.0);
        // Freed (Shift), it stays where it is carried.
        s.drag_to((c.0 + r * short.sin(), c.1 - r * short.cos()), 0.0, None);
        assert!(near(s.profile.sources()[1].transform.rotation, 88.0));
        assert_eq!(s.release(), Edit::Scene);
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(s.profile.sources()[1].transform.rotation, 0.0);
    }

    #[test]
    fn a_turned_source_is_taken_by_its_box_as_drawn_and_its_corners_where_they_turned() {
        let mut s = studio();
        s.profile.sources_mut()[1].transform.rotation = 90.0;
        let layer = s.layer_of(1).expect("camera");
        let (c, b) = (layer.pivot(), layer.boxed);
        // Upright it is wider than tall; turned, a point past its turned side is off
        // it, and one past its upright top is on it.
        assert_eq!(
            s.hit((c.0, c.1 - b.w / 2.0 + 2.0), REACH).map(|h| h.0),
            Some(1)
        );
        assert_ne!(
            s.hit((c.0 + b.h / 2.0 + 4.0, c.1), REACH).map(|h| h.0),
            Some(1)
        );
        s.press(c, REACH);
        s.release();
        // Its top-left corner, turned a quarter clockwise, is at the top right.
        let tl = layer.corners()[0];
        assert!(tl.0 > c.0 && tl.1 < c.1, "{tl:?}");
        assert_eq!(s.hit(tl, REACH), Some((1, Grab::Resize(Corner::TopLeft))));
        // Moved, it keeps its turn and snaps to nothing.
        s.press(c, REACH);
        s.drag_to((c.0 - 100.0, c.1 + 3.0), 8.0, None);
        assert!(s.guides.is_empty());
        s.release();
        let moved = s.layer_of(1).expect("camera");
        assert!(near(moved.pivot().0, c.0 - 100.0) && near(moved.pivot().1, c.1 + 3.0));
        assert_eq!(moved.rotation, 90.0);
    }

    #[test]
    fn a_locked_source_is_selected_but_holds_still_on_the_canvas_and_from_the_keys() {
        let mut s = studio();
        let cam = s.rect_of(1).expect("camera");
        s.selected = Some(1);
        assert_eq!(s.toggle_lock(), Edit::Scene);
        assert!(s.locked(1));
        // No handles: its corner is only the source.
        assert_eq!(
            s.hit((cam.x + 1.0, cam.y + 1.0), REACH),
            Some((1, Grab::Move))
        );
        s.press(cam.center(), REACH);
        assert_eq!(s.selected, Some(1));
        assert!(!s.dragging());
        s.drag_to((cam.center().0 + 200.0, cam.center().1), 0.0, None);
        assert_eq!(s.release(), Edit::None);
        assert_eq!(s.nudge(10.0, 0.0), Edit::None);
        assert_eq!(s.turn_by(15.0, true), Edit::None);
        assert_eq!(s.rect_of(1), Some(cam));
        // A mirror is not a move: it still mirrors.
        assert_eq!(s.mirror(true), Edit::Scene);
        assert_eq!(s.toggle_lock(), Edit::Scene);
        assert_eq!(s.nudge(10.0, 0.0), Edit::Scene);
    }

    #[test]
    fn keys_turn_by_steps_from_between_them_and_mirror_either_way() {
        let mut s = studio();
        s.selected = Some(1);
        assert_eq!(s.turn_by(15.0, true), Edit::Scene);
        assert_eq!(s.profile.sources()[1].transform.rotation, 15.0);
        s.profile.sources_mut()[1].transform.rotation = 22.0;
        s.turn_by(15.0, true);
        assert_eq!(
            s.profile.sources()[1].transform.rotation,
            30.0,
            "the next step"
        );
        s.turn_by(15.0, false);
        s.turn_by(15.0, false);
        assert_eq!(s.profile.sources()[1].transform.rotation, 0.0);
        s.profile.sources_mut()[1].transform.rotation = 180.0;
        s.turn_by(15.0, true);
        assert_eq!(
            s.profile.sources()[1].transform.rotation,
            -165.0,
            "round the back"
        );
        s.mirror(true);
        s.mirror(false);
        let t = s.profile.sources()[1].transform;
        assert!(t.flip_x && t.flip_y);
        assert_eq!(s.undo(), Edit::Scene);
        assert!(!s.profile.sources()[1].transform.flip_y);
    }

    #[test]
    fn a_boxed_source_s_corner_reshapes_its_box() {
        let mut s = studio();
        s.profile.sources_mut()[1].transform.bounds = Bounds::Fit;
        let cam = s.rect_of(1).expect("camera");
        s.press(cam.center(), REACH);
        s.release();
        s.press((cam.right(), cam.bottom()), REACH);
        s.drag_to((cam.right() + 100.0, cam.bottom() - 40.0), 0.0, None);
        s.release();
        let r = s.rect_of(1).expect("camera");
        assert!(near(r.w, cam.w + 100.0) && near(r.h, cam.h - 40.0), "{r:?}");
        assert!(near(r.x, cam.x) && near(r.y, cam.y));
        // The picture fits inside it, its shape kept.
        let layer = s.layer_of(1).expect("camera");
        assert!(near(layer.dest.h, r.h) && layer.dest.w < r.w);
    }

    #[test]
    fn keyboard_nudges_and_deletes_the_selection_with_undo() {
        let mut s = studio();
        s.selected = Some(1);
        let before = s.rect_of(1).expect("camera");
        assert_eq!(s.nudge(-10.0, 0.0), Edit::Scene);
        let after = s.rect_of(1).expect("camera");
        assert!((after.x - (before.x - 10.0)).abs() < 0.01);
        assert_eq!(s.delete(), Edit::Scene);
        assert_eq!(s.profile.sources().len(), 1);
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(s.profile.sources().len(), 2);
        assert_eq!(
            s.nudge(1.0, 0.0),
            Edit::None,
            "nothing selected after delete"
        );
    }

    #[test]
    fn shape_visibility_opacity_and_output() {
        let mut s = studio();
        s.selected = Some(1);
        assert_eq!(s.set_shape(Shape::Circle, 0.08), Edit::Scene);
        assert_eq!(s.profile.sources()[1].mask.shape, Shape::Circle);
        assert_eq!(s.toggle_visible(), Edit::Scene);
        assert!(!s.profile.sources()[1].visible);
        assert_eq!(s.layers().len(), 1, "hidden in the clip");
        assert_eq!(s.all_layers().len(), 2, "but still selectable");
        assert_eq!(s.set_opacity(0.5), Edit::Scene);
        assert_eq!(s.set_opacity(0.5), Edit::None);
        let half = Output {
            width: 1280,
            height: 720,
            fps: 0,
        };
        assert_eq!(s.set_output(half), Edit::Output);
        assert_eq!(s.frame(), (1280, 720));
        assert_eq!(s.set_output(half), Edit::None);
    }

    #[test]
    fn layers_move_forward_and_back_with_the_selection_and_undo() {
        let mut s = studio();
        s.add(Source::image("a.png"));
        assert_eq!(s.selected, Some(2));
        assert_eq!(s.reorder(true), Edit::None, "already in front");
        assert_eq!(s.reorder(false), Edit::Scene);
        assert_eq!(s.selected, Some(1));
        let kinds = |s: &Studio| {
            s.profile
                .sources()
                .iter()
                .map(|x| x.kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(&s), [Kind::Game, Kind::Image, Kind::Webcam]);
        assert_eq!(s.reorder(false), Edit::Scene);
        assert_eq!(s.reorder(false), Edit::None, "already at the back");
        assert_eq!(kinds(&s), [Kind::Image, Kind::Game, Kind::Webcam]);
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(kinds(&s), [Kind::Game, Kind::Image, Kind::Webcam]);
        s.selected = None;
        assert_eq!(s.reorder(true), Edit::None);
    }

    #[test]
    fn a_dragged_row_moves_to_any_layer_in_one_undo_step() {
        let mut s = studio();
        s.add(Source::image("a.png"));
        let kinds = |s: &Studio| {
            s.profile
                .sources()
                .iter()
                .map(|x| x.kind)
                .collect::<Vec<_>>()
        };
        let before = kinds(&s);
        assert_eq!(before, [Kind::Game, Kind::Webcam, Kind::Image]);
        s.lift(2);
        assert!(s.lift_to(1));
        assert!(s.lift_to(0));
        assert!(!s.lift_to(0), "already there");
        assert!(!s.lift_to(9), "no such layer");
        assert_eq!(kinds(&s), [Kind::Image, Kind::Game, Kind::Webcam]);
        assert_eq!(s.selected, Some(0));
        assert_eq!(s.release(), Edit::Scene);
        assert!(!s.lifting());
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(kinds(&s), before);
        // A press that does not move records nothing: the next undo is the add's.
        s.lift(1);
        assert_eq!(s.release(), Edit::None);
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(kinds(&s), [Kind::Game, Kind::Webcam]);
        // Nothing lifted: nothing moves.
        assert!(!s.lift_to(0));
    }

    #[test]
    fn every_kind_can_be_removed_and_added_back() {
        let mut s = studio();
        for _ in 0..2 {
            s.selected = Some(0);
            assert_eq!(s.delete(), Edit::Scene);
        }
        assert!(!s.has(Kind::Game) && !s.has(Kind::Webcam));
        assert_eq!(s.add(Source::game()), Edit::Scene);
        assert_eq!(s.add(Source::webcam()), Edit::Scene);
        assert!(s.has(Kind::Game) && s.has(Kind::Webcam));
        assert_eq!(s.layers().len(), 2);
    }

    #[test]
    fn the_service_copy_never_interrupts_a_drag() {
        let mut s = studio();
        let cam = s.rect_of(1).expect("camera");
        s.press(cam.center(), REACH);
        s.drag_to((cam.center().0 - 300.0, cam.center().1), 0.0, None);
        let local = s.profile.clone();
        s.replace(Profile::default());
        assert_eq!(s.profile, local);
        s.release();
        s.replace(Profile::default());
        assert_eq!(s.profile, Profile::default());
    }

    #[test]
    fn undo_puts_an_edit_back_in_its_own_scene_and_leaves_the_scene_shown() {
        let mut s = studio();
        assert_eq!(s.add_scene(), Edit::Scene);
        assert_eq!(s.profile.scene, 2);
        s.selected = Some(1);
        assert_eq!(s.toggle_visible(), Edit::Scene);
        assert!(!s.profile.scenes[1].sources[1].visible);
        // Switching is not an edit: undo does not step through it.
        assert_eq!(s.show_scene(0), Edit::Scene);
        assert_eq!(s.selected, None, "the selection was the other scene's");
        assert_eq!(s.undo(), Edit::Scene);
        assert!(
            s.profile.scenes[1].sources[1].visible,
            "put back in its scene"
        );
        assert_eq!(s.profile.scene, 1, "the scene shown stays");
        assert!(s.profile.scenes[0].sources[1].visible);
        // Undoing the scene's adding takes it away; the one showing stays.
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(s.profile.scenes.len(), 1);
        assert_eq!(s.profile.scene, 1);
        // Redone, it comes back; the scene shown stays the one shown.
        assert_eq!(s.redo(), Edit::Scene);
        assert_eq!(s.profile.scenes.len(), 2);
        assert_eq!(s.profile.scene, 1);
    }

    #[test]
    fn a_scene_undone_away_while_it_shows_gives_back_the_one_that_showed() {
        let mut s = studio();
        s.add_scene();
        s.add_scene();
        assert_eq!(
            s.profile.scenes.iter().map(|x| x.id).collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(s.profile.scene, 3);
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(s.profile.scene, 2, "the scene that showed before it");
        assert_eq!(s.show_scene(5), Edit::None, "no such scene");
        assert_eq!(s.show_scene(1), Edit::None, "already shown");
        assert_eq!(s.show_scene(0), Edit::Scene);
        assert_eq!(s.profile.scene, 1);
    }

    #[test]
    fn a_scene_is_named_moved_and_removed_as_steps_to_undo() {
        let mut s = studio();
        s.add_scene();
        assert_eq!(s.rename_scene(1, "  Break  "), Edit::Scene);
        assert_eq!(s.profile.scenes[1].name, "Break");
        assert_eq!(s.rename_scene(1, "Break"), Edit::None, "the same");
        let long = "x".repeat(SCENE_NAME_MAX + 5);
        s.rename_scene(0, &long);
        assert_eq!(s.profile.scenes[0].name.chars().count(), SCENE_NAME_MAX);
        // Moved, it keeps its id: it still shows.
        assert_eq!(s.move_scene(1, true), Edit::None, "already last");
        assert_eq!(s.move_scene(1, false), Edit::Scene);
        assert_eq!(s.profile.scenes[0].name, "Break");
        assert_eq!(s.profile.shown_index(), Some(0));
        assert_eq!(s.move_scene(0, false), Edit::None, "already first");
        // Removing the one shown shows the one after it.
        assert_eq!(s.remove_scene(0), Edit::Scene);
        assert_eq!(s.profile.scenes.len(), 1);
        assert_eq!(s.profile.scene, 1);
        assert_eq!(s.remove_scene(0), Edit::None, "never the last");
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(s.profile.scenes.len(), 2);
        assert_eq!(s.profile.scene, 1, "the scene shown stays");
        assert_eq!(s.undo(), Edit::Scene);
        assert_eq!(s.profile.scenes[1].name, "Break", "moved back");
    }

    #[test]
    fn no_scene_is_added_past_the_most_a_profile_keeps() {
        let mut s = studio();
        while s.profile.scenes.len() < MAX_SCENES {
            assert_eq!(s.add_scene(), Edit::Scene);
        }
        assert_eq!(s.add_scene(), Edit::None);
        assert_eq!(s.profile.scenes.len(), MAX_SCENES);
    }
}
