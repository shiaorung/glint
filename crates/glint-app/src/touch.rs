//! Every control answers the hand: pressed, it gives under it; under the
//! hand, it lifts a little toward it; its wash of light comes and goes rather than
//! blinking; Enter on what has the focus presses it in and lets it go. A choice's
//! chosen ground fades in as it is chosen and out as it is not.
//!
//! Pure: the pointer, presses and the time come in; how far each control is pressed
//! and lifted goes out, and [`Touch::apply`] moves the scene's items that lie on each
//! control by that, about its middle. So every control registered where the hand can
//! take it feels the same, without each widget drawing it.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::motion::{Rest, Spring};
use glint_ui::scene::{Item, Rect};

use crate::view::Target;

/// Room around a control within which what is drawn counts as its own, px: a glyph's
/// antialiasing, a hairline on its edge.
const SLACK: f64 = 1.0;

/// The controls pressed, lifted or settling back, each with its springs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Touch {
    feels: Vec<Feel>,
    /// The hover washes last drawn on the control under the hand, so they fade out
    /// when it leaves rather than blink off.
    washes: Vec<(Target, Vec<Item>)>,
    /// Each choice shown, with its chosen ground.
    lits: Vec<Lit>,
    /// The controls the last scene showed: one newly shown is drawn as it is, with
    /// no fade.
    shown: Vec<Target>,
}

#[derive(Clone, Debug, PartialEq)]
struct Lit {
    target: Target,
    /// 0 not chosen, 1 chosen.
    on: Spring,
    /// Its ground as last drawn whole, to fade out once it is no longer drawn.
    ground: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
struct Feel {
    target: Target,
    /// 0 at rest, 1 under the hand.
    hover: Spring,
    /// 0 at rest, 1 pressed in.
    press: Spring,
}

/// How a control is touched at an instant: the one place its states move,
/// each an amount on its spring for the look to be drawn from. The keyboard's focus
/// is its ring, which glides (`ring`); disabled and inactive are drawn as they are,
/// at once.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Felt {
    /// Under the hand, 0 to 1.
    pub hover: f64,
    /// Pressed in, 0 to 1 (a spring: just past either end as it settles).
    pub press: f64,
    /// Chosen, for a choice that shows it: 0 to 1, on its spring.
    pub chosen: f64,
}

impl Touch {
    /// The hand is on `target` (or on nothing) at `now`: it lifts, and whatever it
    /// left settles back.
    pub fn point(&mut self, target: Target, now: Timestamp, tokens: &Tokens) {
        let on = feels(target).then_some(target);
        for f in &mut self.feels {
            let want = if Some(f.target) == on { 1.0 } else { 0.0 };
            if f.hover.target() != want {
                f.hover.retarget(now, want);
            }
        }
        if let Some(t) = on {
            self.feel(t, tokens).hover.retarget(now, 1.0);
        }
        self.forget(now);
    }

    /// A press went down on `target`: it gives.
    pub fn down(&mut self, target: Target, now: Timestamp, tokens: &Tokens) {
        if feels(target) {
            self.feel(target, tokens).press.retarget(now, 1.0);
        }
    }

    /// The press came up, wherever it is: whatever gave comes back, from where it is.
    pub fn up(&mut self, now: Timestamp) {
        for f in &mut self.feels {
            if f.press.target() != 0.0 {
                f.press.retarget(now, 0.0);
            }
        }
    }

    /// A key pressed `target` (Enter on the focus): it goes in `motion.touch.tap` of
    /// the way and comes back, on the same spring, with no press to let go.
    pub fn tap(&mut self, target: Target, now: Timestamp, tokens: &Tokens) {
        if !feels(target) {
            return;
        }
        let params = tokens.spring(tokens.motion.touch.spring);
        let impulse = tokens.motion.touch.tap / unit_peak(params);
        let f = self.feel(target, tokens);
        f.press.retarget(now, 0.0);
        f.press.kick(now, impulse);
    }

    /// How `target` is touched at `now`.
    pub fn felt(&self, target: Target, now: Timestamp) -> Felt {
        let (hover, press) = self
            .feels
            .iter()
            .find(|f| f.target == target)
            .map_or((0.0, 0.0), |f| (f.hover.value(now), f.press.value(now)));
        let chosen = self
            .lits
            .iter()
            .find(|l| l.target == target)
            .map_or(0.0, |l| l.on.value(now));
        Felt {
            hover,
            press,
            chosen,
        }
    }

    /// How chosen `target` is drawn at `now`, 0 to 1, for what sits on its ground to
    /// come and go with it: its ground's spring while it has one; else,
    /// `on` on a control already shown, nothing yet (its spring starts with this
    /// scene, as [`Self::apply`] draws its ground), and on a control shown first, as
    /// it is.
    pub fn chosen(&self, target: Target, on: bool, now: Timestamp) -> f64 {
        match self.lits.iter().find(|l| l.target == target) {
            Some(l) => l.on.value(now).clamp(0.0, 1.0),
            None if on && !self.shown.contains(&target) => 1.0,
            None => 0.0,
        }
    }

    /// Whether anything is still moving at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.feels
            .iter()
            .any(|f| !f.hover.is_settled(now) || !f.press.is_settled(now))
            || self.lits.iter().any(|l| !l.on.is_settled(now))
    }

    /// Notes which choices the scene just built shows chosen: one chosen
    /// since the last scene fades in, one no longer chosen fades out from the ground
    /// kept. A control newly shown is as it is, with no fade; one no longer shown is
    /// forgotten.
    fn keep_lits(
        &mut self,
        items: &[Item],
        regions: &[(Rect, Target)],
        now: Timestamp,
        tokens: &Tokens,
    ) {
        let params = tokens.spring(tokens.motion.touch.spring);
        let shown: Vec<Target> = regions.iter().map(|(_, t)| *t).collect();
        self.lits.retain(|l| shown.contains(&l.target));
        // The few grounds drawn, found once.
        let grounds: Vec<&Item> = items.iter().filter(|i| is_ground(i)).collect();
        for (r, target) in regions {
            if !feels(*target) {
                continue;
            }
            let ground: Vec<&Item> = grounds
                .iter()
                .copied()
                .filter(|i| r.holds(&i.bounds(), SLACK))
                .collect();
            // A control with no ground, chosen or fading, costs nothing more.
            if ground.is_empty() && !self.lits.iter().any(|l| l.target == *target) {
                continue;
            }
            let lit = self.lits.iter().position(|l| l.target == *target);
            match (lit, ground.is_empty()) {
                (Some(i), false) => {
                    let l = &mut self.lits[i];
                    let v = l.on.value(now).clamp(0.0, 1.0);
                    // As drawn whole: apply faded it by where it was.
                    if v > 0.05 {
                        l.ground = ground
                            .iter()
                            .map(|g| {
                                let mut whole = (*g).clone();
                                whole.fade(1.0 / v);
                                whole
                            })
                            .collect();
                    }
                    if l.on.target() != 1.0 {
                        l.on.retarget(now, 1.0);
                    }
                }
                (Some(i), true) => {
                    let l = &mut self.lits[i];
                    if l.on.target() != 0.0 {
                        l.on.retarget(now, 0.0);
                    }
                }
                (None, false) => {
                    // Chosen just now on a control already shown: it fades in.
                    let was = self.shown.contains(target);
                    let mut on = Spring::new(params, Rest::UNIT, if was { 0.0 } else { 1.0 });
                    on.retarget(now, 1.0);
                    self.lits.push(Lit {
                        target: *target,
                        on,
                        ground: ground.into_iter().cloned().collect(),
                    });
                }
                (None, true) => {}
            }
        }
        self.lits
            .retain(|l| l.on.target() != 0.0 || !l.on.is_settled(now));
        self.shown = shown;
    }

    /// Keeps the hover washes drawn on the control under the hand, from the scene just
    /// built, for when it leaves: as they are whole, since [`Self::apply`] drew them
    /// at the hover's strength. The shell calls it after each scene.
    pub fn keep(
        &mut self,
        items: &[Item],
        regions: &[(Rect, Target)],
        hover: Target,
        now: Timestamp,
        tokens: &Tokens,
    ) {
        self.keep_lits(items, regions, now, tokens);
        self.washes.retain(|(t, _)| *t != hover);
        let h = self.felt(hover, now).hover;
        let washes: Vec<Item> = match region(regions, hover) {
            Some(r) if h > 0.05 => items
                .iter()
                .filter(|i| is_wash(i) && r.holds(&i.bounds(), SLACK))
                .map(|i| {
                    let mut whole = i.clone();
                    whole.fade(1.0 / h.min(1.0));
                    whole
                })
                .collect(),
            _ => Vec::new(),
        };
        if !washes.is_empty() {
            self.washes.push((hover, washes));
        }
        // Only while their control is still settling.
        let feels = &self.feels;
        self.washes
            .retain(|(t, _)| *t == hover || feels.iter().any(|f| f.target == *t));
    }

    /// Moves what is drawn on each touched control: pressed in, lifted toward the
    /// hand, its wash at the hover's strength; and draws the washes of controls the
    /// hand has left, fading. `regions` are the layout's, back to front. With reduced
    /// motion nothing moves; washes still fade.
    pub fn apply(
        &self,
        items: &mut Vec<Item>,
        regions: &[(Rect, Target)],
        hover: Target,
        now: Timestamp,
        tokens: &Tokens,
        reduced: bool,
    ) {
        let m = &tokens.motion.touch;
        // The few grounds drawn, found once.
        let grounds: Vec<Rect> = items
            .iter()
            .filter(|i| is_ground(i))
            .map(Item::bounds)
            .collect();
        // A ground chosen just now on a control already shown: its spring starts with
        // this scene (`keep`), so it comes from nothing, never whole for a frame first.
        for item in items.iter_mut().filter(|i| is_ground(i)) {
            let bounds = item.bounds();
            let fresh = regions
                .iter()
                .rev()
                .find(|(r, t)| feels(*t) && r.holds(&bounds, SLACK))
                .is_some_and(|(_, t)| {
                    self.shown.contains(t) && !self.lits.iter().any(|l| l.target == *t)
                });
            if fresh {
                item.fade(0.0);
            }
        }
        // A chosen ground fading in, or out under what is drawn now: from
        // the frame it is let go, before `keep` turns its spring.
        for l in &self.lits {
            let v = l.on.value(now).clamp(0.0, 1.0);
            let Some(r) = region(regions, l.target) else {
                continue;
            };
            if grounds.iter().any(|b| r.holds(b, SLACK)) {
                if v < 1.0 {
                    for item in items.iter_mut() {
                        if is_ground(item) && r.holds(&item.bounds(), SLACK) {
                            item.fade(v);
                        }
                    }
                }
            } else if v > 0.0 {
                let at = under_glyphs(items, r);
                let faded = l.ground.iter().cloned().map(|mut g| {
                    g.fade(v);
                    // Named apart, so the next scene does not take it for chosen.
                    if let Item::Fill { id, .. } = &mut g {
                        *id = "chosen fading";
                    }
                    g
                });
                items.splice(at..at, faded);
            }
        }
        for f in &self.feels {
            let Some(r) = region(regions, f.target) else {
                continue;
            };
            let (h, p) = (f.hover.value(now), f.press.value(now));
            let side = r.w.max(r.h).max(1.0);
            let give = m.press.min(m.press_px / side);
            let lift = m.lift.min(m.lift_px / side);
            let k = if reduced {
                1.0
            } else {
                1.0 + lift * h - give * p
            };
            let center = r.center();
            let at = under_glyphs(items, r);
            for item in items.iter_mut() {
                if !r.holds(&item.bounds(), SLACK) {
                    continue;
                }
                if is_wash(item) {
                    item.fade(h.clamp(0.0, 1.0));
                }
                // The hand's lift is the ground's: a glyph or a word drawn a hair larger
                // is only softer. A press is felt by all of it.
                let k = if is_glyph(item) {
                    1.0 - if reduced { 0.0 } else { give * p }
                } else {
                    k
                };
                if k != 1.0 {
                    item.scale_about(center, k);
                }
            }
            // The hand has left: its wash is no longer drawn, so the one kept fades
            // where it was, over the control's ground and under its glyph or words
            // (under an opaque ground, as the export button's, it would not show).
            if f.target != hover
                && h > 0.0
                && let Some((_, washes)) = self.washes.iter().find(|(t, _)| *t == f.target)
            {
                let faded = washes.iter().cloned().map(|mut w| {
                    w.fade(h.clamp(0.0, 1.0));
                    if k != 1.0 {
                        w.scale_about(center, k);
                    }
                    w
                });
                items.splice(at..at, faded);
            }
        }
    }

    fn feel(&mut self, target: Target, tokens: &Tokens) -> &mut Feel {
        let i = if let Some(i) = self.feels.iter().position(|f| f.target == target) {
            i
        } else {
            let params = tokens.spring(tokens.motion.touch.spring);
            self.feels.push(Feel {
                target,
                hover: Spring::new(params, Rest::UNIT, 0.0),
                press: Spring::new(params, Rest::UNIT, 0.0),
            });
            self.feels.len() - 1
        };
        &mut self.feels[i]
    }

    /// Forgets controls at rest.
    fn forget(&mut self, now: Timestamp) {
        self.feels.retain(|f| {
            f.hover.target() != 0.0
                || f.press.target() != 0.0
                || !f.hover.is_settled(now)
                || !f.press.is_settled(now)
        });
    }
}

/// Where `target` is, the topmost if it is in more than one place.
fn region(regions: &[(Rect, Target)], target: Target) -> Option<Rect> {
    regions
        .iter()
        .rev()
        .find(|(_, t)| *t == target)
        .map(|(r, _)| *r)
}

/// A control's wash of light under the hand: named so by whoever draws it.
fn is_wash(item: &Item) -> bool {
    matches!(item, Item::Fill { .. }) && item.id().contains("hover")
}

/// A choice's chosen ground: the chips', a card's beads', the export
/// panel's tiles and shapes. Not a segmented control's or a switch's, which glide.
const GROUNDS: [&str; 5] = [
    "chip on",
    "card bead on",
    "destination on",
    "shape on",
    "made on",
];

/// Where something of a control's own that is no longer drawn (a wash fading out
/// after the hand, a chosen ground fading out) goes back among `items`: under the
/// control's glyphs and words, the last run of them in its region `r` (what lies
/// under the control, a picture, is drawn before it), else over the last item
/// there, else on top.
fn under_glyphs(items: &[Item], r: Rect) -> usize {
    let (mut glyphs, mut last, mut was_glyph) = (None, None, false);
    for (i, item) in items.iter().enumerate() {
        if !r.holds(&item.bounds(), SLACK) {
            continue;
        }
        last = Some(i);
        if is_glyph(item) && !was_glyph {
            glyphs = Some(i);
        }
        was_glyph = is_glyph(item);
    }
    glyphs.or(last.map(|i| i + 1)).unwrap_or(items.len())
}

fn is_glyph(item: &Item) -> bool {
    matches!(item, Item::Text { .. } | Item::Image { .. })
}

fn is_ground(item: &Item) -> bool {
    matches!(item, Item::Fill { .. }) && GROUNDS.contains(&item.id())
}

/// Whether the hand's light reads `item` as a live control's: a wash or a chosen
/// ground (what is going must not be).
pub(crate) fn answers_hand(item: &Item) -> bool {
    is_wash(item) || is_ground(item)
}

/// The highest a unit kick takes `params`' spring from rest, found by stepping it.
fn unit_peak(params: glint_core::tokens::SpringParams) -> f64 {
    let mut peak: f64 = 0.0;
    for ms in 1..=400 {
        let (d, _) = glint_ui::motion::spring::solve(params, 0.0, 1.0, f64::from(ms) / 1000.0);
        peak = peak.max(d.abs());
    }
    peak.max(1e-6)
}

/// Whether `target` is a control the hand presses: buttons, chips, switches, choices,
/// rows and menu entries. Not what is dragged along (sliders, faders, the scrub, the
/// canvas and its sources), not surfaces (the window's strip, a card, which lifts on
/// its own, the picture), and not the Island, which springs on its own.
pub fn feels(target: Target) -> bool {
    match target {
        Target::None
        | Target::Practice
        | Target::Drag
        | Target::Island
        | Target::Canvas
        | Target::Source(_)
        | Target::Opacity(_)
        | Target::Shade(..)
        | Target::Hue(_)
        | Target::Preview(_)
        | Target::Fader(..)
        | Target::Balance(_)
        | Target::Knob(..)
        | Target::Corner(_)
        | Target::Card(_)
        | Target::Scrub(_)
        | Target::Trim(_)
        | Target::TitleBar(_)
        | Target::TitleBox(_)
        | Target::Volume(..)
        | Target::Listen(_)
        | Target::Seek(_)
        | Target::OutQuality(_)
        | Target::Dial(..)
        | Target::Dismiss
        | Target::Search
        | Target::Words
        | Target::SceneName
        | Target::Title
        | Target::TagDraft
        | Target::ShapeDraft
        | Target::Event(_)
        | Target::About(_)
        | Target::Crop => false,
        Target::Hit(_)
        | Target::Reset(_)
        | Target::Tab(_)
        | Target::Minimize
        | Target::Maximize
        | Target::FullScreen
        | Target::Close
        | Target::Ring
        | Target::Chooser
        | Target::Choose(_)
        | Target::Eye(_)
        | Target::Reorder(_)
        | Target::Remove
        | Target::Plus
        | Target::Video
        | Target::Strip(_)
        | Target::Transform
        | Target::Add(_)
        | Target::AddWindow(_)
        | Target::AddDevice(_)
        | Target::AddDisplay(_)
        | Target::Captures
        | Target::Capture(_)
        | Target::SeparateFile
        | Target::Sounds
        | Target::AddSound(_)
        | Target::Scene(_)
        | Target::AddScene
        | Target::MoveScene(_)
        | Target::RemoveScene
        | Target::Mask(_)
        | Target::Swatch
        | Target::Letters
        | Target::Mirror(_)
        | Target::Align(_)
        | Target::Lock
        | Target::Look(_)
        | Target::Slides
        | Target::Pace(_)
        | Target::Shuffle
        | Target::StripMute(_)
        | Target::Route(..)
        | Target::Mono
        | Target::DesktopSound
        | Target::Link(_)
        | Target::Folder
        | Target::Confirm
        | Target::Skip
        | Target::Back
        | Target::Press
        | Target::Chapter(_)
        | Target::Edit
        | Target::Answer(..)
        | Target::Become(..)
        | Target::Guide
        | Target::OverlayOn
        | Target::Hud
        | Target::Orbit
        | Target::Convergence
        | Target::InteractKeys
        | Target::PlayOverlay
        | Target::Kind(_)
        | Target::Starred
        | Target::Sort
        | Target::Sorted(_)
        | Target::SearchClear
        | Target::CardStar(_)
        | Target::CardKeep(_)
        | Target::ReviewEnd
        | Target::CardTrash(_)
        | Target::CardRename(_)
        | Target::CardTag(_)
        | Target::CardShare(_)
        | Target::CardCopy(_)
        | Target::CardReveal(_)
        | Target::ClipCopy
        | Target::ClipReveal
        | Target::Entry(_)
        | Target::Undo
        | Target::PlayerClose
        | Target::PlayPause
        | Target::Speed
        | Target::PieceSpeed(_)
        | Target::PieceSpeedReset
        | Target::PiecePitch
        | Target::Transition(_)
        | Target::TransitionBlend(_)
        | Target::TransitionLength(_)
        | Target::TitleSize(_)
        | Target::ClipStar
        | Target::Tag(_)
        | Target::AddTag
        | Target::Mute(_)
        | Target::Solo(_)
        | Target::ListenMute
        | Target::ClipTrash
        | Target::Tool(_)
        | Target::ScaleTo(_)
        | Target::Aspect(_)
        | Target::Webcam
        | Target::Export
        | Target::ExportPanel
        | Target::ExportPage
        | Target::OutFormat(_)
        | Target::OutSize(_)
        | Target::OutRate(_)
        | Target::Uncrop
        | Target::RenderTo(_)
        | Target::Cap(_)
        | Target::Copy
        | Target::Reveal
        | Target::Send
        | Target::Bind(_)
        | Target::Length(_)
        | Target::TrackOn(_)
        | Target::DropApp(_)
        | Target::AddApp
        | Target::AddGame(_)
        | Target::AddSeenGame(..)
        | Target::BrowseGame(_)
        | Target::ForgetGame(_)
        | Target::IgnoreGame(_)
        | Target::DropGame(..)
        | Target::Startup
        | Target::UpdateCheck
        | Target::Review
        | Target::CleanUp
        | Target::After
        | Target::PerGame
        | Target::CopySaved
        | Target::Release
        | Target::News
        | Target::Later
        | Target::Update
        | Target::PasteWebhook
        | Target::ClearWebhook
        | Target::Logs
        | Target::Arrange(_)
        | Target::Appearance(_)
        | Target::IslandOpens(_)
        | Target::Meters(_)
        | Target::CanvasRuns(_)
        | Target::Rounded
        | Target::Shown(_)
        | Target::Page(_)
        | Target::Field(_)
        | Target::Open(_)
        | Target::Pick(..)
        | Target::Cursor
        | Target::Desktop
        | Target::Mode(_)
        | Target::Rate(_)
        | Target::Lookahead
        | Target::PsychoVisual => true,
    }
}

#[cfg(test)]
mod tests {
    use glint_ui::scene::Ink;

    use super::*;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    fn fill(id: &'static str, rect: Rect) -> Item {
        Item::Fill {
            id,
            rect,
            radius: 4.0,
            ink: Ink::Fill,
            opacity: 1.0,
            stroke: 0.0,
            turn: None,
        }
    }

    #[test]
    fn a_pressed_control_gives_and_comes_back_when_let_go() {
        let tokens = Tokens::builtin();
        let mut touch = Touch::default();
        touch.down(Target::Close, ms(0), &tokens);
        assert!(touch.moving(ms(10)));
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        // In within the constant tier, give or take its settle.
        assert!(touch.felt(Target::Close, ms(tier * 2)).press > 0.95);
        // Let go mid-way: it turns back from where it is, no jump.
        let mut quick = Touch::default();
        quick.down(Target::Close, ms(0), &tokens);
        let at = quick.felt(Target::Close, ms(40)).press;
        quick.up(ms(40));
        let after = quick.felt(Target::Close, ms(41)).press;
        assert!((at - after).abs() < 0.1, "{at} {after}");
        assert!(!quick.moving(ms(1000)));
        assert_eq!(quick.felt(Target::Close, ms(1000)).press, 0.0);
        // Dragged controls do not give.
        let mut drag = Touch::default();
        drag.down(Target::Scrub(0.5), ms(0), &tokens);
        assert!(!drag.moving(ms(10)));
    }

    #[test]
    fn a_key_presses_in_part_way_and_lets_go() {
        let tokens = Tokens::builtin();
        let mut touch = Touch::default();
        touch.tap(Target::Export, ms(0), &tokens);
        let peak = (1..300)
            .map(|t| touch.felt(Target::Export, ms(t)).press)
            .fold(0.0, f64::max);
        let want = tokens.motion.touch.tap;
        assert!((peak - want).abs() < 0.05, "{peak} vs {want}");
        assert!(!touch.moving(ms(1000)));
    }

    #[test]
    fn what_lies_on_a_pressed_control_shrinks_about_its_middle_and_nothing_else_moves() {
        let tokens = Tokens::builtin();
        let button = Rect::new(100.0, 100.0, 32.0, 32.0);
        let regions = vec![(button, Target::Close)];
        let mut touch = Touch::default();
        touch.down(Target::Close, ms(0), &tokens);
        let mut items = vec![
            fill("glyph", Rect::new(108.0, 108.0, 16.0, 16.0)),
            fill("elsewhere", Rect::new(0.0, 0.0, 50.0, 50.0)),
        ];
        let before = items.clone();
        touch.apply(&mut items, &regions, Target::None, ms(500), &tokens, false);
        let b = items[0].bounds();
        assert!(b.w < 16.0 && b.w > 14.0, "{b:?}");
        assert_eq!(b.center(), (116.0, 116.0));
        assert_eq!(items[1], before[1]);
        // A wide row gives no more than `press_px`.
        let row = Rect::new(0.0, 200.0, 400.0, 40.0);
        let mut touch = Touch::default();
        touch.down(Target::Startup, ms(0), &tokens);
        let mut items = vec![fill("row", row)];
        touch.apply(
            &mut items,
            &[(row, Target::Startup)],
            Target::None,
            ms(500),
            &tokens,
            false,
        );
        let w = items[0].bounds().w;
        assert!(400.0 - w <= tokens.motion.touch.press_px + 1e-9, "{w}");
        // Reduced motion: nothing moves.
        let mut items = vec![fill("glyph", Rect::new(108.0, 108.0, 16.0, 16.0))];
        let mut touch = Touch::default();
        touch.down(Target::Close, ms(0), &tokens);
        touch.apply(&mut items, &regions, Target::None, ms(500), &tokens, true);
        assert_eq!(items[0].bounds().w, 16.0);
    }

    #[test]
    fn a_wash_fades_in_under_the_hand_and_out_when_it_leaves() {
        let tokens = Tokens::builtin();
        let button = Rect::new(100.0, 100.0, 32.0, 32.0);
        let regions = vec![(button, Target::Close)];
        let wash = fill("button hover", button);
        let mut touch = Touch::default();
        touch.point(Target::Close, ms(0), &tokens);
        // Coming in: drawn at the hover's strength.
        let mut items = vec![wash.clone()];
        touch.apply(&mut items, &regions, Target::Close, ms(20), &tokens, true);
        let early = items[0].opacity();
        assert!(early > 0.0 && early < 1.0, "{early}");
        touch.keep(
            std::slice::from_ref(&wash),
            &regions,
            Target::Close,
            ms(400),
            &tokens,
        );
        // The hand leaves: the view no longer draws it, the kept one fades.
        touch.point(Target::None, ms(500), &tokens);
        let mut items = Vec::new();
        touch.apply(&mut items, &regions, Target::None, ms(520), &tokens, true);
        assert_eq!(items.len(), 1);
        let fading = items[0].opacity();
        assert!(fading > 0.0 && fading < 1.0, "{fading}");
        let mut items = Vec::new();
        touch.apply(&mut items, &regions, Target::None, ms(2000), &tokens, true);
        assert!(items.is_empty());
    }

    /// What goes back fading goes under the control's own glyphs, not under what
    /// was drawn before the control (a picture's small parts inside its region).
    #[test]
    fn what_fades_out_goes_back_under_the_control_s_glyphs() {
        let image = |id: &'static str, rect: Rect| Item::Image {
            id,
            rect,
            chamfer: 0.0,
            radius: 0.0,
            picture: glint_ui::scene::Picture {
                key: 1,
                width: 1,
                height: 1,
                bgra: std::sync::Arc::from([0u8; 4].as_slice()),
            },
            opacity: 1.0,
            blur: 0.0,
            clip: None,
            uv: [0.0, 0.0, 1.0, 1.0],
            turn: None,
            on_picture: false,
        };
        let r = Rect::new(0.0, 0.0, 40.0, 20.0);
        let inside = Rect::new(10.0, 5.0, 10.0, 10.0);
        let items = vec![
            image("under", inside),
            fill("button", r),
            image("glyph", inside),
            fill("far", Rect::new(100.0, 0.0, 10.0, 10.0)),
        ];
        assert_eq!(
            under_glyphs(&items, r),
            2,
            "under the glyph, over the ground"
        );
        assert_eq!(
            under_glyphs(&items[2..3], r),
            0,
            "a ghost button: under its glyph"
        );
        assert_eq!(under_glyphs(&items[1..2], r), 1, "no glyph: over the last");
        assert_eq!(under_glyphs(&items[3..], r), 1, "nothing there: on top");
        // A known limit: a picture's small part inside a ghost button's region,
        // with no ground between them, is taken for part of its glyph run.
    }

    #[test]
    fn a_chosen_ground_fades_in_as_it_is_chosen_and_out_as_it_is_not() {
        let tokens = Tokens::builtin();
        let chip = Rect::new(100.0, 100.0, 24.0, 24.0);
        let regions = vec![(chip, Target::Route(0, 2))];
        let ground = fill("chip on", chip);
        let mut touch = Touch::default();
        // Shown chosen from the first: as it is, no fade.
        touch.keep(
            std::slice::from_ref(&ground),
            &regions,
            Target::None,
            ms(0),
            &tokens,
        );
        let mut items = vec![ground.clone()];
        touch.apply(&mut items, &regions, Target::None, ms(0), &tokens, false);
        assert_eq!(items[0].opacity(), 1.0);
        // No longer chosen: the ground kept fades out under what is drawn.
        touch.keep(&[], &regions, Target::None, ms(100), &tokens);
        let mut items = Vec::new();
        touch.apply(&mut items, &regions, Target::None, ms(130), &tokens, false);
        assert_eq!(items.len(), 1);
        let out = items[0].opacity();
        assert!(out > 0.0 && out < 1.0, "{out}");
        assert!(touch.moving(ms(130)));
        // The amount the look is drawn from moves with it.
        let chosen = touch.felt(Target::Route(0, 2), ms(130)).chosen;
        assert!((chosen - out).abs() < 1e-9, "{chosen} {out}");
        // The scene with the fading ground in it does not count it as chosen.
        touch.keep(&items, &regions, Target::None, ms(130), &tokens);
        let mut later = Vec::new();
        touch.apply(&mut later, &regions, Target::None, ms(160), &tokens, false);
        assert!(later[0].opacity() < out, "{} {out}", later[0].opacity());
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        let mut items = Vec::new();
        touch.apply(
            &mut items,
            &regions,
            Target::None,
            ms(100 + 4 * tier),
            &tokens,
            false,
        );
        assert!(items.iter().all(|i| i.opacity() < 0.02), "{items:?}");
        // Chosen again: it fades in.
        let at = 100 + 4 * tier;
        touch.keep(
            std::slice::from_ref(&ground),
            &regions,
            Target::None,
            ms(at),
            &tokens,
        );
        let mut items = vec![ground.clone()];
        touch.apply(
            &mut items,
            &regions,
            Target::None,
            ms(at + 30),
            &tokens,
            false,
        );
        let coming = items[0].opacity();
        assert!(coming > 0.0 && coming < 1.0, "{coming}");
        // Gone from the screen: forgotten, and shown again chosen it is as it is.
        touch.keep(&[], &[], Target::None, ms(at + 40), &tokens);
        touch.keep(
            std::slice::from_ref(&ground),
            &regions,
            Target::None,
            ms(at + 50),
            &tokens,
        );
        let mut items = vec![ground.clone()];
        touch.apply(
            &mut items,
            &regions,
            Target::None,
            ms(at + 50),
            &tokens,
            false,
        );
        assert_eq!(items[0].opacity(), 1.0);
    }
}
