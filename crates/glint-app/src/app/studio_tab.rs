//! The Studio tab's decisions: which game's profile is edited, the
//! game chooser, and the panel's buttons. Pure.
//!
//! With no game running, Studio edits the game it last saw (`Profiles::seen`), with
//! that game's reference frame as the picture, and any known game can be chosen.
//! A game that starts takes Studio over, so its live picture shows.

use glint_core::clock::Timestamp;
use glint_core::profiles::Seen;
use glint_core::scene::{Kind, Source};
use glint_core::tokens::Tokens;
use glint_ui::motion::GlintKind;

use super::{App, Cmd, Key, Mods, cue};
use crate::coast::Scroller;
use crate::studio::{Edit, GAME_FALLBACK, PREVIEWS, PreviewPlan};
use crate::system::FRACTION_STEP;
use crate::view::{Layout, Target};
use glint_ui::strings;

impl App {
    /// How near a handle or the turn handle a press must be, in frame px, for the
    /// canvas laid out as `layout`.
    pub(crate) fn reach(layout: &Layout, tokens: &Tokens) -> crate::studio::Reach {
        let k = layout.canvas_scale.max(1e-6);
        crate::studio::Reach {
            handle: (tokens.layout.handle / k) as f32,
            turn: (tokens.studio.turn_reach / k) as f32,
        }
    }

    /// The source the pointer points at (the canvas answers the hand):
    /// on the canvas, the one a press there would take; in the sources' list, the
    /// one whose row (or eye) it is on. None while one is dragged, a popover is
    /// open or anything else is under it.
    pub(super) fn point_source(&self, layout: &Layout, tokens: &Tokens) -> Option<usize> {
        if self.tab != super::Tab::Studio
            || self.studio.dragging()
            || self.popover.is_some()
            || self.palette.open
            || self.first_run.is_some()
        {
            return None;
        }
        match self.hover {
            Target::Source(i) | Target::Eye(i) => Some(i),
            Target::Canvas => {
                let p = layout.to_frame(self.pointer.0, self.pointer.1);
                self.studio
                    .hit(p, Self::reach(layout, tokens))
                    .map(|(i, _)| i)
            }
            _ => None,
        }
    }

    /// The exe of the game being captured, empty for none.
    pub fn target_exe(&self) -> String {
        self.status
            .as_ref()
            .and_then(|s| s.target.as_ref())
            .map(|t| t.exe.clone())
            .unwrap_or_default()
    }

    /// The edited profile's exe: the game chosen, else the one captured,
    /// else the one last seen, else the default profile's (empty).
    pub fn editing_exe(&self) -> String {
        if let Some(exe) = &self.chosen {
            return exe.clone();
        }
        let target = self.target_exe();
        if !target.is_empty() {
            return target;
        }
        self.profiles
            .as_ref()
            .and_then(|p| p.seen.first())
            .map(|s| s.exe.clone())
            .unwrap_or_default()
    }

    /// The edited game's name, empty for the default profile.
    pub fn editing_name(&self) -> String {
        let exe = self.editing_exe();
        if exe.is_empty() {
            return String::new();
        }
        self.studio_games()
            .into_iter()
            .find(|g| g.exe.eq_ignore_ascii_case(&exe))
            .map_or(exe, |g| g.name)
    }

    /// Whether the edited game is the one being captured, so its live frame shows.
    pub fn live(&self) -> bool {
        let target = self.target_exe();
        !target.is_empty() && target.eq_ignore_ascii_case(&self.editing_exe())
    }

    /// What Studio's live preview asks for: the config's rate and height,
    /// where 0 follows the output (its rate, else the encoder's; its size, else the
    /// picture's own). Frames are fitted in a box three heights wide, so any game's
    /// aspect keeps the height.
    pub fn preview_plan(&self) -> PreviewPlan {
        let p = self.config.studio;
        let output = self.studio.profile.output;
        let fps = match (p.preview_fps, output.fps) {
            (0, 0) => self.studio.config_fps.max(1),
            (0, fps) | (fps, _) => fps,
        };
        let max = glint_core::profiles::MAX_SIDE;
        let height = match (p.preview_height, output.height) {
            (0, 0) => max,
            (0, h) | (h, _) => h,
        };
        PreviewPlan {
            every: std::time::Duration::from_secs_f64(1.0 / f64::from(fps)),
            size: (height.saturating_mul(3).min(max), height.min(max)),
        }
    }

    /// Whether the edited game's video comes out other than System's would make it:
    /// a size or rate of its own that differs from the config's. A game's profile
    /// starts as a copy of the default's, so a value stored but equal to System's is
    /// not the game's own.
    pub fn own_video(&self) -> bool {
        let e = &self.config.encode;
        let general = glint_core::profiles::Output::default().with_defaults(e.height, e.fps);
        self.studio.profile.output.with_defaults(e.height, e.fps) != general
    }

    /// Which of [`PREVIEWS`] the config holds, if one.
    pub fn preview_choice(&self) -> Option<usize> {
        let p = self.config.studio;
        PREVIEWS
            .iter()
            .position(|(fps, h)| *fps == p.preview_fps && *h == p.preview_height)
    }

    /// What the chooser offers: the game captured, every game seen or with its own
    /// profile (the most recent first), then the default profile (an empty exe).
    pub fn studio_games(&self) -> Vec<Seen> {
        let mut games: Vec<Seen> = Vec::new();
        if let Some(t) = self.status.as_ref().and_then(|s| s.target.as_ref()) {
            games.push(Seen {
                exe: t.exe.clone(),
                name: t.name.clone(),
            });
        }
        for game in self
            .profiles
            .as_ref()
            .map(|p| p.known())
            .unwrap_or_default()
        {
            if !games.iter().any(|g| g.exe.eq_ignore_ascii_case(&game.exe)) {
                games.push(game);
            }
        }
        games.push(Seen::default());
        games
    }

    /// The edited game may have changed: take its profile, forget the other game's
    /// picture, and read this one's reference frame and images.
    pub(super) fn follow(&mut self) -> Vec<Cmd> {
        let exe = self.editing_exe();
        if !self.studio.profile.exe.eq_ignore_ascii_case(&exe)
            && let Some(profiles) = self.profiles.clone()
        {
            self.take_profiles(profiles);
            self.game_frame = None;
            self.studio.game = GAME_FALLBACK;
            self.fit_reference();
        }
        let mut out = Vec::new();
        let have = self
            .reference
            .as_ref()
            .is_some_and(|(e, _)| e.eq_ignore_ascii_case(&exe));
        if !exe.is_empty() && !have {
            self.reference = Some((exe.clone(), None));
            out.push(Cmd::LoadReference(exe));
        }
        out.extend(self.load_images());
        out
    }

    /// The canvas takes the reference frame's aspect, until a live frame says
    /// otherwise.
    pub(super) fn fit_reference(&mut self) {
        if self.game_frame.is_some() {
            return;
        }
        let exe = self.editing_exe();
        if let Some((e, Some(p))) = &self.reference
            && e.eq_ignore_ascii_case(&exe)
        {
            let scale = f64::from(GAME_FALLBACK.1) / f64::from(p.height.max(1));
            self.studio.game = (
                ((f64::from(p.width) * scale).round() as u32).max(2),
                GAME_FALLBACK.1,
            );
        }
    }

    /// Edit the `index`th game of [`App::studio_games`].
    fn choose(&mut self, index: usize) -> Vec<Cmd> {
        let Some(game) = self.studio_games().into_iter().nth(index) else {
            return Vec::new();
        };
        self.popover = None;
        self.studio_scroll = 0.0;
        // Choosing the game being captured follows it again.
        let target = self.target_exe();
        self.chosen = if !target.is_empty() && target.eq_ignore_ascii_case(&game.exe) {
            None
        } else {
            Some(game.exe)
        };
        let mut out = self.follow();
        out.push(Cmd::Cue(cue::SELECT));
        out
    }

    /// The pointer at height `y` while a row is lifted: the row it is over (a row
    /// runs to the next one, so the game's sound and the gaps count), or the
    /// nearest end, becomes the lifted source's layer.
    /// Starts typing the selected text source's words, chosen.
    pub(super) fn start_words(&mut self) {
        let Some(index) = self.studio.selected else {
            return;
        };
        let Some(source) = self.studio.profile.sources().get(index) else {
            return;
        };
        if source.kind != Kind::Text {
            return;
        }
        self.words = Some(super::WordsDraft {
            index,
            before: source.text.words.clone(),
            fresh: true,
        });
    }

    /// The typed words' source, while it is still the one being typed in.
    fn words_source(&mut self) -> Option<&mut Source> {
        let index = self.words.as_ref()?.index;
        self.studio
            .profile
            .sources_mut()
            .get_mut(index)
            .filter(|s| s.kind == Kind::Text)
    }

    /// Text typed into the words, if they are being typed. The first replaces them.
    pub(super) fn words_typed(&mut self, text: &str) -> bool {
        let Some(fresh) = self.words.as_ref().map(|w| w.fresh) else {
            return false;
        };
        let printable: String = text.chars().filter(|c| !c.is_control()).collect();
        if printable.is_empty() {
            return true;
        }
        if let Some(source) = self.words_source() {
            if fresh {
                source.text.words.clear();
            }
            source.text.words.push_str(&printable);
        }
        if let Some(w) = &mut self.words {
            w.fresh = false;
        }
        true
    }

    /// The keys that edit words being typed: Backspace, Shift+Enter for a new line,
    /// Enter to keep them, Escape to put back what was there. Every other key
    /// waits, so nothing under the words moves, but Ctrl's shortcuts.
    pub(super) fn words_key(&mut self, key: Key, mods: Mods, now: Timestamp) -> Option<Vec<Cmd>> {
        let fresh = self.words.as_ref()?.fresh;
        match key {
            Key::Backspace => {
                if let Some(source) = self.words_source() {
                    if fresh {
                        source.text.words.clear();
                    } else {
                        source.text.words.pop();
                    }
                }
                if let Some(w) = &mut self.words {
                    w.fresh = false;
                }
                Some(Vec::new())
            }
            Key::Enter if mods.shift => {
                if let Some(source) = self.words_source() {
                    if fresh {
                        source.text.words.clear();
                    }
                    source.text.words.push('\n');
                }
                if let Some(w) = &mut self.words {
                    w.fresh = false;
                }
                Some(Vec::new())
            }
            Key::Enter => {
                self.popover = None;
                Some(self.commit_words(now))
            }
            Key::Escape => {
                self.cancel_words();
                self.popover = None;
                Some(Vec::new())
            }
            _ if mods.ctrl => None,
            _ => Some(Vec::new()),
        }
    }

    /// Keeps the typed words, as one step. Words typed away to nothing put back
    /// what was there: a text has words.
    pub(super) fn commit_words(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(draft) = self.words.take() else {
            return Vec::new();
        };
        let Some(source) = self
            .studio
            .profile
            .sources_mut()
            .get_mut(draft.index)
            .filter(|s| s.kind == Kind::Text)
        else {
            return Vec::new();
        };
        let typed = std::mem::replace(&mut source.text.words, draft.before);
        if typed.trim().is_empty() {
            return Vec::new();
        }
        let selected = self.studio.selected;
        self.studio.selected = Some(draft.index);
        let edit = self.studio.set_words(typed);
        self.studio.selected = selected;
        self.send_profile(edit, now)
    }

    /// Puts back the words as they were before typing.
    pub(super) fn cancel_words(&mut self) {
        let Some(draft) = self.words.take() else {
            return;
        };
        if let Some(source) = self
            .studio
            .profile
            .sources_mut()
            .get_mut(draft.index)
            .filter(|s| s.kind == Kind::Text)
        {
            source.text.words = draft.before;
        }
    }

    /// The picker's hue: the selected color keeps its saturation and value.
    fn set_hue(&mut self, hue: f32) -> crate::studio::Edit {
        let hue = hue.clamp(0.0, 360.0);
        self.popover = Some(super::Popover::Color {
            hue: hue.round() as u16,
        });
        let color = self
            .studio
            .selected
            .and_then(|i| self.studio.profile.sources().get(i))
            .map(|s| s.color.clone())
            .unwrap_or_default();
        let (_, saturation, value) = glint_core::scene::hsv_of(&color);
        self.studio
            .set_color(glint_core::scene::hex_of_hsv(hue, saturation, value))
    }

    /// The color picker under the pointer while its square or strip is held: the
    /// color follows, one undo step a drag.
    pub(super) fn pick_color(&mut self, pressed: Option<Target>, layout: &Layout, x: f64, y: f64) {
        let Some(super::Popover::Color { hue }) = self.popover else {
            return;
        };
        let Some(i) = self.studio.selected else {
            return;
        };
        let color = match pressed {
            Some(Target::Shade(..)) => {
                let (saturation, value) = layout.studio.shade_value(x, y);
                glint_core::scene::hex_of_hsv(f32::from(hue), saturation, value)
            }
            Some(Target::Hue(_)) => {
                let along = layout.studio.hue_value(x);
                self.popover = Some(super::Popover::Color {
                    hue: along.round() as u16,
                });
                let current = self
                    .studio
                    .profile
                    .sources()
                    .get(i)
                    .map(|s| s.color.clone())
                    .unwrap_or_default();
                let (_, saturation, value) = glint_core::scene::hsv_of(&current);
                glint_core::scene::hex_of_hsv(along, saturation, value)
            }
            _ => return,
        };
        if let Some(s) = self.studio.profile.sources_mut().get_mut(i)
            && s.kind == Kind::Color
        {
            s.color = color;
        }
    }

    pub(super) fn studio_lift_to(&mut self, y: f64, layout: &Layout) {
        let rows = &layout.studio.rows;
        let Some(first) = rows.first() else {
            return;
        };
        let under = rows
            .iter()
            .rev()
            .find(|r| y >= r.row.y)
            .map_or(first.index, |r| r.index);
        self.studio.lift_to(under);
    }

    /// Opens or closes Studio's sources: the button's glass grows into the
    /// list as the canvas makes room, or the list folds back into it. Written to the
    /// window's settings, so they come back as they were left; whatever was open
    /// over them closes.
    fn toggle_sources(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        use glint_core::config::Panel;
        let window = &mut self.config.window;
        let shown = !window.shows(Panel::Sources);
        if shown {
            window.hidden.retain(|panel| *panel != Panel::Sources);
        } else {
            window.hidden.push(Panel::Sources);
        }
        let section = crate::settings::Section::Window(window.clone());
        self.sources.go(
            shown,
            now,
            tokens.motion.sources.spring,
            tokens,
            self.reduced,
        );
        self.popover = None;
        self.menu = None;
        vec![Cmd::SetSection(Box::new(section)), Cmd::Cue(cue::SELECT)]
    }

    /// Keys on the Studio tab. Tab walks its controls as
    /// they read, a row of the list brought into view; Enter presses the one the
    /// keyboard is on. The arrows move the fader or the opacity the keyboard is on
    /// a step, else the selected source a nudge, further with Shift. Escape lets go
    /// of the keyboard's control, then of the selection.
    pub(super) fn studio_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let arrow = matches!(key, Key::Left | Key::Right | Key::Up | Key::Down);
        let up = matches!(key, Key::Right | Key::Up);
        match (key, self.focus) {
            (Key::Tab, _) => {
                self.tab_on(&layout.order, mods.shift);
                self.studio_show_focus(layout, now, tokens);
                return Vec::new();
            }
            (Key::Escape, Some(_)) => {
                self.focus = None;
                return Vec::new();
            }
            (Key::Enter, Some(focus)) if !focus.keyed_only() => {
                return self.studio_press(focus, now, layout, tokens);
            }
            (_, Some(Target::Fader(i, _))) if arrow => {
                return self.step_fader(i, up, now, tokens);
            }
            (_, Some(Target::Opacity(_))) if arrow => {
                let Some(was) = self
                    .studio
                    .selected
                    .and_then(|i| self.studio.profile.sources().get(i))
                    .map(|s| f64::from(s.opacity))
                else {
                    return Vec::new();
                };
                let step = if up { FRACTION_STEP } else { -FRACTION_STEP };
                let at = (was + step).clamp(0.0, 1.0) as f32;
                return self
                    .studio_target(Target::Opacity(at), now, tokens)
                    .unwrap_or_default();
            }
            _ => {}
        }
        let step = if mods.shift {
            tokens.layout.nudge_fast
        } else {
            tokens.layout.nudge
        } as f32;
        let edit = match key {
            Key::Escape => {
                self.studio.selected = None;
                return Vec::new();
            }
            Key::Left => self.studio.nudge(-step, 0.0),
            Key::Right => self.studio.nudge(step, 0.0),
            Key::Up => self.studio.nudge(0.0, -step),
            Key::Down => self.studio.nudge(0.0, step),
            Key::Delete | Key::Backspace => {
                let edit = self.studio.delete();
                let mut out = self.send_profile(edit, now);
                if edit != Edit::None {
                    out.push(Cmd::Cue(cue::DELETE));
                }
                return out;
            }
            Key::Letter('H') => self.studio.toggle_visible(),
            // Turn a step, mirror, and lock.
            Key::Letter('R') => self
                .studio
                .turn_by(tokens.studio.turn_step as f32, !mods.shift),
            Key::Letter('M') => self.studio.mirror(!mods.shift),
            Key::Letter('L') => self.studio.toggle_lock(),
            _ => Edit::None,
        };
        self.send_profile(edit, now)
    }

    /// Enter on Studio's `focus`: pressed as the hand presses it, a disabled one
    /// refused. A key is a whole press: a row it lifts to change layer is
    /// set down where it is.
    fn studio_press(
        &mut self,
        focus: Target,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        if !crate::able::can(self, focus) {
            return vec![Cmd::Cue(cue::FAILED)];
        }
        self.touch.tap(focus, now, tokens);
        let out = self.activate(focus, now, layout, tokens);
        if self.studio.lifting() {
            self.studio.release();
        }
        out
    }

    /// Brings the list's control the keyboard is on whole into its view, gliding
    /// as a wheel's notch does. The handle, the canvas and the lens do
    /// not scroll.
    fn studio_show_focus(&mut self, layout: &Layout, now: Timestamp, tokens: &Tokens) {
        let l = &layout.studio;
        let (Some(_), Some(focus)) = (l.list, self.focus) else {
            return;
        };
        let Some((r, _)) = l.listed().into_iter().find(|(_, t)| t.same(focus)) else {
            return;
        };
        let band = (l.view.y, l.view.y + l.view.h);
        let max = l.max_scroll();
        self.bring_into_view(Scroller::Studio, r, band, max, tokens, Some(now));
    }

    /// What a Studio panel control does; `None` for a control that is not one.
    pub(super) fn studio_target(
        &mut self,
        target: Target,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Option<Vec<Cmd>> {
        Some(match target {
            // The game's video, the games and the sources to add open over
            // everything.
            Target::Video => {
                self.popover = Some(super::Popover::Video);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Chooser => {
                self.popover = Some(super::Popover::Games);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Plus => {
                self.popover = Some(super::Popover::Add);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Scene(index) => self.scene_pressed(index, now, tokens),
            Target::AddScene => self.add_scene(now, tokens),
            Target::SceneName => {
                if self.scene_name.is_none() {
                    self.start_name();
                }
                Vec::new()
            }
            Target::MoveScene(later) => self.move_shown(later, now, tokens),
            Target::RemoveScene => self.remove_shown(now),
            Target::Choose(index) => self.choose(index),
            // The sources open from their button and close into it.
            Target::Shown(glint_core::config::Panel::Sources) => self.toggle_sources(now, tokens),
            Target::Source(index) => {
                // Selected, and lifted: dragged over the other rows it changes layer.
                let fresh = self.studio.selected != Some(index);
                self.studio.lift(index);
                if !fresh {
                    return Some(Vec::new());
                }
                self.glint.trigger(now, GlintKind::Selection, self.reduced);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Eye(index) => {
                self.studio.selected = Some(index);
                let edit = self.studio.toggle_visible();
                self.send_profile(edit, now)
            }
            Target::Reorder(forward) => {
                let edit = self.studio.reorder(forward);
                self.send_profile(edit, now)
            }
            Target::Remove => {
                let edit = self.studio.delete();
                let mut out = self.send_profile(edit, now);
                if edit != Edit::None {
                    out.push(Cmd::Cue(cue::DELETE));
                }
                out
            }
            Target::Add(Kind::Image) => {
                self.popover = None;
                vec![Cmd::PickImage]
            }
            Target::Add(Kind::Window) => {
                self.popover = Some(super::Popover::Windows);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Add(Kind::Device) => {
                self.popover = Some(super::Popover::Devices);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Sounds => {
                self.popover = Some(super::Popover::Sounds);
                vec![Cmd::Cue(cue::SELECT)]
            }

            // Words start as the kind's name, chosen: the first key types over them.
            Target::Add(Kind::Text) => {
                let edit = self.studio.add(Source::text(strings::SOURCE_TEXT));
                self.glint.trigger(now, GlintKind::Selection, self.reduced);
                self.popover = Some(super::Popover::Words);
                self.start_words();
                self.send_profile(edit, now)
            }
            Target::Add(Kind::Video) => {
                self.popover = None;
                vec![Cmd::PickVideo]
            }
            Target::Add(Kind::Slideshow) => {
                self.popover = None;
                vec![Cmd::PickSlides]
            }
            Target::Slides => {
                self.popover = Some(super::Popover::Slides);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Pace(ms) => {
                let edit = self.studio.set_pace(ms);
                self.send_profile(edit, now)
            }
            Target::Shuffle => {
                let edit = self.studio.toggle_shuffle();
                self.send_profile(edit, now)
            }
            Target::Letters => {
                self.popover = Some(super::Popover::Words);
                self.start_words();
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Transform => {
                self.popover = Some(super::Popover::Transform);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Mirror(across) => {
                let edit = self.studio.mirror(across);
                self.send_profile(edit, now)
            }
            Target::Align(align) => {
                let edit = self.studio.set_align(align);
                self.send_profile(edit, now)
            }
            Target::Lock => {
                let edit = self.studio.toggle_lock();
                self.send_profile(edit, now)
            }
            Target::Words => {
                if self.words.is_none() {
                    self.start_words();
                }
                Vec::new()
            }
            Target::Look(look) => {
                let edit = self.studio.toggle_look(look);
                self.send_profile(edit, now)
            }
            // A color starts as the accent: plainly a fill, not a capture gone dark.
            Target::Add(Kind::Color) => {
                self.popover = None;
                let accent = tokens.accent(glint_core::tokens::Theme::Dark).to_hex();
                let edit = self.studio.add(Source::color(accent));
                self.glint.trigger(now, GlintKind::Selection, self.reduced);
                self.send_profile(edit, now)
            }
            Target::Swatch => {
                let color = self
                    .studio
                    .selected
                    .and_then(|i| self.studio.profile.sources().get(i))
                    .map(|s| s.color.clone())
                    .unwrap_or_default();
                let (hue, ..) = glint_core::scene::hsv_of(&color);
                self.popover = Some(super::Popover::Color {
                    hue: hue.round() as u16,
                });
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Shade(saturation, value) => {
                let Some(super::Popover::Color { hue }) = self.popover else {
                    return Some(Vec::new());
                };
                let color = glint_core::scene::hex_of_hsv(f32::from(hue), saturation, value);
                let edit = self.studio.set_color(color);
                self.send_profile(edit, now)
            }
            Target::Hue(hue) => {
                let edit = self.set_hue(hue);
                self.send_profile(edit, now)
            }
            Target::AddDevice(i) => {
                self.popover = None;
                let Some(name) = self
                    .studio
                    .addable_devices()
                    .get(i)
                    .map(|d| (*d).to_owned())
                else {
                    return Some(Vec::new());
                };
                let edit = self.studio.add(Source::device(name));
                self.glint.trigger(now, GlintKind::Selection, self.reduced);
                self.send_profile(edit, now)
            }
            Target::AddWindow(i) => {
                self.popover = None;
                let Some(exe) = self.studio.addable_windows().get(i).map(|w| w.exe.clone()) else {
                    return Some(Vec::new());
                };
                let edit = self.studio.add(Source::window(exe));
                self.glint.trigger(now, GlintKind::Selection, self.reduced);
                self.send_profile(edit, now)
            }
            Target::Add(kind) => {
                self.popover = None;
                let source = match kind {
                    Kind::Display => self.studio.next_display().map(Source::display),
                    _ if self.studio.has(kind) => None,
                    Kind::Game => Some(Source::game()),
                    _ => Some(Source::webcam()),
                };
                let Some(source) = source else {
                    return Some(Vec::new());
                };
                let edit = self.studio.add(source);
                self.glint.trigger(now, GlintKind::Selection, self.reduced);
                self.send_profile(edit, now)
            }
            Target::Mask(shape) => {
                let edit = self.studio.set_shape(shape, tokens.look.mask_radius as f32);
                self.send_profile(edit, now)
            }
            Target::Opacity(value) => {
                let edit = self.studio.set_opacity(value);
                self.send_profile(edit, now)
            }
            Target::Preview(choice) => {
                let Some((fps, height)) = PREVIEWS.get(choice).copied() else {
                    return Some(Vec::new());
                };
                if self.preview_choice() == Some(choice) {
                    return Some(Vec::new());
                }
                self.config.studio.preview_fps = fps;
                self.config.studio.preview_height = height;
                vec![
                    Cmd::SetSection(Box::new(crate::settings::Section::Studio(
                        self.config.studio,
                    ))),
                    Cmd::Cue(cue::SELECT),
                ]
            }
            _ => return None,
        })
    }
}
