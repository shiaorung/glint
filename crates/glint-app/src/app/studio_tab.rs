//! The Studio tab's decisions: which game's profile is edited, the
//! game chooser, and the panel's buttons. Pure.
//!
//! With no game running, Studio edits the game it last saw (`Profiles::seen`), with
//! that game's reference frame as the picture, and any known game can be chosen.
//! A game that starts takes Studio over, so its live picture shows; when what is
//! captured ends, Studio stays on what it edits.

use glint_core::clock::Timestamp;
use glint_core::profiles::{Profile, Seen};
use glint_core::scene::{Kind, Source};
use glint_core::tokens::Tokens;
use glint_ui::motion::GlintKind;

use super::{App, Chooser, Cmd, Key, Mods, Tab, cue};
use crate::coast::Scroller;
use crate::studio::{Edit, GAME_FALLBACK, PREVIEWS, PreviewPlan};
use crate::system::FRACTION_STEP;
use crate::view::{Layout, Target};
use glint_ui::strings;

/// The most typed to narrow the chooser: more than any game's name needs.
const FILTER_MAX: usize = 48;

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

    /// What is being captured, by exe: a game's, or the desktop's (empty).
    pub(super) fn captured_exe(&self) -> Option<&str> {
        let target = self.status.as_ref()?.target.as_ref()?;
        Some(&target.exe)
    }

    /// The exe of the game being captured, empty for none.
    pub fn target_exe(&self) -> String {
        self.captured_exe().unwrap_or_default().to_owned()
    }

    /// The edited profile's exe: the game chosen, else what Studio stays on though
    /// its capture ended, else what is captured (the desktop is drawn by the default
    /// profile, whose exe is empty), else the game last seen, else the default
    /// profile's.
    pub fn editing_exe(&self) -> String {
        if let Some(exe) = self.chosen.as_ref().or(self.stays.as_ref()) {
            return exe.clone();
        }
        if let Some(exe) = self.captured_exe() {
            return exe.to_owned();
        }
        // The game last seen that the chooser still offers: an ignored one is
        // not edited, or an edit would give it a layout of its own.
        self.profiles
            .as_ref()
            .and_then(|p| p.seen.iter().find(|s| !self.ignored(&s.exe)))
            .map(|s| s.exe.clone())
            .unwrap_or_default()
    }

    /// What is captured may be another than `before`, with `edited` in Studio till
    /// now. A game that starts takes Studio over, so its live picture shows, and is
    /// among the games seen from then on, which are asked for. What ends leaves
    /// Studio where it is, unless the game was just ignored.
    pub(super) fn capture_moved(&mut self, before: Option<&str>, edited: String) -> Vec<Cmd> {
        let after = self.captured_exe();
        let same = match (before, after) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            (a, b) => a == b,
        };
        if same {
            return Vec::new();
        }
        if after.is_some_and(|exe| !exe.is_empty()) {
            self.chosen = None;
            self.stays = None;
            return vec![Cmd::Ask(glint_core::ipc::Request::Profiles)];
        }
        if before.is_some() && self.told && !self.ignored(&edited) {
            self.stays = Some(edited);
        }
        Vec::new()
    }

    /// Whether `exe` is on the Ignore list (compared without case).
    fn ignored(&self, exe: &str) -> bool {
        let ignore = &self.config.games.ignore;
        ignore.iter().any(|e| e.eq_ignore_ascii_case(exe))
    }

    /// The edited game's name, empty for the default profile.
    pub fn editing_name(&self) -> String {
        let exe = self.editing_exe();
        if exe.is_empty() {
            return String::new();
        }
        self.chooser()
            .games
            .into_iter()
            .find(|g| g.exe.eq_ignore_ascii_case(&exe))
            .map_or(exe, |g| g.name)
    }

    /// The edited game's name as it is shown everywhere; empty for the default.
    pub fn editing_shown(&self) -> String {
        let name = self.editing_name();
        self.games.name(&name, &self.editing_exe()).to_owned()
    }

    /// Whether the edited game is the one being captured, so its live frame shows:
    /// the desktop's too, where the game's place shows it.
    pub fn live(&self) -> bool {
        self.captured_exe().is_some_and(|exe| {
            exe.eq_ignore_ascii_case(&self.editing_exe())
                && (!exe.is_empty() || self.config.capture.desktop)
        })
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

    /// What the chooser offers, in order: the game captured; the games with their
    /// own layout, then the other games seen, each the most recently captured
    /// first; then the default profile (an empty exe). A line parts the games with
    /// a layout (and the one captured) from the rest, and the rest from the default.
    /// What is typed with it open keeps only the games whose name holds it, or
    /// whose program starts with it (the default stays). The chooser's layout, drawing and choice all read
    /// this one list.
    pub fn chooser(&self) -> Chooser {
        let profiles = self.profiles.as_ref();
        let laid = |exe: &str| {
            profiles.is_some_and(|p| p.games.iter().any(|g| g.exe.eq_ignore_ascii_case(exe)))
        };
        let mut games: Vec<Seen> = Vec::new();
        // The desktop is the default profile's, which ends the list.
        let target = self.status.as_ref().and_then(|s| s.target.as_ref());
        if let Some(t) = target.filter(|t| !t.exe.is_empty()) {
            games.push(Seen {
                exe: t.exe.clone(),
                name: t.name.clone(),
                last: 0,
            });
        }
        let captured = games.first().map(|g| g.exe.clone());
        let (own, rest): (Vec<Seen>, Vec<Seen>) = profiles
            .map(|p| p.known())
            .unwrap_or_default()
            .into_iter()
            .partition(|g| laid(&g.exe));
        for game in own.into_iter().chain(rest) {
            // An ignored game is not offered, unless it is still being captured.
            if !games.iter().any(|g| g.exe.eq_ignore_ascii_case(&game.exe))
                && !self.ignored(&game.exe)
            {
                games.push(game);
            }
        }
        let typed = self.game_filter.trim().to_lowercase();
        if !typed.is_empty() {
            // A name anywhere; a program from its start, as its build's
            // suffixes ("-Win64-Shipping") would match almost anything.
            let holds = |text: &str| text.to_lowercase().contains(&typed);
            games.retain(|g| {
                holds(&g.name)
                    || holds(self.games.name(&g.name, &g.exe))
                    || g.exe.to_lowercase().starts_with(&typed)
            });
        }
        games.push(Seen::default());
        // 0: captured or laid out; 1: the rest; 2: the default.
        let group = |g: &Seen| {
            if g.exe.is_empty() {
                2
            } else if captured.as_deref() == Some(g.exe.as_str()) || laid(&g.exe) {
                0
            } else {
                1
            }
        };
        let lines = (1..games.len())
            .filter(|&i| group(&games[i]) != group(&games[i - 1]))
            .collect();
        Chooser { games, lines }
    }

    /// The edited game may have changed: take its profile, forget the other game's
    /// picture, and read this one's reference frame and images.
    pub(super) fn follow(&mut self) -> Vec<Cmd> {
        let exe = self.editing_exe();
        if self.profiles.is_some() && !self.studio.profile.exe.eq_ignore_ascii_case(&exe) {
            self.show_profile();
            // Not yet while the hand holds something of the one before.
            if self.studio.profile.exe.eq_ignore_ascii_case(&exe) {
                self.forget_picture();
                // A source's menu was for the one before.
                if self.tab == Tab::Studio {
                    self.context = None;
                }
                // And so were its popovers, and a menu in one.
                self.menu.take_if(|m| m.field.of_layout());
                self.popover.take_if(|p| *p != super::Popover::Games);
            }
        }
        // The game's place holds nothing once the desktop is not recorded there.
        if exe.is_empty() && self.game_frame.is_some() && !self.config.capture.desktop {
            self.forget_picture();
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

    /// The last live picture is not shown any more: the reference frame's place.
    fn forget_picture(&mut self) {
        self.game_frame = None;
        self.studio.game = GAME_FALLBACK;
        self.fit_reference();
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

    /// Text typed with the chooser open narrows it; `false` when the chooser is
    /// not what takes it.
    pub(super) fn game_typed(&mut self, text: &str) -> bool {
        if self.tab != Tab::Studio
            || self.popover != Some(super::Popover::Games)
            || self.context.is_some()
        {
            return false;
        }
        let room = FILTER_MAX.saturating_sub(self.game_filter.chars().count());
        // A space first narrows nothing, so it is not kept: the button keeps the
        // edited game's name until a letter comes.
        let start = self.game_filter.is_empty();
        let printable = text
            .chars()
            .filter(|c| !c.is_control())
            .skip_while(|c| start && c.is_whitespace())
            .take(room);
        self.game_filter.extend(printable);
        // Other games are where the keyboard was: Enter takes the first again.
        self.focus = None;
        true
    }

    /// The keys on the open chooser: Backspace takes back what was typed, and
    /// Enter edits the first game it leaves. Studio's own keys wait.
    pub(super) fn game_filter_key(&mut self, key: Key) -> Vec<Cmd> {
        match key {
            Key::Backspace => {
                self.game_filter.pop();
                Vec::new()
            }
            Key::Enter if !self.game_filter.trim().is_empty() => {
                let first = self
                    .chooser()
                    .games
                    .first()
                    .is_some_and(|g| !g.exe.is_empty());
                if first {
                    self.choose(0)
                } else {
                    vec![Cmd::Cue(cue::FAILED)]
                }
            }
            _ => Vec::new(),
        }
    }

    /// Takes `exe` off the chooser, here at once and in the service's profiles:
    /// forgotten, or hidden with its own profile kept, until it is captured
    /// again.
    pub(super) fn forget_game(&mut self, exe: &str) -> Vec<Cmd> {
        if let Some(p) = self.profiles.as_mut() {
            p.forget(exe);
        }
        let mut out = vec![
            Cmd::Ask(glint_core::ipc::Request::ForgetGame(exe.to_owned())),
            Cmd::Cue(cue::DELETE),
        ];
        out.extend(self.left_chooser(exe));
        out
    }

    /// `exe` left the chooser: Studio stops editing it, so no edit brings it
    /// back, and follows what it edits now.
    pub(super) fn left_chooser(&mut self, exe: &str) -> Vec<Cmd> {
        for edited in [&mut self.chosen, &mut self.stays] {
            edited.take_if(|e| e.eq_ignore_ascii_case(exe));
        }
        self.follow()
    }

    /// Edit the `index`th game of [`App::chooser`].
    fn choose(&mut self, index: usize) -> Vec<Cmd> {
        let Some(game) = self.chooser().games.into_iter().nth(index) else {
            return Vec::new();
        };
        self.popover = None;
        self.studio_scroll = 0.0;
        self.stays = None;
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
            // Tab goes on to the popover's other controls, keeping them.
            _ if mods.ctrl || key == Key::Tab => None,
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

    /// Another game's layout is about to take Studio over: what is typed in this one is
    /// kept in it.
    pub(super) fn keep_drafts(&mut self, now: Timestamp) -> Vec<Cmd> {
        if self
            .studio
            .profile
            .exe
            .eq_ignore_ascii_case(&self.editing_exe())
        {
            return Vec::new();
        }
        let mut out = self.commit_words(now);
        out.extend(self.commit_name(now));
        if self.typing.as_ref().is_some_and(|t| t.field.of_layout()) {
            out.extend(self.commit_typing(now));
        }
        out
    }

    /// `next` is the service's copy of the profile edited, or another: what is being
    /// typed is not in it yet, and goes on there. Words end where their text is not
    /// what shows any more: another scene was stepped to.
    pub(super) fn type_on(&mut self, next: &mut Profile) {
        let here = &self.studio.profile;
        let same = here.exe.eq_ignore_ascii_case(&next.exe);
        if let Some(draft) = self.scene_name.take() {
            let typed = here.scenes.iter().find(|s| s.id == draft.id);
            let scene = next.scenes.iter_mut().find(|s| s.id == draft.id);
            if let (true, Some(typed), Some(scene)) = (same, typed, scene) {
                scene.name.clone_from(&typed.name);
                self.scene_name = Some(draft);
            }
        }
        let shown = same && here.shown().map(|s| s.id) == next.shown().map(|s| s.id);
        if let Some(draft) = self.words.take() {
            let typed = here.sources().get(draft.index);
            let text = next.sources_mut().get_mut(draft.index);
            let text = text.filter(|s| s.kind == Kind::Text && s.text.words == draft.before);
            if let (true, Some(typed), Some(text)) = (shown, typed, text) {
                text.text.words.clone_from(&typed.text.words);
                self.words = Some(draft);
            }
        }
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

    /// `color`'s saturation and value on the picker's square: the saturation it was
    /// given there, else its own.
    pub(crate) fn shade_of(&self, color: &str) -> (f32, f32) {
        let (_, own, value) = glint_core::scene::hsv_of(color);
        let given = self.shade.as_ref().filter(|(c, _)| c == color);
        (given.map_or(own, |(_, saturation)| *saturation), value)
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
                let color = glint_core::scene::hex_of_hsv(f32::from(hue), saturation, value);
                self.shade = Some((color.clone(), saturation));
                color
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
            (Key::Enter | Key::Space, Some(focus)) if !focus.keyed_only() => {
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

    /// Keys while a popover is open: it keeps them, so nothing under it moves. Tab
    /// and the arrows walk its controls as the export panel's do, the arrows moving
    /// a slider or a color they are on; Enter and Space press; Escape closes it.
    /// What was being typed in it is kept as the keyboard leaves it.
    pub(super) fn popover_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let games = self.popover == Some(super::Popover::Games);
        // The open chooser is typed into: letters, spaces and what edits them.
        let filters = matches!(key, Key::Backspace | Key::Space)
            || key == Key::Enter && !matches!(self.focus, Some(Target::Choose(_)));
        if games && filters {
            return self.game_filter_key(key);
        }
        let mut out = Vec::new();
        match key {
            Key::Escape => self.popover = None,
            Key::Tab => {
                if self.words.is_some() {
                    self.focus = Some(Target::Words);
                    out.extend(self.commit_words(now));
                }
                if self.scene_name.is_some() {
                    self.focus = Some(Target::SceneName);
                    out.extend(self.commit_name(now));
                }
                self.tab_on(&layout.order, mods.shift);
            }
            Key::Left | Key::Right | Key::Up | Key::Down => {
                if let Some(cmds) = self.popover_step(key, now, tokens) {
                    return cmds;
                }
                let able: Vec<_> = layout
                    .order
                    .iter()
                    .filter(|(_, t)| {
                        self.focus.is_some_and(|f| t.same(f)) || crate::able::can(self, *t)
                    })
                    .copied()
                    .collect();
                let at = self
                    .focus
                    .and_then(|f| able.iter().position(|(_, t)| t.same(f)));
                if let Some(next) = super::editing::arrow_step(&able, at, key) {
                    self.focus = Some(able[next].1);
                }
            }
            Key::Enter | Key::Space => {
                if let Some(focus) = self.focus.filter(|f| !f.keyed_only()) {
                    return self.studio_press(focus, now, layout, tokens);
                }
            }
            _ => {}
        }
        out
    }

    /// An arrow on a popover's slider or color: a step along it, written. `None`
    /// on anything else.
    fn popover_step(&mut self, key: Key, now: Timestamp, tokens: &Tokens) -> Option<Vec<Cmd>> {
        let up = matches!(key, Key::Right | Key::Up);
        let by = if up { FRACTION_STEP } else { -FRACTION_STEP } as f32;
        match self.focus? {
            Target::Balance(_) => {
                let (_, source, strip) = self.selected_strip()?;
                // From one side to the other: twice a fraction's way.
                let to = (strip.balance + 2.0 * by).clamp(-1.0, 1.0);
                let mut out = self.mixer_target(Target::Balance(to), now, tokens)?;
                out.extend(self.write_strip(&source, now));
                Some(out)
            }
            Target::Hue(_) => {
                let Some(super::Popover::Color { hue }) = self.popover else {
                    return None;
                };
                let to = (f32::from(hue) + 360.0 * by).clamp(0.0, 360.0);
                self.studio_target(Target::Hue(to), now, tokens)
            }
            Target::Shade(..) => {
                let source = self.studio.profile.sources().get(self.studio.selected?)?;
                let (saturation, value) = self.shade_of(&source.color);
                let (dx, dy) = match key {
                    Key::Left | Key::Right => (by, 0.0),
                    _ => (0.0, by),
                };
                let at = Target::Shade(
                    (saturation + dx).clamp(0.0, 1.0),
                    (value + dy).clamp(0.0, 1.0),
                );
                self.studio_target(at, now, tokens)
            }
            _ => None,
        }
    }

    /// The keyboard follows what a key opened or closed: into a popover, onto its
    /// first control, and out of it, back to what it was opened from. The chooser
    /// and a popover typed in at once keep it to the typing.
    pub(super) fn follow_popover(
        &mut self,
        was: Option<&super::Popover>,
        layout: &Layout,
        tokens: &Tokens,
    ) {
        let kind = |p: Option<&super::Popover>| p.map(std::mem::discriminant);
        if kind(was) == kind(self.popover.as_ref()) {
            return;
        }
        let Some(open) = &self.popover else {
            self.focus = self.opened_from.take();
            // A number typed in it is typed nowhere any more.
            self.typing.take_if(|t| t.field.of_layout());
            return;
        };
        if was.is_none() {
            self.opened_from = self.focus;
        }
        let typed =
            *open == super::Popover::Games || self.words.is_some() || self.scene_name.is_some();
        self.focus = None;
        if !typed {
            let order = Layout::new(self, layout.size, tokens).order;
            self.tab_on(&order, false);
        }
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
            // Several displays to choose from: their list, as for windows.
            Target::Add(Kind::Display) if self.studio.addable_displays().len() > 1 => {
                self.popover = Some(super::Popover::Displays);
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
                self.shade = None;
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
                self.shade = Some((color.clone(), saturation));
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
            Target::Captures => {
                self.popover = Some(super::Popover::Captures);
                vec![Cmd::Cue(cue::SELECT)]
            }
            Target::Capture(i) => {
                self.popover = None;
                let captures = self.studio.captures(&self.config.webcam);
                let Some(chosen) = captures.into_iter().nth(i).filter(|c| !c.on) else {
                    return Some(Vec::new());
                };
                if self.studio.selected_kind() != Some(Kind::Webcam) {
                    let edit = self.studio.capture(chosen.target.unwrap_or_default());
                    let mut out = self.send_profile(edit, now);
                    out.push(Cmd::Cue(cue::SELECT));
                    return Some(out);
                }
                // The camera is the machine's, one for every game: its choice turns it
                // on, and off keeps which it was.
                let webcam = &mut self.config.webcam;
                webcam.enabled = chosen.target.is_some();
                if let Some(name) = chosen.target {
                    webcam.device = name;
                }
                let section = crate::settings::Section::Webcam(webcam.clone());
                vec![Cmd::SetSection(Box::new(section)), Cmd::Cue(cue::SELECT)]
            }
            Target::SeparateFile => {
                let webcam = &mut self.config.webcam;
                webcam.separate = !webcam.separate;
                let section = crate::settings::Section::Webcam(webcam.clone());
                vec![Cmd::SetSection(Box::new(section)), Cmd::Cue(cue::SELECT)]
            }
            Target::AddDisplay(i) => {
                self.popover = None;
                let Some(target) = self.studio.addable_displays().get(i).cloned() else {
                    return Some(Vec::new());
                };
                let edit = self.studio.add(Source::display(target));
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
                    Kind::Display => self
                        .studio
                        .addable_displays()
                        .into_iter()
                        .next()
                        .map(Source::display),
                    _ if self.studio.has(kind) => None,
                    Kind::Game => Some(Source::game()),
                    _ => Some(Source::webcam()),
                };
                let Some(source) = source else {
                    return Some(Vec::new());
                };
                // A camera is off until one is chosen, so which is asked at once.
                let which = !self.config.webcam.enabled && !self.studio.devices.is_empty();
                if source.kind == Kind::Webcam && which {
                    self.popover = Some(super::Popover::Captures);
                }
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
