//! Design tokens (`design/tokens.toml`): every color, blur, radius, spring, duration,
//! easing, stagger, glint and sound parameter: no magic numbers in the UI.
//!
//! Release builds use the embedded copy ([`Tokens::builtin`]). Debug tools watch the
//! file with [`TokenWatcher`] and swap in valid edits live.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use crate::clock::Timestamp;
use crate::config::ThemeName;

/// The tokens file shipped in this build.
const BUILTIN: &str = include_str!("../../../design/tokens.toml");

/// All design tokens. Field names mirror the TOML sections.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tokens {
    /// Tempo and key.
    pub rhythm: Rhythm,
    /// Motion tiers.
    pub tiers: Tiers,
    /// Named springs.
    pub springs: Springs,
    /// Named easing curves.
    pub easing: Easings,
    /// List stagger.
    pub stagger: Stagger,
    /// Parameters of named motions.
    pub motion: Motions,
    /// Base palettes.
    pub color: Colors,
    /// The accent.
    pub accent: Accent,
    /// The themes' colors: those of the file, and the ones above under their own name.
    pub themes: BTreeMap<ThemeName, Themed>,
    /// Glass material.
    pub glass: Glass,
    /// The sky's lights and their drift.
    pub sky: Sky,
    /// The Island: Glint's navigation.
    pub island: Island,
    /// Studio's stage.
    pub studio: StudioStage,
    /// Every slider's handle and the mixer's fader.
    pub slider: SliderLook,
    /// Tooltips on icon-only controls.
    pub tooltip: Tooltip,
    /// The tray's menu.
    pub tray: Tray,
    /// The welcome's stage.
    pub tour: TourStage,
    /// The overlay's light over a game.
    pub overlay: OverlayLight,
    /// Corner shapes.
    pub shape: Shape,
    /// Type sizes.
    #[serde(rename = "type")]
    pub type_: Type,
    /// Spacing grid.
    pub space: Space,
    /// Fixed sizes of the app's layout.
    pub layout: Layout,
    /// Strengths and proportions of the app's states.
    pub look: Look,
    /// Sound cues.
    pub sfx: Sfx,
}

/// Type sizes, px (the face is Inter, embedded in glint-ui).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Type {
    /// Small numbers and units.
    pub label: f64,
    /// Names and numbers.
    pub body: f64,
    /// A game's name over its profile.
    pub title: f64,
    /// A page's name over it, and a game's over its clips.
    pub heading: f64,
    /// Line height, times the size.
    pub line: f64,
}

/// Strengths and proportions of the app's states.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    /// Behind a clip full screen.
    pub theatre: Color,
    /// A control that cannot act now, 0 to 1.
    pub disabled: f64,
    /// A hidden source in Studio, 0 to 1.
    pub hidden: f64,
    /// A fill deepened (a badge, a meter's thin track), times `fill_alpha`; a wash
    /// under the hand is the fill itself.
    pub hover: f64,
    /// The background's strength behind a glyph that sits on a picture (the camera's
    /// place while it is off), 0 to 1, so the glyph reads on any frame.
    pub scrim: f64,
    /// The background over the window under the card that offers a newer Glint.
    pub offer_dim: f64,
    /// The buffer ring's empty track, 0 to 1.
    pub ring_rest: f64,
    /// A chosen control's accent tint, 0 to 1.
    pub chosen: f64,
    /// Its accent hairline, 0 to 1.
    pub chosen_edge: f64,
    /// A card under the hand or the keyboard: its accent edge, 0 to 1.
    pub lit_edge: f64,
    /// And the lavender just outside it, 0 to 1.
    pub lit_halo: f64,
    /// Studio's selection (its line, handles and turn stem) sits on a line of the
    /// accent's own ink (`on_accent`) this strong, so it reads on any picture,
    /// 0 to 1.
    pub keyline: f64,
    /// Strength of the ring around a color's swatch.
    pub swatch_rim: f64,
    /// A new mask's corner, fraction of the shorter side.
    pub mask_radius: f64,
    /// What a crop leaves out is washed this far toward the background, 0 to 1.
    pub crop_dim: f64,
    /// The line of its own ink the clip's title rests on, 0 to 1.
    pub rename_line: f64,
    /// A piece carried along the timeline, 0 to 1.
    pub lifted: f64,
    /// The level, dBFS, at the bottom of the editor's decibel-scaled waveform
    /// lanes; full scale fills a lane.
    pub wave_floor_db: f64,
    /// The time ruler's labelled ticks, secondary ink at this strength, 0 to 1.
    pub tick: f64,
    /// Its finer ticks between them, 0 to 1: fainter than the labelled ones.
    pub tick_fine: f64,
    /// Where a mixer strip's axis starts, dBFS: the far left is silence.
    pub meter_floor_db: f64,
    /// Where it ends, dB: the fader's most gain.
    pub meter_top_db: f64,
    /// A fader dragged this close to 0 dB lands on it, dB.
    pub unity_snap_db: f64,
    /// A meter's peaks, past its loudness (RMS), this strong, 0 to 1.
    pub meter_peak: f64,
    /// Frames per second the meters are drawn at while nothing else moves.
    pub meter_fps: f64,
}

/// The spacing grid, px.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Space {
    /// Extra small.
    pub xs: f64,
    /// Small.
    pub sm: f64,
    /// Medium.
    pub md: f64,
    /// Large.
    pub lg: f64,
    /// Extra large.
    pub xl: f64,
}

/// Fixed sizes of the app's layout, px.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// Smallest window, width and height.
    pub window_min: [f64; 2],
    /// The window as it first opens, width and height, where there is room.
    pub window_open: [f64; 2],
    /// Tab bar height.
    pub tab_bar: f64,
    /// Side panel width.
    pub side_panel: f64,
    /// List row and control height.
    pub row: f64,
    /// Icon size.
    pub icon: f64,
    /// Focus ring width.
    pub focus: f64,
    /// A control's edge, px.
    pub hairline: f64,
    /// Snapping distance, screen px (Studio's canvas, the timeline).
    pub snap: f64,
    /// How far a card held moves before its clip is dragged out, px.
    pub drag: f64,
    /// Studio keyboard nudge, frame px; with Shift, `nudge_fast`.
    pub nudge: f64,
    /// Studio keyboard nudge with Shift, frame px.
    pub nudge_fast: f64,
    /// Resize handle size, screen px.
    pub handle: f64,
    /// The screen width the System tab's overlay preview stands for when the
    /// service names no display, px at 100 %.
    pub preview_screen: f64,
    /// That canvas at its tallest, a share of the page's view: it stays at the
    /// page's head while the settings scroll under it.
    pub preview_share: f64,
    /// The same of a clip under review, px.
    pub card_review: f64,
    /// A clip card's narrowest in the library, px; cards are 16:9 and widen to
    /// fill each row.
    pub card: f64,
    /// A game's icon beside its name over its clips, px.
    pub game_icon: f64,
    /// A scrolled list's soft top edge: what passes under the toolbar fades out
    /// over this depth, px.
    pub edge: f64,
    /// The timeline's filmstrip lane height, px.
    pub film: f64,
    /// A waveform lane's height, px; one per audio track.
    pub lane: f64,
    /// The timeline's lane heads (a track's glyph, name, mute, solo and volume),
    /// and the open clip's title above them, px.
    pub lane_head: f64,
    /// A waveform lane's height where the window has room for it, px: lanes grow
    /// from `lane` toward it while the timeline keeps within `timeline_share` of
    /// the page's height.
    pub lane_room: f64,
    /// The most of the page's height the timeline takes for its lanes to grow, 0
    /// to 1: the picture stays the larger part.
    pub timeline_share: f64,
    /// The time ruler over the timeline's lanes, px.
    pub ruler: f64,
    /// The least room between two of the ruler's times, px.
    pub ruler_label: f64,
    /// The least room between its finer ticks, px.
    pub ruler_tick: f64,
    /// A selected piece's trim handle at each of its edges, px wide;
    /// the hand takes it within `handle` of the edge.
    pub trim: f64,
    /// A place's width in the Island: its icon and its one-word name, px.
    pub dock_tab: f64,
    /// The docks' height under Studio's canvas in the Docks arrangement, px.
    pub docks: f64,
    /// The rail's width in the Rail arrangement, px.
    pub rail: f64,
    /// The buffer ring's stroke in the navigation, px.
    pub nav_ring: f64,
    /// System's list of settings pages, px.
    pub sidebar: f64,
    /// A settings page's widest, px.
    pub page: f64,
    /// A setting's row height, px.
    pub setting: f64,
    /// A setting's control column at its widest, px.
    pub control: f64,
    /// A switch's track, width and height, px.
    pub switch: [f64; 2],
    /// One side's bar in a mixer strip's meter, px.
    pub meter: f64,
    /// A mixer strip's track button, px.
    pub chip: f64,
    /// A card's buttons under the hand: each its own bead of glass, this wide and
    /// tall, px.
    pub bead: f64,
    /// The glyph on a bead, px.
    pub bead_icon: f64,
    /// A glyph that says a fact beside a caption's words (a clip's tracks), px.
    pub fact_icon: f64,
    /// Glint's mark on a card with no picture to show, px.
    pub mark: f64,
    /// The least a control takes the pointer across, either way, px: one drawn
    /// smaller reaches this far about its middle where no other control is drawn.
    pub hit: f64,
    /// Minimize and close, each this wide, flush in the window's top right and as
    /// tall as their bar, like Windows' own caption buttons, px.
    pub window_button: f64,
    /// A panel's distance from the window's edges, px: every panel keeps it, so
    /// none crowds the frame.
    pub gutter: f64,
    /// A panel's padding, px: its content keeps this far in from its edge, clear
    /// of its rounded corners.
    pub inset: f64,
    /// A right-click menu's width, px: a glyph, a one-word name and a check.
    pub menu: f64,
    /// The export panel's width, px.
    pub export_panel: f64,
    /// A destination's tile in it, px.
    pub export_tile: f64,
    /// The export page's settings' names, at the head of their rows, px.
    pub export_names: f64,
    /// The export page's panel, px.
    pub export_settings: f64,
    /// The head row's export button's width, px.
    pub export_button: f64,
    /// A welcome step's buttons' width, px.
    pub step_button: f64,
    /// The width of the button that skips the questions.
    pub skip_button: f64,
}

/// Why tokens were rejected.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    /// Not valid TOML, or a key is unknown or has the wrong type.
    #[error("tokens: {0}")]
    Parse(String),
    /// Parsed, but breaks a design rule.
    #[error("tokens break {} rule(s):\n  {}", .0.len(), .0.join("\n  "))]
    Invalid(Vec<String>),
    /// The file could not be read.
    #[error("tokens: cannot read {path}: {source}")]
    Read {
        /// The file.
        path: String,
        /// The cause.
        source: std::io::Error,
    },
}

impl Tokens {
    /// The tokens embedded in this build. A test keeps them valid. They are parsed
    /// once; each call clones that copy, a fraction of the parse's cost.
    pub fn builtin() -> Self {
        static PARSED: std::sync::LazyLock<Tokens> = std::sync::LazyLock::new(|| {
            Tokens::parse(BUILTIN).expect("design/tokens.toml is valid")
        });
        PARSED.clone()
    }

    /// The embedded tokens in `look`'s theme.
    pub fn of(look: &crate::config::Look) -> Self {
        let mut tokens = Self::builtin();
        tokens.wear(&tokens.themed(look.theme));
        tokens
    }

    /// Path of the source file in this checkout, for hot reload in development.
    pub fn source_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/tokens.toml")
    }

    /// Parses and validates tokens.
    pub fn parse(text: &str) -> Result<Self, TokenError> {
        let mut tokens: Tokens =
            toml::from_str(text).map_err(|error| TokenError::Parse(error.to_string()))?;
        tokens.themes.insert(ThemeName::default(), tokens.worn());
        let problems = tokens.problems();
        if problems.is_empty() {
            Ok(tokens)
        } else {
            Err(TokenError::Invalid(problems))
        }
    }

    /// Reads, parses and validates a tokens file.
    pub fn load(path: &Path) -> Result<Self, TokenError> {
        // edge: dev hot reload reads the file
        let text = std::fs::read_to_string(path).map_err(|source| TokenError::Read {
            path: path.display().to_string(),
            source,
        })?;
        Self::parse(&text)
    }

    /// Length of `beats` at the current tempo.
    pub fn beats(&self, beats: f64) -> Duration {
        Duration::from_secs_f64((beats * self.rhythm.seconds_per_beat()).max(0.0))
    }

    /// The parameters of a named spring, scaled to the current tempo.
    pub fn spring(&self, name: SpringName) -> SpringParams {
        let base = match name {
            SpringName::Snappy => self.springs.snappy,
            SpringName::Brisk => self.springs.brisk,
            SpringName::Smooth => self.springs.smooth,
            SpringName::Firm => self.springs.firm,
            SpringName::Gentle => self.springs.gentle,
        };
        base.at_tempo(self.rhythm.bpm / self.rhythm.reference_bpm)
    }

    /// The named easing curve.
    pub fn ease(&self, name: EasingName) -> CubicBezier {
        match name {
            EasingName::Standard => self.easing.standard,
            EasingName::Exit => self.easing.exit,
            EasingName::EaseOut => self.easing.ease_out,
            EasingName::Linear => self.easing.linear,
            EasingName::InOut => self.easing.in_out,
            EasingName::Even => self.easing.even,
            EasingName::Stroke => self.easing.stroke,
            EasingName::Gather => self.easing.gather,
        }
    }

    /// The accent color for `theme`.
    pub fn accent(&self, theme: Theme) -> Color {
        theme.pick(self.accent.dark, self.accent.light)
    }

    /// The colors of the theme `name`.
    pub fn themed(&self, name: ThemeName) -> Themed {
        self.themes
            .get(&name)
            .copied()
            .unwrap_or_else(|| self.worn())
    }

    /// The colors a theme sets, as they are now.
    pub fn worn(&self) -> Themed {
        let shade = |theme| {
            let p = self.palette(theme);
            Shade {
                bg: p.bg,
                sky: p.sky,
                lights: p.lights,
                glow: p.glow,
                ground: p.ground,
                halo: p.halo,
                glacier: p.glacier,
                accent: self.accent(theme),
                tint: self.glass_theme(theme).tint,
                cool: self.island_theme(theme).cool,
            }
        };
        Themed {
            dark: shade(Theme::Dark),
            light: shade(Theme::Light),
        }
    }

    /// Takes on `colors`: everything drawn from these tokens is in them from now on.
    pub fn wear(&mut self, colors: &Themed) {
        for (p, s) in [
            (&mut self.color.dark, &colors.dark),
            (&mut self.color.light, &colors.light),
        ] {
            (p.bg, p.sky, p.lights) = (s.bg, s.sky, s.lights);
            (p.glow, p.ground, p.halo, p.glacier) = (s.glow, s.ground, s.halo, s.glacier);
        }
        self.accent = Accent {
            dark: colors.dark.accent,
            light: colors.light.accent,
        };
        (self.glass.dark.tint, self.glass.light.tint) = (colors.dark.tint, colors.light.tint);
        (self.island.dark.cool, self.island.light.cool) = (colors.dark.cool, colors.light.cool);
    }

    /// The base palette for `theme`.
    pub fn palette(&self, theme: Theme) -> &Palette {
        theme.pick(&self.color.dark, &self.color.light)
    }

    /// The Island's width idle and open, px: the glint and the ring at its ends,
    /// with one place between them idle and three open, each a `layout.dock_tab`.
    pub fn island_widths(&self) -> (f64, f64) {
        let (t, s) = (&self.layout, &self.space);
        let inset = (self.island.height - t.row) / 2.0;
        let ends = 2.0 * inset + 2.0 * t.row;
        (ends + t.dock_tab + s.xs, ends + 3.0 * (t.dock_tab + s.xs))
    }

    /// The Island's rim lights for `theme`.
    pub fn island_theme(&self, theme: Theme) -> &IslandTheme {
        theme.pick(&self.island.dark, &self.island.light)
    }

    /// The glass colors for `theme`.
    pub fn glass_theme(&self, theme: Theme) -> &GlassTheme {
        theme.pick(&self.glass.dark, &self.glass.light)
    }

    /// Every broken design rule, as readable sentences. Empty when the tokens are valid.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut check = |ok: bool, message: String| {
            if !ok {
                out.push(message);
            }
        };

        self.tempo_problems(&mut check);
        self.motion_problems(&mut check);
        self.stage_problems(&mut check);
        self.mixer_problems(&mut check);
        self.glass_problems(&mut check);
        let glide = self.motion.look.glide_beats;
        check(
            glide > 0.0 && glide <= self.tiers.common.max_beats,
            "motion.look.glide_beats: 0 to the common tier's max".into(),
        );
        for name in ThemeName::ALL {
            check(
                self.themes.contains_key(&name),
                format!("themes.{} is missing", name.as_str()),
            );
            let mut tokens = self.clone();
            tokens.wear(&self.themed(name));
            tokens.contrast_problems(name, &mut check);
        }
        self.intro_problems(&mut check);
        self.light_problems(&mut check);
        self.tour_problems(&mut check);
        self.sound_problems(&mut check);
        out
    }

    /// The rhythm, the tiers, the springs that belong to them, the easings and the stagger.
    fn tempo_problems(&self, check: &mut impl FnMut(bool, String)) {
        let r = &self.rhythm;
        check(
            (40.0..=240.0).contains(&r.bpm),
            format!("rhythm.bpm {} must be 40 to 240", r.bpm),
        );
        check(
            r.reference_bpm > 0.0,
            "rhythm.reference_bpm must be positive".into(),
        );

        for (name, tier) in self.tiers.all() {
            check(
                tier.min_beats >= 0.0 && tier.min_beats <= tier.max_beats,
                format!("tiers.{name}: need 0 <= min_beats <= max_beats"),
            );
            check(
                (0.0..1.0).contains(&tier.overshoot),
                format!("tiers.{name}.overshoot must be 0 to 1"),
            );
        }

        // Each spring belongs to one tier: its overshoot and settle time must fit it.
        for (spring, tier_name, tier) in [
            (SpringName::Snappy, "constant", self.tiers.constant),
            (SpringName::Brisk, "common", self.tiers.common),
            (SpringName::Smooth, "common", self.tiers.common),
            (SpringName::Firm, "common", self.tiers.common),
            (SpringName::Gentle, "rare", self.tiers.rare),
        ] {
            let params = self.spring(spring);
            let label = spring.as_str();
            if !params.is_valid() {
                check(
                    false,
                    format!("springs.{label}: stiffness, damping and mass must be positive"),
                );
                continue;
            }
            check(
                params.overshoot() <= tier.overshoot + 1e-9,
                format!(
                    "springs.{label} overshoots {:.1}%, over the {tier_name} cap of {:.1}%",
                    params.overshoot() * 100.0,
                    tier.overshoot * 100.0
                ),
            );
            let settle_beats = params.settle_secs() / r.seconds_per_beat();
            check(
                settle_beats <= tier.max_beats + 1e-9,
                format!(
                    "springs.{label} settles in {settle_beats:.3} beats, over the {tier_name} max of {}",
                    tier.max_beats
                ),
            );
        }

        for (name, curve) in self.easing.all() {
            check(
                (0.0..=1.0).contains(&curve.0[0]) && (0.0..=1.0).contains(&curve.0[2]),
                format!("easing.{name}: x control points must be 0 to 1"),
            );
        }

        let s = &self.stagger;
        check(
            s.item_beats >= 0.0 && s.cap_beats >= 0.0,
            "stagger values must be >= 0".into(),
        );
    }

    /// Convergence and the orbit: the press seen at once, every part of
    /// it common, and the older a clip, the smaller and fainter.
    fn signature_problems(&self, check: &mut impl FnMut(bool, String)) {
        let m = &self.motion;
        let common = self.tiers.common;
        let within = |beats: f64, tier: Tier| beats > 0.0 && beats <= tier.max_beats + 1e-9;
        let c = &m.convergence;
        check(
            self.beats(c.travel_beats) <= Duration::from_millis(100)
                && within(c.travel_beats + c.stagger_beats + c.form_beats, common)
                && within(c.materialize_beats, common)
                && within(c.dissipate_beats, common),
            "motion.convergence: a streak seen within 100 ms; its parts common".into(),
        );
        check(
            c.travel_easing != EasingName::Linear && (0.0..1.0).contains(&c.from_scale),
            "motion.convergence: streaks travel, so not linear; from_scale 0 to 1".into(),
        );
        let o = &m.orbit;
        check(
            o.scale
                .iter()
                .chain(&o.opacity)
                .chain(&o.saturation)
                .all(|v| (0.0..=1.0).contains(v))
                && o.scale[1] <= o.scale[0]
                && o.opacity[1] <= o.opacity[0],
            "motion.orbit: the older a clip, the smaller and fainter, each 0 to 1".into(),
        );
    }

    /// What is wrong with a clip's opening.
    fn opening_problems(&self, check: &mut impl FnMut(bool, String)) {
        let common = &self.tiers.common;
        let ctp = &self.motion.card_to_player;
        check(
            self.motion.theatre.idle_beats >= 2.0,
            "motion.theatre.idle_beats: a second or more, so the controls can be reached".into(),
        );
        check(
            (common.min_beats..=common.max_beats).contains(&ctp.picture_beats)
                && ctp.turn_beats > 0.0,
            "motion.card_to_player: picture_beats must fit the common tier, turn_beats positive"
                .into(),
        );
        check(
            (common.min_beats..=common.max_beats).contains(&ctp.close_beats)
                && ctp.chrome_beats > 0.0
                && ctp.chrome_beats <= ctp.close_beats
                && (0.0..=1.0).contains(&ctp.close_fade)
                && ctp.chrome_shift >= 0.0,
            "motion.card_to_player: close_beats must fit the common tier, the controls leave within it"
                .into(),
        );
        check(
            ctp.ring_beats > 0.0 && ctp.wait_beats >= ctp.ring_beats + 2.0 * ctp.picture_beats,
            "motion.card_to_player.wait_beats must leave the ring room to come and go".into(),
        );
    }

    /// The named motions' lengths, easings and springs against their tiers.
    fn motion_problems(&self, check: &mut impl FnMut(bool, String)) {
        let (constant, common, rare) = (self.tiers.constant, self.tiers.common, self.tiers.rare);
        let m = &self.motion;
        let within = |beats: f64, tier: Tier| beats > 0.0 && beats <= tier.max_beats + 1e-9;
        check(
            within(m.glint_pass.beats, rare),
            "motion.glint_pass.beats must fit the rare tier".into(),
        );
        check(
            within(m.glint_pass.shortest_beats, constant),
            "motion.glint_pass.shortest_beats must fit the constant tier".into(),
        );
        check(
            within(m.glint_pass.reduced_beats, common),
            "motion.glint_pass.reduced_beats must fit the common tier".into(),
        );
        check(
            m.glint_pass.easing != EasingName::Linear,
            "motion.glint_pass travels, so it cannot ease linearly".into(),
        );
        check(
            (0.0..=1.0).contains(&m.glint_pass.selection_width)
                && (0.0..=1.0).contains(&m.glint_pass.reduced_intensity),
            "motion.glint_pass: selection_width and reduced_intensity 0 to 1".into(),
        );
        check(
            within(m.catch.ack_beats, constant),
            "motion.catch.ack_beats must fit the constant tier (acknowledge fast)".into(),
        );
        check(
            m.catch.ring_easing != EasingName::Linear,
            "motion.catch.ring_easing travels, so it cannot be linear".into(),
        );
        check(
            within(m.catch.catch_beats, rare) && within(m.catch.open_beats, common),
            "motion.catch.catch_beats must fit the rare tier, open_beats the common".into(),
        );
        check(
            within(m.catch.exit_beats, common),
            "motion.catch.exit_beats must fit the common tier".into(),
        );
        self.signature_problems(check);
        check(
            self.beats(m.catch.ack_beats) <= Duration::from_millis(100),
            "motion.catch.ack_beats must be under 100 ms".into(),
        );
        check(
            within(m.card_to_player.keyboard_beats, constant),
            "motion.card_to_player.keyboard_beats must fit the constant tier".into(),
        );
        self.opening_problems(check);
        check(
            within(m.reduced.fade_beats, common),
            "motion.reduced.fade_beats must fit the common tier".into(),
        );
        check(
            m.export.settle_spring == SpringName::Gentle,
            "motion.export.settle_spring must be the rare tier's spring (gentle)".into(),
        );
        check(
            (1.0..=1.5).contains(&m.export.pulse_scale),
            "motion.export.pulse_scale must be 1 to 1.5".into(),
        );
        check(
            (0.5..=1.0).contains(&m.library.lens_from),
            "motion.library.lens_from must be 0.5 to 1".into(),
        );
        check(
            (1.0..=1.5).contains(&m.library.lift_light),
            "motion.library.lift_light must be 1 to 1.5".into(),
        );
        // 140 to 180 ms at the default 120 bpm.
        check(
            (0.28..=0.36).contains(&m.library.arrange_beats),
            "motion.library.arrange_beats must be 0.28 to 0.36".into(),
        );
        check(
            (0.9..=1.0).contains(&m.library.arrange_from),
            "motion.library.arrange_from must be 0.9 to 1 (a subtle scale)".into(),
        );
        check(
            (0.5..=1.0).contains(&m.library.collapse_to),
            "motion.library.collapse_to must be 0.5 to 1".into(),
        );
        check(
            (0.5..=1.0).contains(&m.library.arrival_from),
            "motion.library.arrival_from must be 0.5 to 1".into(),
        );
        check(
            within(m.export.ember_beats, rare),
            "motion.export.ember_beats must fit the rare tier".into(),
        );
        check(
            (0.0..1.0).contains(&m.export.ember_flare)
                && (0.0..=1.0).contains(&m.export.ember_rest),
            "motion.export.ember_flare must be 0 to under 1, ember_rest 0 to 1".into(),
        );
        check(
            m.sources.spring == SpringName::Smooth,
            "motion.sources.spring must be the common tier's spring (smooth)".into(),
        );
    }

    /// Studio's stage, the app's looks and the mixer's axis and meters.
    fn stage_problems(&self, check: &mut impl FnMut(bool, String)) {
        check(
            self.studio.stage > 0.0 && self.studio.stage <= 1.0,
            "studio.stage must be over 0 and at most 1".into(),
        );
        check(
            self.studio.handle >= 2.0 * self.layout.row,
            "studio.handle must hold the glyph's row and a meter as long".into(),
        );
        check(
            (0.25..=1.0).contains(&self.tray.flyout_beats),
            "tray.flyout_beats must be 0.25 to 1 beat: long enough to cross toward the flyout, short enough to feel at hand".into(),
        );
        check(
            (240.0..=400.0).contains(&self.tooltip.wrap),
            "tooltip.wrap must be 240 to 400 px: two lines hold a setting's sentence".into(),
        );
        check(
            (0.25..=0.75).contains(&self.layout.preview_share),
            "layout.preview_share must be 0.25 to 0.75 of the page's view".into(),
        );
        check(
            (24.0..=28.0).contains(&self.layout.game_icon),
            "layout.game_icon must be 24 to 28 px".into(),
        );
        // A fact's glyph reads at least as large as the smallest words, and no
        // larger than a control's glyph.
        check(
            (self.type_.label..=self.layout.icon).contains(&self.layout.fact_icon),
            "layout.fact_icon must be type.label to layout.icon".into(),
        );
        // A card's mark: larger than a control's glyph, so it is taken for no
        // control, and no taller than a row, so it stays quiet.
        check(
            (self.layout.icon..=self.layout.row).contains(&self.layout.mark),
            "layout.mark must be layout.icon to layout.row".into(),
        );
        // At least WCAG's target size (2.5.8, 24 px), at most a control's row.
        check(
            (24.0..=self.layout.row).contains(&self.layout.hit),
            "layout.hit must be 24 px to layout.row".into(),
        );
        check(
            self.studio.turn_reach >= self.layout.handle,
            "studio.turn_reach must keep the turn handle clear of the corners' handles".into(),
        );
        check(
            self.studio.turn_step > 0.0
                && 360.0 % self.studio.turn_step == 0.0
                && self.studio.turn_snap >= 0.0
                && self.studio.turn_snap < self.studio.turn_step / 2.0,
            "studio.turn_step must divide a whole turn, and turn_snap be under half of it".into(),
        );
        check(
            (0.0..=1.0).contains(&self.look.crop_dim),
            "look.crop_dim must be 0 to 1".into(),
        );
        check(
            (0.0..=1.0).contains(&self.look.scrim),
            "look.scrim must be 0 to 1".into(),
        );
        check(
            (0.0..=1.0).contains(&self.look.lit_edge)
                && (0.0..=1.0).contains(&self.look.lit_halo)
                && (0.0..=1.0).contains(&self.look.keyline)
                && (0.0..=1.0).contains(&self.look.swatch_rim),
            "look.lit_edge, look.lit_halo, look.keyline and look.swatch_rim must be 0 to 1".into(),
        );
        check(
            (-96.0..=-12.0).contains(&self.look.wave_floor_db),
            "look.wave_floor_db must be -96 to -12 dBFS".into(),
        );
        // The timeline: lanes only grow, the picture keeps
        // the larger part, a time fits the ruler, and a trim handle lies within
        // the hand's reach of its edge.
        let t = &self.layout;
        check(
            t.lane_room >= t.lane && t.timeline_share > 0.0 && t.timeline_share <= 0.5,
            "layout.lane_room must be at least layout.lane, timeline_share over 0 and at most 0.5"
                .into(),
        );
        check(
            t.ruler >= self.type_.label && t.ruler_tick > 0.0 && t.ruler_label > t.ruler_tick,
            "layout.ruler must hold a label, ruler_tick be positive and under ruler_label".into(),
        );
        check(
            t.trim > 0.0 && t.trim <= t.handle,
            "layout.trim must be positive and at most layout.handle".into(),
        );
        check(
            self.look.tick <= 1.0
                && self.look.tick_fine > 0.0
                && self.look.tick_fine < self.look.tick,
            "look.tick must be at most 1, look.tick_fine over 0 and under it".into(),
        );
    }

    /// The mixer: its axis holds full scale inside it, and the fader's gain
    /// (mixer::GAIN_MAX is +12 dB) at its end.
    fn mixer_problems(&self, check: &mut impl FnMut(bool, String)) {
        let l = &self.look;
        check(
            (-96.0..=-24.0).contains(&l.meter_floor_db) && (0.0..=12.0).contains(&l.meter_top_db),
            "look.meter_floor_db must be -96 to -24 dBFS, look.meter_top_db 0 to 12 dB".into(),
        );
        check(
            (30.0..=120.0).contains(&l.meter_fps),
            "look.meter_fps must be 30 to 120".into(),
        );
        check(
            (0.0..=1.0).contains(&l.unity_snap_db),
            "look.unity_snap_db must be 0 to 1 dB".into(),
        );
        let m = &self.motion.meter;
        check(
            m.fall_db_per_beat > 0.0 && (0.0..=8.0).contains(&m.hold_beats),
            "motion.meter.fall_db_per_beat must be positive, hold_beats 0 to 8".into(),
        );
    }

    /// The glass, the sliders and the hand's motions.
    fn glass_problems(&self, check: &mut impl FnMut(bool, String)) {
        let gp = &self.glass.pointer;
        check(
            gp.radius > 0.0
                && gp.width >= 0.0
                && gp.fade_beats >= 0.0
                && gp.fade_beats <= self.tiers.constant.max_beats,
            "glass.pointer: radius positive, width 0 or more, fade within the constant tier".into(),
        );
        for (name, t) in [("dark", &self.glass.dark), ("light", &self.glass.light)] {
            check(
                [t.behind, t.pointer, t.pointer_tint, t.bloom, t.contact]
                    .iter()
                    .all(|share| (0.0..=1.0).contains(share))
                    && (0.0..=0.2).contains(&t.pointer_glow),
                format!(
                    "glass.{name}: behind, pointer, pointer_tint, bloom and contact 0 to 1, pointer_glow 0 to 0.2"
                ),
            );
        }
        let gc = &self.glass.contact;
        check(
            gc.blur > 0.0 && gc.offset_y.abs() <= gc.blur && gc.offset_y.abs() + gc.blur <= self.glass.shadow.offset_y.abs() + self.glass.shadow.blur,
            "glass.contact: blur positive, offset within it, reaching no further than the far shadow".into(),
        );
        let gb = &self.glass.bloom;
        check(
            gb.reach > 0.0
                && gb.samples >= 1
                && (1.0..=2.0).contains(&gb.gain)
                && gb.fade_beats >= self.tiers.common.min_beats
                && (0.0..=1.0).contains(&gb.card)
                && (0.0..=1.0).contains(&gb.player),
            "glass.bloom: reach positive, samples 1 or more, gain 1 to 2, fade at least common, card and player 0 to 1"
                .into(),
        );
        check(
            (0.0..=0.1).contains(&self.motion.library.lift),
            "motion.library.lift: 0 to 0.1".into(),
        );
        let pe = self.motion.pages.entry_beats;
        check(
            pe >= self.tiers.common.min_beats && pe <= self.tiers.common.max_beats,
            "motion.pages.entry_beats: within the common tier".into(),
        );
        check(
            (0.0..=1.0).contains(&self.studio.edge_light),
            "studio.edge_light: 0 to 1".into(),
        );
        check(
            (0.0..=1.0).contains(&self.studio.light) && self.studio.light_reach > 0.0,
            "studio.light: 0 to 1; studio.light_reach positive".into(),
        );
        check(
            self.studio.snap_spring == SpringName::Snappy,
            "studio.snap_spring: a Studio drag is constant tier, its spring snappy".into(),
        );
        let mx = &self.slider;
        check(
            (0.0..=1.0).contains(&mx.reach)
                && mx.bar_width > 0.0
                && mx.bar > 0.0
                && mx.bar_hover >= mx.bar
                && mx.bar_held >= mx.bar_hover
                && mx.tag_height >= 1.0,
            "slider: reach 0 to 1, the bar positive and growing from rest to held, the tag a line or more"
                .into(),
        );
        let th = &self.motion.touch;
        check(
            (0.0..=0.1).contains(&th.press)
                && th.press_px >= 0.0
                && (0.0..=0.05).contains(&th.lift)
                && th.lift_px >= 0.0
                && (0.0..=1.0).contains(&th.tap)
                && (0.8..=1.0).contains(&th.open_from)
                && (0.0..=1.0).contains(&th.stretch)
                && 0.0 <= th.turn[0]
                && th.turn[0] < th.turn[1]
                && th.turn[1] <= 1.0,
            "motion.touch: press 0 to 0.1, lift 0 to 0.05, px not negative, tap 0 to 1, open_from 0.8 to 1, stretch 0 to 1, turn rising within 0 to 1"
                .into(),
        );
        let pr = &self.motion.presence;
        let settle = |name: SpringName| self.spring(name).settle_secs();
        check(
            settle(pr.leave_spring) <= settle(th.open_spring) + 1e-9
                && settle(pr.keyboard_spring) <= settle(th.open_spring) + 1e-9
                && (0.0..=self.space.md).contains(&pr.mark_px),
            "motion.presence: the way out and the keyboard's way in no slower than motion.touch.open_spring, mark_px 0 to space.md"
                .into(),
        );
        let q = &self.motion.liquid;
        check(
            (1.0..=4.0).contains(&q.lead)
                && q.reach > 0.0
                && (0.0..=0.5).contains(&q.squash)
                && q.tween > 0.0
                && q.tween <= 1.0,
            "motion.liquid: lead 1 to 4, reach positive, squash 0 to 0.5, tween 0 to 1".into(),
        );
    }

    /// Contrast in the colors worn, those of the theme `name`, dark and light.
    fn contrast_problems(&self, name: ThemeName, check: &mut impl FnMut(bool, String)) {
        // Contrast: WCAG ratios against the plain background.
        for theme in [Theme::Dark, Theme::Light] {
            let p = self.palette(theme);
            let t = format!("{}, {}", name.as_str(), theme.as_str());
            let text = p.text_primary.contrast(p.bg);
            check(
                text >= 7.0,
                format!("{t}: primary text contrast {text:.2} < 7"),
            );
            let secondary = p.text_secondary.contrast(p.bg);
            check(
                secondary >= 4.5,
                format!("{t}: secondary text contrast {secondary:.2} < 4.5"),
            );
            // A glyph on the scrim, over the brightest or darkest picture: 3:1, as
            // WCAG asks of graphics.
            for under in [0u8, 255] {
                let under_it = Color {
                    r: under,
                    g: under,
                    b: under,
                };
                let back = p.bg.over(under_it, self.look.scrim);
                let glyph = p.text_secondary.contrast(back);
                check(
                    glyph >= 3.0,
                    format!("{t}: a glyph on look.scrim over {under} reads {glyph:.2} < 3"),
                );
            }
            // The lights that mark focus and hover, and the accent: graphics, 3:1.
            let accent = self.accent(theme);
            for (name, light) in [("glacier", p.glacier), ("halo", p.halo), ("accent", accent)] {
                let ratio = light.contrast(p.bg);
                check(
                    ratio >= 3.0,
                    format!("{t}: {name}'s contrast with the background {ratio:.2} < 3"),
                );
            }
            // Chosen, a word is in the accent on its own tint.
            let chosen = accent.contrast(accent.over(p.bg, self.look.chosen));
            check(
                chosen >= 4.5,
                format!("{t}: the accent on a chosen ground reads {chosen:.2} < 4.5"),
            );
            let label = p.on_accent.contrast(accent);
            check(
                label >= 4.5,
                format!("{t}: on_accent contrast {label:.2} < 4.5"),
            );
        }
    }

    /// The intro: its segments in their tiers, its waits, sizes and shares.
    fn intro_problems(&self, check: &mut impl FnMut(bool, String)) {
        let i = &self.motion.intro;
        // Writing is the one segment past the rare tier's max: a hand's
        // pace, within twice it.
        check(
            i.write_beats > 0.0 && i.write_beats <= 2.0 * self.tiers.rare.max_beats,
            "motion.intro.write_beats: 0 to twice the rare tier's max".into(),
        );
        for (name, beats) in [
            ("ground_beats", i.ground_beats),
            ("streak_beats", i.streak_beats),
            ("ring_beats", i.ring_beats),
            ("collapse_beats", i.collapse_beats),
            ("flash_beats", i.flash_beats),
            ("sheen_beats", i.sheen_beats),
            ("pool_beats", i.pool_beats),
            ("halo_beats", i.halo_beats),
            ("dissolve_beats", i.dissolve_beats),
            ("lift_beats", i.lift_beats),
            ("catch_beats", i.catch_beats),
            ("grow_beats", i.grow_beats),
            ("outline_beats", i.outline_beats),
            ("outline_fade_beats", i.outline_fade_beats),
            ("ground_out_beats", i.ground_out_beats),
            ("app_beats", i.app_beats),
            ("skip_beats", i.skip_beats),
            ("still_beats", i.still_beats),
        ] {
            check(
                beats > 0.0 && beats <= self.tiers.rare.max_beats,
                format!("motion.intro.{name}: a rare segment, 0 to the rare tier's max"),
            );
        }
        check(
            i.fade_beats > 0.0 && i.fade_beats <= self.tiers.common.max_beats,
            "motion.intro.fade_beats: 0 to the common tier's max".into(),
        );
        check(
            [
                i.streak_after_beats,
                i.sheen_after_beats,
                i.pool_after_beats,
                i.halo_lead_beats,
                i.settle_beats,
                i.hold_beats,
                i.write_after_beats,
                i.ground_after_beats,
                i.app_after_beats,
            ]
            .iter()
            .all(|b| *b >= 0.0)
                && i.welcome_beats >= i.write_after_beats + i.write_beats,
            "motion.intro: no wait is negative; the greeting is written before the hand-over"
                .into(),
        );
        let share = |v: f64| (0.0..=1.0).contains(&v);
        let positive = |v: &f64| *v > 0.0;
        check(
            [i.side, i.greeting, i.feather, i.streak_speed, i.outline]
                .iter()
                .chain(&i.lift_speeds)
                .chain(&i.dissolve)
                .chain(&i.pool[1..])
                .chain(&i.halo)
                .chain(&i.flash)
                .chain(&i.pen)
                .chain(&i.head)
                .all(positive)
                && i.slant >= 0.0
                && [i.width, i.height, i.comet, i.glint_from, i.light, i.pool[0]]
                    .iter()
                    .chain(&i.thread)
                    .chain(&i.sheen)
                    .chain(&i.vignette)
                    .chain(&[i.light_alpha])
                    .all(|v| share(*v))
                && i.ink_stops.windows(2).all(|w| w[0] < w[1])
                && i.ink_stops.iter().all(|v| share(*v))
                && i.thread[0] < i.thread[1]
                && i.lights
                    .iter()
                    .all(|l| share(l[0]) && share(l[1]) && l[2] > 0.0),
            "motion.intro: sizes and speeds > 0; shares 0 to 1; ink stops rising".into(),
        );
    }

    /// The welcome's stage.
    fn tour_problems(&self, check: &mut impl FnMut(bool, String)) {
        let t = &self.tour;
        let sizes = [
            t.says,
            t.star,
            t.star_glow,
            t.word_beats,
            t.fly_beats,
            t.trail_beats,
            t.press_beats,
            t.drag_beats,
            t.type_beats,
            t.call_beats,
            t.dwell_beats,
            t.held_beats,
            t.written_beats,
            t.export_beats,
            t.cover_beats,
            t.screen,
            t.switch,
            t.note,
            t.chapter_beats,
        ];
        let pairs = [t.panel, t.card, t.ring, t.mark];
        check(
            sizes
                .iter()
                .chain(&t.words)
                .chain(pairs.as_flattened())
                .all(|v| *v > 0.0)
                && [t.horizon, t.ground, t.bow, t.now]
                    .iter()
                    .chain(&t.star_light)
                    .all(|v| (0.0..=1.0).contains(v)),
            "tour: sizes and beats > 0; horizon, ground, bow, now and star_light 0 to 1".into(),
        );
        let rare = self.tiers.rare.max_beats;
        check(
            [t.fly_beats, t.word_beats, t.cover_beats, t.drag_beats]
                .iter()
                .all(|b| *b <= rare),
            "tour: each of its motions ends within the rare tier".into(),
        );
    }

    /// The sky's lights and their places, the palettes' light and the surfaces.
    fn light_problems(&self, check: &mut impl FnMut(bool, String)) {
        let k = &self.sky;
        check(
            k.drift_seconds > 0.0 && (1.0..=120.0).contains(&k.ambient_fps),
            "sky: drift_seconds > 0, ambient_fps 1 to 120".into(),
        );
        let a = &k.ambient;
        check(
            a.zone > 0.0
                && a.zone <= 1.0
                && (1..=16).contains(&a.samples)
                && (0.0..=1.0).contains(&a.share)
                && a.gain > 0.0
                && (0.0..=0.3).contains(&a.chroma)
                && a.still > 0.0
                && a.every_beats > 0.0
                && a.fade_beats > 0.0,
            "sky.ambient: zone 0 to 1, samples 1 to 16, share 0 to 1, gain over 0, chroma 0 to 0.3, still, every_beats and fade_beats over 0".into(),
        );
        check(
            k.breathe >= 0.0 && k.drift.iter().all(|d| *d >= 0.0),
            "sky: drift and breathe must not be negative".into(),
        );
        for (i, l) in k.lights.iter().enumerate() {
            check(
                l.size.iter().all(|s| *s > 0.0),
                format!("sky.lights[{i}]: size > 0"),
            );
        }
        for theme in [Theme::Dark, Theme::Light] {
            let p = self.palette(theme);
            let g = self.glass_theme(theme);
            check(
                p.places
                    .is_none_or(|at| at.iter().flatten().all(|v| (-0.5..=1.5).contains(v))),
                format!(
                    "color.{}.places: within half a window of it",
                    theme.as_str()
                ),
            );
            check(
                p.light_alpha.iter().all(|a| (0.0..=1.0).contains(a))
                    && (0.0..=1.0).contains(&p.haze)
                    && (0.0..=1.0).contains(&p.well_alpha)
                    && (0.0..=1.0).contains(&g.rim_light),
                format!(
                    "color.{0}.light_alpha, haze, well_alpha and glass.{0}.rim_light: 0 to 1",
                    theme.as_str()
                ),
            );
        }
        for (name, surface) in self.glass.surface.all() {
            check(
                (0.0..=1.0).contains(&surface.alpha)
                    && surface.blur >= 0.0
                    && (0.0..=4.0).contains(&surface.edge)
                    && (0.0..=1.0).contains(&surface.contact),
                format!(
                    "glass.surface.{name}: alpha 0 to 1, blur >= 0, edge 0 to 4, contact 0 to 1"
                ),
            );
        }
        // A higher surface reads apart by a nearer shadow and a clearer edge, and is no
        // clearer than what it floats over.
        for pair in self.glass.surface.all().windows(2) {
            let ((low, a), (high, b)) = (pair[0], pair[1]);
            check(
                b.alpha >= a.alpha && b.edge >= a.edge && b.contact >= a.contact,
                format!("glass.surface.{high}: alpha, edge and contact at least {low}'s"),
            );
        }
    }

    /// The sound cues.
    fn sound_problems(&self, check: &mut impl FnMut(bool, String)) {
        let sfx = &self.sfx;
        for required in [
            "press", "armed", "saved", "failed", "confirm", "marker", "select", "delete", "ready",
            "warn", "mute", "unmute", "on", "off",
        ] {
            check(
                sfx.cue.contains_key(required),
                format!("sfx.cue.{required} is required"),
            );
        }
        for (name, cue) in &sfx.cue {
            check(
                !cue.tones.is_empty() || !cue.noises.is_empty(),
                format!("sfx.cue.{name} has no voices"),
            );
            for tone in &cue.tones {
                check(
                    !tone.partials.is_empty() && tone.decay_beats > 0.0,
                    format!("sfx.cue.{name}: every tone needs partials and a decay"),
                );
            }
            let length = self.cue_length(cue).as_secs_f64() * 1000.0;
            check(
                length <= sfx.max_ms,
                format!(
                    "sfx.cue.{name} lasts {length:.0} ms, over {} ms",
                    sfx.max_ms
                ),
            );
        }
    }

    /// How long a cue renders: its last voice's onset plus decay, plus the end fade.
    pub fn cue_length(&self, cue: &Cue) -> Duration {
        let tone_ends = cue.tones.iter().map(|t| t.onset_beats + t.decay_beats);
        let noise_ends = cue.noises.iter().map(|n| n.onset_beats + n.decay_beats);
        let beats = tone_ends.chain(noise_ends).fold(0.0, f64::max);
        self.beats(beats) + Duration::from_secs_f64(self.sfx.fade_ms / 1000.0)
    }
}

/// Light or dark appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Theme {
    /// Dark appearance.
    Dark,
    /// Light appearance.
    Light,
}

impl Theme {
    /// Lowercase name, as in the tokens file.
    pub const fn as_str(self) -> &'static str {
        self.pick("dark", "light")
    }

    /// `dark` in the dark appearance, `light` in the light one.
    pub const fn pick<T: Copy>(self, dark: T, light: T) -> T {
        match self {
            Theme::Dark => dark,
            Theme::Light => light,
        }
    }
}

// ---- rhythm -----------------------------------------------------------------------

/// Tempo and key: the rhythm grid.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rhythm {
    /// Beats per minute. The main global feel knob.
    pub bpm: f64,
    /// Tempo at which spring stiffness and damping are written.
    pub reference_bpm: f64,
    /// Tonic of every sound cue.
    pub key: PitchClass,
}

impl Rhythm {
    /// Length of one beat in seconds.
    pub fn seconds_per_beat(&self) -> f64 {
        60.0 / self.bpm
    }
}

/// A note name without octave: C, C#, Db, ... B.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PitchClass(u8);

impl PitchClass {
    /// Frequency in Hz of the note `semitones` above this pitch class in `octave`
    /// (scientific pitch: A4 = 440 Hz).
    pub fn frequency(self, octave: i32, semitones: f64) -> f64 {
        let midi = f64::from(12 * (octave + 1) + i32::from(self.0)) + semitones;
        440.0 * 2f64.powf((midi - 69.0) / 12.0)
    }
}

impl<'de> Deserialize<'de> for PitchClass {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        let mut chars = name.chars();
        let base = match chars.next() {
            Some('C') => 0,
            Some('D') => 2,
            Some('E') => 4,
            Some('F') => 5,
            Some('G') => 7,
            Some('A') => 9,
            Some('B') => 11,
            _ => {
                return Err(serde::de::Error::custom(format!(
                    "{name:?} is not a note name"
                )));
            }
        };
        let shift: i8 = match chars.as_str() {
            "" => 0,
            "#" => 1,
            "b" => -1,
            _ => {
                return Err(serde::de::Error::custom(format!(
                    "{name:?} is not a note name"
                )));
            }
        };
        Ok(PitchClass(((base + shift + 12) % 12) as u8))
    }
}

// ---- tiers and springs ------------------------------------------------------------

/// Duration bounds and overshoot cap of one tier.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tier {
    /// Shortest allowed duration in beats.
    pub min_beats: f64,
    /// Longest allowed duration in beats.
    pub max_beats: f64,
    /// Largest allowed overshoot, fraction of travel.
    pub overshoot: f64,
}

/// The three tiers.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tiers {
    /// Hover, press, focus, scrub, drag, selection, keyboard.
    pub constant: Tier,
    /// Tab switch, open clip, toasts, list entry, apply, delete.
    pub common: Tier,
    /// First run, export complete, buffer ready, signature.
    pub rare: Tier,
}

impl Tiers {
    fn all(&self) -> [(&'static str, Tier); 3] {
        [
            ("constant", self.constant),
            ("common", self.common),
            ("rare", self.rare),
        ]
    }
}

/// Names of the springs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpringName {
    /// Constant tier.
    Snappy,
    /// Common tier, short: a popover's arrival, a toggle's travel.
    Brisk,
    /// Common tier.
    Smooth,
    /// Common tier, with next to no overshoot, for a large morph.
    Firm,
    /// Rare tier.
    Gentle,
}

impl SpringName {
    /// Lowercase name, as in the tokens file.
    pub const fn as_str(self) -> &'static str {
        match self {
            SpringName::Snappy => "snappy",
            SpringName::Brisk => "brisk",
            SpringName::Smooth => "smooth",
            SpringName::Firm => "firm",
            SpringName::Gentle => "gentle",
        }
    }
}

/// The named springs.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Springs {
    /// Constant tier.
    pub snappy: SpringParams,
    /// Common tier, short.
    pub brisk: SpringParams,
    /// Common tier.
    pub smooth: SpringParams,
    /// Common tier, with next to no overshoot.
    pub firm: SpringParams,
    /// Rare tier.
    pub gentle: SpringParams,
}

/// A damped harmonic oscillator: `m x'' + c x' + k x = 0`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpringParams {
    /// k.
    pub stiffness: f64,
    /// c.
    pub damping: f64,
    /// m.
    pub mass: f64,
}

impl SpringParams {
    /// Whether all parameters are positive and finite.
    pub fn is_valid(&self) -> bool {
        [self.stiffness, self.damping, self.mass]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
    }

    /// Undamped angular frequency, rad/s.
    pub fn omega(&self) -> f64 {
        (self.stiffness / self.mass).sqrt()
    }

    /// Damping ratio ζ: below 1 overshoots, 1 is critical.
    pub fn damping_ratio(&self) -> f64 {
        self.damping / (2.0 * (self.stiffness * self.mass).sqrt())
    }

    /// Overshoot of a step from rest, fraction of travel.
    pub fn overshoot(&self) -> f64 {
        let zeta = self.damping_ratio();
        if zeta >= 1.0 {
            0.0
        } else {
            (-zeta * std::f64::consts::PI / (1.0 - zeta * zeta).sqrt()).exp()
        }
    }

    /// Time for the envelope of a step from rest to stay within 2% of the target.
    pub fn settle_secs(&self) -> f64 {
        let zeta = self.damping_ratio().min(1.0);
        4.0 / (zeta * self.omega())
    }

    /// The same curve played `speed` times faster: ω scales by `speed`, ζ is kept.
    pub fn at_tempo(self, speed: f64) -> Self {
        Self {
            stiffness: self.stiffness * speed * speed,
            damping: self.damping * speed,
            mass: self.mass,
        }
    }
}

// ---- easing and stagger ------------------------------------------------------------

/// Names of the easing curves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EasingName {
    /// Enter and move.
    Standard,
    /// Leave.
    Exit,
    /// Land softly.
    EaseOut,
    /// Progress indicators only.
    Linear,
    /// Travel from rest to rest.
    InOut,
    /// A change that comes and settles evenly.
    Even,
    /// A stroke written in one pass, from rest to rest.
    Stroke,
    /// Gathering speed into a meeting, so its momentum carries on.
    Gather,
}

/// Cubic Bezier easing `[x1, y1, x2, y2]`, CSS order.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct CubicBezier(pub [f64; 4]);

impl CubicBezier {
    /// Eased progress for linear progress `t` in 0..=1.
    pub fn ease(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let [x1, y1, x2, y2] = self.0;
        // Solve x(s) = t for the curve parameter s (Newton, then bisection fallback).
        let bez = |a: f64, b: f64, s: f64| {
            let inv = 1.0 - s;
            3.0 * inv * inv * s * a + 3.0 * inv * s * s * b + s * s * s
        };
        let slope = |a: f64, b: f64, s: f64| {
            let inv = 1.0 - s;
            3.0 * inv * inv * a + 6.0 * inv * s * (b - a) + 3.0 * s * s * (1.0 - b)
        };
        let mut s = t;
        for _ in 0..8 {
            let error = bez(x1, x2, s) - t;
            let d = slope(x1, x2, s);
            if error.abs() < 1e-7 {
                return bez(y1, y2, s);
            }
            if d.abs() < 1e-6 {
                break;
            }
            s = (s - error / d).clamp(0.0, 1.0);
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        s = t;
        for _ in 0..40 {
            if bez(x1, x2, s) < t {
                lo = s;
            } else {
                hi = s;
            }
            s = 0.5 * (lo + hi);
        }
        bez(y1, y2, s)
    }
}

/// The named easing curves.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Easings {
    /// Enter and move.
    pub standard: CubicBezier,
    /// Leave.
    pub exit: CubicBezier,
    /// Land softly.
    pub ease_out: CubicBezier,
    /// Progress only.
    pub linear: CubicBezier,
    /// Travel from rest to rest: the intro's greeting written across.
    pub in_out: CubicBezier,
    /// A change that comes and settles evenly: the intro's mark going and its ground
    /// giving way.
    pub even: CubicBezier,
    /// A stroke written in one pass, from rest to rest: the intro's ring.
    pub stroke: CubicBezier,
    /// Gathering speed into a meeting, so its momentum carries on: Convergence's
    /// streaks.
    pub gather: CubicBezier,
}

impl Easings {
    fn all(&self) -> [(&'static str, CubicBezier); 8] {
        [
            ("standard", self.standard),
            ("exit", self.exit),
            ("ease_out", self.ease_out),
            ("linear", self.linear),
            ("in_out", self.in_out),
            ("even", self.even),
            ("stroke", self.stroke),
            ("gather", self.gather),
        ]
    }
}

/// List stagger.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stagger {
    /// Delay between consecutive items, in beats.
    pub item_beats: f64,
    /// Total delay for a whole list, in beats.
    pub cap_beats: f64,
}

impl Stagger {
    /// Delay in beats before item `index` of a `count`-item list starts. The per-item
    /// delay compresses so the last item never starts later than the cap.
    pub fn delay_beats(&self, index: usize, count: usize) -> f64 {
        if count < 2 {
            return 0.0;
        }
        let gaps = (count - 1) as f64;
        let per_item = self.item_beats.min(self.cap_beats / gaps);
        per_item * index.min(count - 1) as f64
    }
}

// ---- motions ---------------------------------------------------------------------------

/// Parameters of the named motions.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motions {
    /// The shared "this changed" highlight.
    pub glint_pass: GlintPass,
    /// The glass panel demo.
    pub panel: Panel,
    /// Catch the moment.
    pub catch: Catch,
    /// Convergence, the save's signature over a game.
    pub convergence: Convergence,
    /// The overlay's orbit of saved clips.
    pub orbit: OrbitMotion,
    /// Card expands into the player.
    pub card_to_player: CardToPlayer,
    /// The controls over a clip full screen.
    pub theatre: Theatre,
    /// A theme chosen.
    pub look: LookMotion,
    /// Reduced-motion replacements.
    pub reduced: Reduced,
    /// The Clips tab.
    pub library: LibraryMotion,
    /// Export complete.
    pub export: ExportMotion,
    /// The intro.
    pub intro: IntroMotion,
    /// The mixer's level meters.
    pub meter: MeterMotion,
    /// Studio's sources coming and going.
    pub sources: SourcesMotion,
    /// Studio's scenes' pill gliding to the scene shown.
    pub scenes: ScenesMotion,
    /// System's list lighting the page shown, gliding to it.
    pub pages: PagesMotion,
    /// Every selection as a drop of glass.
    pub liquid: LiquidMotion,
    /// Every control answering the hand.
    pub touch: TouchMotion,
    /// What comes and goes, both ways.
    pub presence: PresenceMotion,
}

/// What leaves animates: a surface or a mark the state
/// removes stays drawn, taking no input, until its way out ends; turned back on its
/// way, it comes back from where it is.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresenceMotion {
    /// Its way out: shorter than any way in.
    pub leave_spring: SpringName,
    /// A menu or popover opened from the keys comes on this: faster.
    pub keyboard_spring: SpringName,
    /// A mark (Studio's selection, the source pointed at) comes on this: as hover
    /// does.
    pub mark_spring: SpringName,
    /// A mark settles onto what it marks from this far inside its size, px, and goes
    /// back the same way.
    pub mark_px: f64,
}

/// Every control answers the hand: pressed it gives, under
/// the hand it lifts, its wash of light comes and goes, and a popover springs from its
/// button.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TouchMotion {
    /// Pressed, a control shrinks by this share of its size about its middle, 0 to
    /// 0.1...
    pub press: f64,
    /// ...but by no more than this on its longer side, px: a wide row gives a little.
    pub press_px: f64,
    /// Under the hand it grows by this share, 0 to 0.05...
    pub lift: f64,
    /// ...and by no more than this, px.
    pub lift_px: f64,
    /// Pressed in and let go, and the hand coming and going: constant tier.
    pub spring: SpringName,
    /// A key's press (Enter on what has the focus) goes this far in and comes back,
    /// 0 to 1.
    pub tap: f64,
    /// A menu or popover opens from this size, about the side it opens from, 0.8 to 1.
    pub open_from: f64,
    /// And grows on this spring: constant tier.
    pub open_spring: SpringName,
    /// A switch's thumb travels to its new side on this: common tier, heavy.
    pub flip_spring: SpringName,
    /// Pressed, a switch's thumb stretches toward where it will go by this share of
    /// its own size, 0 to 1.
    pub stretch: f64,
    /// The part of a switch's travel over which its thumb's color turns, from and
    /// to, within 0 to 1.
    pub turn: [f64; 2],
    /// A wheel's notch glides a page there on this: constant tier.
    pub scroll_spring: SpringName,
    /// A drag held past the timeline's end moves its view by this share of itself a
    /// beat, at its fastest.
    pub pan: f64,
}

/// A selection as a drop of glass: its front leads on a
/// faster spring, its back follows on the glide's own, so it stretches toward where it
/// goes, thinner across, and settles.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiquidMotion {
    /// How many times as fast the front's spring runs as the glide's (the same
    /// damping ratio), 1 or more.
    pub lead: f64,
    /// The most it stretches: its back stays within this many places of its front.
    pub reach: f64,
    /// How much thinner across it is, stretched to its reach, 0 to 0.5.
    pub squash: f64,
    /// A timed glide (the tabs): the share of the time its front takes, 0 to 1.
    pub tween: f64,
    /// A segmented control's choice: a selection, constant tier.
    pub segment: SpringName,
}

/// System's pages: the list's light glides to the page
/// shown.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PagesMotion {
    /// A page chosen with the pointer: common tier, as a tab switch is.
    pub spring: SpringName,
    /// A page stepped to with Up and Down: faster.
    pub keyboard: SpringName,
    /// A page's cards come in one after another from the top (a list's
    /// entry), each over this many beats: common tier.
    pub entry_beats: f64,
}

/// Studio's scenes: the pill glides to the scene shown.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenesMotion {
    /// A scene chosen with the pointer: common tier, as a tab switch is.
    pub spring: SpringName,
    /// A scene stepped to by a hotkey: faster.
    pub keyboard: SpringName,
}

/// Studio's sources: the button's glass grows into the list
/// as the canvas makes room, and back.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcesMotion {
    /// The glass between the button and the list, and the canvas between its two
    /// places.
    pub spring: SpringName,
}

/// The mixer's level meters: a level shows at once and falls
/// at a steady rate in dB; the loudest moment is held, then falls too.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeterMotion {
    /// How far a level falls in a beat, dB.
    pub fall_db_per_beat: f64,
    /// How long the loudest moment stays marked, beats.
    pub hold_beats: f64,
}

/// Export complete: rare.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportMotion {
    /// Spring of the export button landing from its pulse.
    pub settle_spring: SpringName,
    /// The button's size when the file is written, times its rest size.
    pub pulse_scale: f64,
    /// The progress ring's width, px.
    pub ring_width: f64,
    /// Spring of the export panel opening from its button and closing into it:
    /// common tier.
    pub panel_spring: SpringName,
    /// The same, from the keyboard: faster.
    pub panel_keyboard: SpringName,
    /// The share of its spring after which the panel's content comes in, 0 to 1.
    pub panel_content_from: f64,
    /// Spring of the export page coming in over the editor and going:
    /// common tier.
    pub page_spring: SpringName,
    /// How far its panel comes in from toward its side, px.
    pub page_shift: f64,
    /// A failed export's ember arriving on its button, beats: rare.
    pub ember_beats: f64,
    /// The share of that at which the ember's halo is brightest, 0 to 1.
    pub ember_flare: f64,
    /// The ember's halo once it rests, 0 to 1.
    pub ember_rest: f64,
}

/// The intro: a streak of light writes the ring and the glint is
/// struck on the cue; the mark holds while the app loads, then goes as the greeting is
/// written; the greeting's last stroke carries on to the Island and draws its outline
/// as the app comes in. Always the night's colors. Durations in beats; sizes in px at
/// the default window unless marked.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntroMotion {
    /// The ground coming up from black.
    pub ground_beats: f64,
    /// From the start to the streak's setting off.
    pub streak_after_beats: f64,
    /// The streak's fall to where the ring starts.
    pub streak_beats: f64,
    /// The ring written round; the glint is struck where it ends, on the cue's impact.
    pub ring_beats: f64,
    /// The streak's tail catching up with the ring.
    pub collapse_beats: f64,
    /// The struck glint's flash dying away.
    pub flash_beats: f64,
    /// From the strike to the band of light crossing the mark; and from it to the end
    /// of the greeting's writing, before which it crosses the greeting.
    pub sheen_after_beats: f64,
    /// The band of light crossing.
    pub sheen_beats: f64,
    /// From the start to the pool of light's rising; and from its falling to the strike.
    pub pool_after_beats: f64,
    /// The pool rising, and falling.
    pub pool_beats: f64,
    /// From the halo's rising behind the mark to the strike.
    pub halo_lead_beats: f64,
    /// The halo rising.
    pub halo_beats: f64,
    /// After the strike, until the mark may go; until the app is ready it holds here.
    pub settle_beats: f64,
    /// The longest the mark waits after settling for the app to be ready (the
    /// service's first answer); then it goes on anyway, on the cached state.
    pub hold_beats: f64,
    /// The mark going: blurring, growing and fading.
    pub dissolve_beats: f64,
    /// From the mark's going to the greeting's writing.
    pub write_after_beats: f64,
    /// The greeting written across. Past the rare tier's max.
    pub write_beats: f64,
    /// From the mark's going to the hand-over.
    pub welcome_beats: f64,
    /// The greeting's last stroke carrying on up to the Island.
    pub lift_beats: f64,
    /// The last stroke's tail catching up as its head reaches the Island.
    pub catch_beats: f64,
    /// Its head's light growing from the pen's, as it leaves the letter.
    pub grow_beats: f64,
    /// The Island's outline drawn.
    pub outline_beats: f64,
    /// The outline giving way to the Island's own.
    pub outline_fade_beats: f64,
    /// From the hand-over to the ground's giving way.
    pub ground_after_beats: f64,
    /// The ground giving way to the app.
    pub ground_out_beats: f64,
    /// From the hand-over to the app's coming up out of the night.
    pub app_after_beats: f64,
    /// The app coming up.
    pub app_beats: f64,
    /// Skipped, it fades out over the app.
    pub skip_beats: f64,
    /// Reduced motion: each fade (the mark in, the cross to the greeting, all out).
    pub fade_beats: f64,
    /// Reduced motion: the greeting holding.
    pub still_beats: f64,
    /// The mark's side; less where the window is small.
    pub side: f64,
    /// The greeting's size; less where the window is narrow.
    pub greeting: f64,
    /// The most of the window's width the greeting takes, 0 to 1.
    pub width: f64,
    /// The most of the window's height the mark takes, 0 to 1.
    pub height: f64,
    /// The writing's wet edge, ems.
    pub feather: f64,
    /// The writing's front's lean with the script, across per down.
    pub slant: f64,
    /// Where the streak comes from, shares of the window across and down.
    pub streak_from: [f64; 2],
    /// The streak's length, a share of its path, 0 to 1.
    pub comet: f64,
    /// The streak's speed as it sets off, a share of its mean.
    pub streak_speed: f64,
    /// The last stroke's speed as it leaves the letter and as it reaches the Island,
    /// shares of its mean.
    pub lift_speeds: [f64; 2],
    /// The struck glint's size, a share of its own, 0 to 1; its spring takes it the
    /// rest.
    pub glint_from: f64,
    /// The struck glint's spring.
    pub glint_spring: SpringName,
    /// As the mark goes, how much it grows, and how much it blurs (a standard
    /// deviation, a share of its side).
    pub dissolve: [f64; 2],
    /// Where the ink's colors stand down the window, 0 to 1: the Island's warm light,
    /// the night's text, the Island's cool light, the halo.
    pub ink_stops: [f64; 4],
    /// The share of its rise over which the last stroke's ink turns from the letter's
    /// to the light's, from and to, 0 to 1.
    pub thread: [f64; 2],
    /// The pen's and a head's light: the warm light toward white, 0 to 1.
    pub light: f64,
    /// The pool of light: toward white (0 to 1), its reach (sides), its strength.
    pub pool: [f64; 3],
    /// The halo: its reach (sides) as it rises, how much it grows, its strength.
    pub halo: [f64; 3],
    /// The strike's flash: the accent's reach (sides) and strength, white's reach
    /// and strength.
    pub flash: [f64; 4],
    /// The pen's light: its reach (px), and its strength writing the ring, writing the
    /// greeting and resting at its end.
    pub pen: [f64; 4],
    /// A moving head's light: its reach (px) and strength.
    pub head: [f64; 2],
    /// The band of light's strength on the mark and on the greeting, 0 to 1.
    pub sheen: [f64; 2],
    /// The Island's outline's width.
    pub outline: f64,
    /// The ground's darkening toward its corners: at most, and from how far out (a
    /// share of the half diagonal), 0 to 1.
    pub vignette: [f64; 2],
    /// The ground's lights: where (shares across and down), how far they reach (a share
    /// of the width), how far and from where (radians) they drift.
    pub lights: [[f64; 5]; 4],
    /// The ground's lights' colors.
    pub light_colors: [Color; 4],
    /// Each light over the ground, 0 to 1.
    pub light_alpha: f64,
    /// The lights' drift: how far (shares across and down) and how fast (radians a
    /// second, across and down).
    pub drift: [f64; 4],
}

/// The Clips tab.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryMotion {
    /// How long a delete can be taken back, in beats; the undo toast's ring drains
    /// over it.
    pub undo_beats: f64,
    /// A deleted card's collapse, in beats.
    pub collapse_beats: f64,
    /// Spring of a new clip landing at the top of its day.
    pub arrival_spring: SpringName,
    /// How long the pointer rests on a card before its moments are read for the
    /// hover scrub, in beats.
    pub scrub_dwell_beats: f64,
    /// A card under the hand grows by this share of its size.
    pub lift: f64,
    /// Its spring: constant tier.
    pub lift_spring: SpringName,
    /// Spring of the lit card's light, as it comes and goes.
    pub glow_spring: SpringName,
    /// A card's beads grow from this share of their size as it lifts.
    pub lens_from: f64,
    /// A deleted card shrinks to this share of its size as it fades.
    pub collapse_to: f64,
    /// A new clip lands from this share of its size.
    pub arrival_from: f64,
    /// The lit card's glass this many times brighter, as far as its light has come.
    pub lift_light: f64,
    /// The arrangement popover's fade in and out, in beats.
    pub arrange_beats: f64,
    /// The share of its size it grows from as it fades in.
    pub arrange_from: f64,
}

/// The glint pass.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlintPass {
    /// Full pass, in beats.
    pub beats: f64,
    /// Selection-change pass, in beats.
    pub shortest_beats: f64,
    /// Travel easing.
    pub easing: EasingName,
    /// Band width, fraction of the panel diagonal.
    pub width: f64,
    /// Band tilt from vertical, degrees.
    pub angle_deg: f64,
    /// Peak added light.
    pub intensity: f64,
    /// Accent mixed over specular white.
    pub tint: f64,
    /// Reduced-motion fade, in beats.
    pub reduced_beats: f64,
    /// A selection's pass, this share of a full one's width.
    pub selection_width: f64,
    /// The reduced fade, this share of a pass's peak light.
    pub reduced_intensity: f64,
}

/// The glass panel demo.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    /// Spring for moves and resizes.
    pub spring: SpringName,
    /// Scale while pressed.
    pub press_scale: f64,
}

/// Catch the moment, as a card.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catch {
    /// The card is seen, in beats.
    pub ack_beats: f64,
    /// It opens like a drawer, in beats.
    pub open_beats: f64,
    /// The glint runs once round its ring, in beats.
    pub catch_beats: f64,
    /// Easing of the glint's travel around the ring.
    pub ring_easing: EasingName,
    /// The picture comes in out of its blur, in beats.
    pub blur_up_beats: f64,
    /// The blur it comes out of, px.
    pub blur: f64,
    /// The drawer closes, in beats.
    pub exit_beats: f64,
    /// Time the result stays up before the exit, in beats.
    pub hold_beats: f64,
    /// Demo only: when the file is written in motion sheets, the lab and the
    /// overlay's live preview, in beats.
    pub result_beats: f64,
    /// Ring radius, px.
    pub ring_radius: f64,
    /// Ring stroke width, px.
    pub ring_width: f64,
    /// The ring's white track, 0 to 1.
    pub track: f64,
    /// Its saved stretch, lit in the accent, 0 to 1.
    pub lit: f64,
    /// The glint's light on it, its radius, px.
    pub head: f64,
    /// Card width, px.
    pub card_width: f64,
    /// Card height, px.
    pub card_height: f64,
    /// The scrim under its picture's foot reaches this far up, px.
    pub scrim_reach: f64,
    /// A failure turns the ring and edge gold, in beats.
    pub fail_beats: f64,
    /// And lifts the ring this far, for the word under it, px.
    pub fail_rise: f64,
    /// Brightness of something stopped: the paused tray icon.
    pub fail_dim: f64,
}

/// Convergence: two streaks of light meet in the
/// glint, which unfolds into the saved clip; the whole goes back into a glint.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Convergence {
    /// Each streak's flight, beats.
    pub travel_beats: f64,
    /// The second sets off this long after the first, beats, so they arrive apart.
    pub stagger_beats: f64,
    /// The star forms where they meet, beats.
    pub form_beats: f64,
    /// The star unfolds into the picture, beats.
    pub materialize_beats: f64,
    /// The composition contracts into a faint glint, beats.
    pub dissipate_beats: f64,
    /// Easing of a streak's flight.
    pub travel_easing: EasingName,
    /// A streak sets off at most this far from the star, toward its edge, px.
    pub reach: f64,
    /// Its path bows toward the corner by this share of its length.
    pub bend: f64,
    /// Its light trails this share of its path at its longest.
    pub tail: f64,
    /// Its head's width, px; it tapers to nothing at its tail.
    pub width: f64,
    /// The star's half height, px.
    pub star: f64,
    /// The star's soft light, at its strongest, 0 to 1.
    pub bloom: f64,
    /// The navy under a streak and the star, so they read on snow, 0 to 1.
    pub under: f64,
    /// The picture unfolds from this share of its size; the composition contracts
    /// to it.
    pub from_scale: f64,
}

/// The orbit: saved clips round the corner, the newest in front and the
/// older ones receding along the orbit.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrbitMotion {
    /// The newest clip's size, px.
    pub card: [f64; 2],
    /// The orbit's radius, px.
    pub radius: f64,
    /// How deep it reads on screen: the cosine of how far it leans back.
    pub tilt: f64,
    /// Degrees round from one clip to the next.
    pub step: f64,
    /// The second and third clips' size, shares of the first's.
    pub scale: [f64; 2],
    /// Their strength, 0 to 1.
    pub opacity: [f64; 2],
    /// Their colour, 0 (grey) to 1.
    pub saturation: [f64; 2],
    /// A clip moving back a place, from wherever it is.
    pub spring: SpringName,
    /// A clip seen again glides this many places back into its place.
    pub nudge: f64,
    /// The light trailing a moving clip, places, at its longest.
    pub trail: f64,
    /// Its head's width, px.
    pub trail_width: f64,
    /// Places per second at which the trail is fully lit.
    pub trail_speed: f64,
}

/// The controls over a clip full screen.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theatre {
    /// How long after the pointer's last move they go, in beats.
    pub idle_beats: f64,
    /// Spring of their coming and going.
    pub spring: SpringName,
}

/// Open clip: card to player.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardToPlayer {
    /// Spring of the expansion.
    pub spring: SpringName,
    /// Delay before the timeline grows, in beats.
    pub timeline_delay_beats: f64,
    /// Spring of the timeline.
    pub timeline_spring: SpringName,
    /// Keyboard-initiated open, in beats.
    pub keyboard_beats: f64,
    /// The clip's first picture comes over its thumbnail, in beats.
    pub picture_beats: f64,
    /// How long the picture is in coming before a ring turns, in beats.
    pub ring_beats: f64,
    /// One turn of the ring, in beats.
    pub turn_beats: f64,
    /// The longest a clip stands waiting for its picture, in beats.
    pub wait_beats: f64,
    /// A closed clip's picture goes back to its card, in beats.
    pub close_beats: f64,
    /// The last share of that, over which it fades into its card.
    pub close_fade: f64,
    /// The timeline and the controls leave, in beats.
    pub chrome_beats: f64,
    /// How far they sink as they do, px.
    pub chrome_shift: f64,
}

/// A theme chosen.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookMotion {
    /// Every color glides to the new theme's over this many beats.
    pub glide_beats: f64,
}

/// Reduced motion.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reduced {
    /// Fade that replaces travel, in beats.
    pub fade_beats: f64,
}

// ---- color ---------------------------------------------------------------------------------

/// An sRGB color from `#RRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red, 0 to 255.
    pub r: u8,
    /// Green, 0 to 255.
    pub g: u8,
    /// Blue, 0 to 255.
    pub b: u8,
}

impl Color {
    /// Components in linear light.
    pub fn to_linear(self) -> [f64; 3] {
        [self.r, self.g, self.b].map(|c| crate::srgb::decode(f64::from(c) / 255.0))
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f64 {
        let [r, g, b] = self.to_linear();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// This laid over `under` at strength `alpha`, 0 to 1.
    fn over(self, under: Color, alpha: f64) -> Color {
        let mix =
            |a: u8, b: u8| (alpha * f64::from(a) + (1.0 - alpha) * f64::from(b)).round() as u8;
        Color {
            r: mix(self.r, under.r),
            g: mix(self.g, under.g),
            b: mix(self.b, under.b),
        }
    }

    /// WCAG contrast ratio with `other`, 1 to 21.
    pub fn contrast(self, other: Color) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// `#RRGGBB`.
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let hex = text
            .strip_prefix('#')
            .filter(|hex| hex.len() == 6)
            .ok_or_else(|| serde::de::Error::custom(format!("{text:?} is not #RRGGBB")))?;
        let channel = |i: usize| {
            u8::from_str_radix(&hex[i..i + 2], 16)
                .map_err(|_| serde::de::Error::custom(format!("{text:?} is not #RRGGBB")))
        };
        Ok(Color {
            r: channel(0)?,
            g: channel(2)?,
            b: channel(4)?,
        })
    }
}

/// Base colors for one theme.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Palette {
    /// Window background.
    pub bg: Color,
    /// Sky gradient, top to bottom.
    pub sky: [Color; 3],
    /// The cool light, inside the glass.
    pub glow: Color,
    /// Its strength.
    pub glow_alpha: f64,
    /// The sky's lights, in the order of `sky.lights`: cool, warm, pearl.
    pub lights: [Color; 3],
    /// Where the sky's lights stand in this theme, fractions of the width and
    /// height, in place of `sky.lights`' own; `None` keeps theirs.
    #[serde(default)]
    pub places: Option<[[f64; 2]; 3]>,
    /// How strongly each lights the sky at its center, 0 to 1.
    pub light_alpha: [f64; 3],
    /// How far the warm light hazes the lower part of the sky, 0 to 1.
    pub haze: f64,
    /// What text mostly stands on: a card's glass over the lit sky, as measured on
    /// the screens. The window blends glyphs in linear light, and corrects their
    /// edges for this ground so they read as its snapshots do.
    pub ground: Color,
    /// What a scrim in the background's ink lies on: a picture, at its middle tone.
    /// The window corrects flat fills' blend for what they lie on.
    pub picture: Color,
    /// Primary text.
    pub text_primary: Color,
    /// Secondary text.
    pub text_secondary: Color,
    /// Text on an accent fill.
    pub on_accent: Color,
    /// Lavender: the light just outside a lit card's edge.
    pub halo: Color,
    /// Icy blue, a light and not the accent: the keyboard's focus and a card's
    /// hover edge.
    pub glacier: Color,
    /// Control fill (buttons, rows, sliders).
    pub fill: Color,
    /// Control fill strength.
    pub fill_alpha: f64,
    /// A control's well (fields, keycaps, tracks): a shade sunk into the glass,
    /// darker than it, never a lighter slab.
    pub well: Color,
    /// Its strength.
    pub well_alpha: f64,
    /// Hairlines and dividers.
    pub line: Color,
    /// Hairline strength.
    pub line_alpha: f64,
    /// The close button under the pointer: Windows' own red.
    pub close: Color,
    /// Its glyph.
    pub on_close: Color,
}

/// Both palettes.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    /// Dark appearance.
    pub dark: Palette,
    /// Light appearance.
    pub light: Palette,
}

/// The accent in both appearances.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accent {
    /// On dark.
    pub dark: Color,
    /// On light.
    pub light: Color,
}

/// The colors a theme sets, dark and light.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Themed {
    /// Dark appearance.
    pub dark: Shade,
    /// Light appearance.
    pub light: Shade,
}

impl Themed {
    /// `k` of the way from these colors to `other`'s.
    pub fn toward(&self, other: &Themed, k: f64) -> Themed {
        Themed {
            dark: self.dark.toward(&other.dark, k),
            light: self.light.toward(&other.light, k),
        }
    }
}

/// The colors a theme sets in one appearance, each as in [`Palette`] but the last
/// three.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shade {
    /// Window background.
    pub bg: Color,
    /// Sky gradient, top to bottom.
    pub sky: [Color; 3],
    /// The sky's lights.
    pub lights: [Color; 3],
    /// The cool light, inside the glass.
    pub glow: Color,
    /// What text mostly stands on.
    pub ground: Color,
    /// The light just outside a lit card's edge.
    pub halo: Color,
    /// The keyboard's focus and a card's hover edge.
    pub glacier: Color,
    /// On, chosen, selected and progress.
    pub accent: Color,
    /// The glass.
    pub tint: Color,
    /// The Island's cool light.
    pub cool: Color,
}

impl Shade {
    fn toward(&self, to: &Shade, k: f64) -> Shade {
        let mix = |a: Color, b: Color| b.over(a, k);
        let three = |a: [Color; 3], b: [Color; 3]| [0, 1, 2].map(|i| mix(a[i], b[i]));
        Shade {
            bg: mix(self.bg, to.bg),
            sky: three(self.sky, to.sky),
            lights: three(self.lights, to.lights),
            glow: mix(self.glow, to.glow),
            ground: mix(self.ground, to.ground),
            halo: mix(self.halo, to.halo),
            glacier: mix(self.glacier, to.glacier),
            accent: mix(self.accent, to.accent),
            tint: mix(self.tint, to.tint),
            cool: mix(self.cool, to.cool),
        }
    }
}

// ---- glass and shape -------------------------------------------------------------------

/// Glass material.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Glass {
    /// Backdrop saturation.
    pub saturate: f64,
    /// Grain amplitude.
    pub grain: f64,
    /// Most overlapping blurred layers.
    pub layer_cap: u32,
    /// The band along a lens's edge where it curves over and bends light, px.
    pub bezel: f64,
    /// How far the backdrop is bent at the very edge, px.
    pub refraction: f64,
    /// How much more red bends, and less blue, than green: 0 none.
    pub dispersion: f64,
    /// Toward the light: across and down, a unit vector.
    pub light_dir: [f64; 2],
    /// The line along the edge that catches the light, px.
    pub highlight_width: f64,
    /// The pointer as a light.
    pub pointer: GlassPointer,
    /// A picture's light round it.
    pub bloom: GlassBloom,
    /// Per-surface opacity and blur.
    pub surface: GlassSurfaces,
    /// Dark colors.
    pub dark: GlassTheme,
    /// Light colors.
    pub light: GlassTheme,
    /// Shadow geometry: the far, soft one that lifts a panel off the room.
    pub shadow: ShadowGeometry,
    /// The near one where a panel meets what is under it, so its edge reads.
    pub contact: ShadowGeometry,
}

/// The pointer as a light: the edges of the glass near it catch it, and
/// the glass under it glows faintly.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlassPointer {
    /// How far its light reaches, px: a Gaussian's width.
    pub radius: f64,
    /// The line along an edge that catches it, px.
    pub width: f64,
    /// It comes and goes over this many beats.
    pub fade_beats: f64,
}

/// A picture's light round it: as a screen lights a dark wall, its
/// corners' colors spill past its edge.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlassBloom {
    /// How far past its edge its light goes, px.
    pub reach: f64,
    /// Points read across and down in each quarter of the picture.
    pub samples: u32,
    /// Its colors' chroma times this: a screen's light is more vivid than its picture.
    pub gain: f64,
    /// The open clip's and the canvas's light changes over this many beats.
    pub fade_beats: f64,
    /// The lit card's light at this share of a screen's: a hint of its picture, not
    /// a glow.
    pub card: f64,
    /// The open clip's light at this share of a screen's.
    pub player: f64,
}

/// The translucent surfaces, lowest first: each floats higher, so it is
/// more nearly solid, its edge holds more light and it sits on a nearer shadow.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlassSurfaces {
    /// Window chrome, the Island, timelines.
    pub chrome: GlassSurface,
    /// Cards and panels.
    pub card: GlassSurface,
    /// What floats over content: a source's lens, pills, tips, toasts.
    pub popover: GlassSurface,
    /// What a control opens over everything: menus, Studio's popover, search.
    pub menu: GlassSurface,
}

impl GlassSurfaces {
    fn all(&self) -> [(&'static str, GlassSurface); 4] {
        [
            ("chrome", self.chrome),
            ("card", self.card),
            ("popover", self.popover),
            ("menu", self.menu),
        ]
    }
}

/// One surface's material.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlassSurface {
    /// Tint opacity over the blurred backdrop.
    pub alpha: f64,
    /// Blur radius, px.
    pub blur: f64,
    /// Its edge's light (the rim and the specular line) times this.
    pub edge: f64,
    /// Its near shadow: this share of the theme's `contact`.
    pub contact: f64,
}

/// Glass colors for one theme.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlassTheme {
    /// Tint color.
    pub tint: Color,
    /// The brightest what is behind it shows through, in linear light; 0 for as it is.
    pub behind: f64,
    /// The edge facing the light, white alpha.
    pub specular: f64,
    /// The far edge's reflection, white alpha.
    pub reflection: f64,
    /// The light the curved bezel gathers at the very edge, in linear light.
    pub sheen: f64,
    /// Edge hairline, white alpha.
    pub rim: f64,
    /// Sky light inside the rim.
    pub inner_glow: f64,
    /// How much of the cool light's color lights the rim, 0 (white) to 1.
    pub rim_light: f64,
    /// How far an edge near the pointer turns to its light, 0 to 1.
    pub pointer: f64,
    /// How far the glass under the pointer does.
    pub pointer_glow: f64,
    /// The pointer's light: white toward the accent by this much, 0 to 1.
    pub pointer_tint: f64,
    /// A picture's light round it at its edge, 0 to 1.
    pub bloom: f64,
    /// Shadow strength.
    pub shadow: f64,
    /// The near shadow's strength, 0 to 1.
    pub contact: f64,
    /// Shadow color.
    pub shadow_color: Color,
}

/// Drop shadow geometry, px.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowGeometry {
    /// Vertical offset.
    pub offset_y: f64,
    /// Blur radius.
    pub blur: f64,
    /// Spread (negative shrinks).
    pub spread: f64,
}

/// The overlay's light over a game. The overlay has no backdrop to
/// read, so its lenses are light: a clear navy body, a deep soft shadow so an edge
/// reads on a bright frame, and edges of light, brightest where they face the light
/// overhead. Strengths are 0 to 1 of white (or of the accent, for a halo).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverlayLight {
    /// The body at its foot: the night's navy over the game.
    pub body: f64,
    /// The body at its top: clearer, as lit glass is.
    pub body_top: f64,
    /// The hairline of light all round, at the top.
    pub edge: f64,
    /// The hairline at the foot.
    pub edge_low: f64,
    /// The specular line along the top, at its middle.
    pub specular: f64,
    /// The cool light inside the top.
    pub inner_glow: f64,
    /// The deep soft shadow under a lens.
    pub shadow: f64,
    /// How far that shadow reaches past the edge, px.
    pub shadow_reach: f64,
    /// A lit lens's halo, px past its edge.
    pub glow: f64,
    /// The halo at the edge, at its brightest.
    pub glow_strength: f64,
    /// The buffer ring's glass track.
    pub track: f64,
    /// The light along the ring's outer edge, at the top.
    pub ring_edge: f64,
    /// A beam's soft light, px each side of its core.
    pub beam_glow: f64,
    /// The glint's tail round the ring, turns.
    pub tail: f64,
    /// The light a thumbnail resolves out of, at its start.
    pub veil: f64,
    /// While the interact keys are held, what takes a click brightens this much, so
    /// it shows that it does.
    pub awake: f64,
    /// A lens under the pointer brightens this much.
    pub lift: f64,
    /// Its brightening, beats: constant tier.
    pub lift_beats: f64,
    /// The overlay page's live preview: each chip of its sample comes
    /// this long after the one before, beats, so each is seen and heard on its own.
    pub preview_beats: f64,
    /// A clicked lens dips to this scale and springs back (snappy).
    pub press: f64,
    /// The HUD's live light: its radius, px.
    pub spark: f64,
    /// A ring glyph's stroke (the HUD's, the buffer chip's), a share of the catch
    /// ring's.
    pub glyph_ring: f64,
    /// The HUD's ring breaks this much, at its two sides, while something needs a
    /// look, turns.
    pub gap: f64,
    /// What the overlay shows sits this far in from its display's edges, px, at any
    /// size. Its window reaches the edges: a streak sets off in this room,
    /// and a chip slides in through it.
    pub inset: f64,
    /// A lens's shadow falls this far below it, px.
    pub shadow_drop: f64,
    /// The ring's faint shade along it, a share of `shadow`.
    pub shade: f64,
    /// The cool light inside a lens's top: its ellipse, a share of the lens's width
    /// across and height down.
    pub inner_glow_size: [f64; 2],
    /// The light filling a lens: its tone turned this far toward white.
    pub fill_white: f64,
    /// A cool hairline: white turned this little toward the accent.
    pub edge_white: f64,
    /// The specular top line stops this share of the corner radius short of each
    /// corner.
    pub specular_inset: f64,
    /// The ring glint's head, a share of the ring's width.
    pub head: f64,
    /// The glint's tail: the accent turned this far toward white at the head...
    pub tail_white: f64,
    /// ...and less by this much at its end.
    pub tail_white_fall: f64,
    /// The tail is thinner by this share of the ring's width at its end.
    pub tail_taper: f64,
    /// A point of light: its middle and its core's edge, turned this far toward
    /// white.
    pub spark_white: [f64; 2],
    /// Where the core's whiteness ends, a share of the core.
    pub spark_core: f64,
    /// Its light at the core's edge and halfway out.
    pub spark_glow: [f64; 2],
    /// A quiet panel's body: the night's navy, flat.
    pub plate: f64,
    /// Its hairline, white, even all round.
    pub plate_edge: f64,
    /// Its edge in its tone while it says something.
    pub plate_tone: f64,
    /// A flat ring or dot in a tone (the HUD's): its strength.
    pub mark: f64,
    /// A chip's height, px: a pill.
    pub chip: f64,
    /// Inside a chip at each end, px.
    pub chip_pad: f64,
    /// A chip's glyph, px.
    pub chip_icon: f64,
    /// Between a chip's glyph, word and key, px.
    pub chip_gap: f64,
    /// A key's outlined cap: its hairline, white.
    pub cap_edge: f64,
    /// Its corner radius, px.
    pub cap_radius: f64,
    /// The HUD's disc, px.
    pub hud: f64,
    /// Its ring's radius, px.
    pub hud_ring: f64,
    /// Its ring's width, px.
    pub hud_line: f64,
    /// Its live light's radius, px.
    pub hud_dot: f64,
    /// The navy under a picture's foot, at the foot, so words on it read.
    pub scrim: f64,
}

/// Tooltips on icon-only controls.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tooltip {
    /// The pointer rests on a control this long before its tip shows, beats.
    pub delay_beats: f64,
    /// A tip gone less than this ago, beats: the next control's shows at once.
    pub warm_beats: f64,
    /// Its fade in, beats.
    pub fade_beats: f64,
    /// A setting's tip at its widest, px: its sentence wraps inside it.
    pub wrap: f64,
}

/// The tray's menu: Glint's own, in the overlay's light.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tray {
    /// The hand rests on Clips this long before its flyout opens, and on another
    /// entry this long before it closes, beats.
    pub flyout_beats: f64,
}

/// The welcome: a guide played over northern lights.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TourStage {
    /// Where the water starts, a share of the window's height from the top.
    pub horizon: f64,
    /// How strong the lights are where only words lie over them, and behind the copy of
    /// the app; 1 is as they are drawn.
    pub lights: [f64; 2],
    /// How far the view moves across them with each scene, in window heights.
    pub across: f64,
    /// A scene's words, px: the opening's, a question's and a step's.
    pub words: [f64; 3],
    /// The sentence under them, px.
    pub says: f64,
    /// A word rises this far as it comes, px.
    pub rise: f64,
    /// Over this long, beats.
    pub word_beats: f64,
    /// Each after the one before it, beats.
    pub word_step_beats: f64,
    /// The guide star's height, px.
    pub star: f64,
    /// How far its light reaches, px.
    pub star_glow: f64,
    /// How strong its light is, 0 to 1: at rest, and right behind it as it flies.
    pub star_light: [f64; 2],
    /// Its flight, beats.
    pub fly_beats: f64,
    /// How far its flight bows, a share of its length.
    pub bow: f64,
    /// Lights left along its flight, and beats between two of them.
    pub trail: usize,
    /// Beats between two of them.
    pub trail_beats: f64,
    /// Doing a step itself, it holds a press this long, drags this long, and types a
    /// letter this often, beats.
    pub press_beats: f64,
    /// Drags this long.
    pub drag_beats: f64,
    /// Types a letter this often.
    pub type_beats: f64,
    /// It calls the hand to a control this often, beats.
    pub call_beats: f64,
    /// It waits this long after it has done something, beats.
    pub dwell_beats: f64,
    /// And this long over the game, whose caught seconds stay gathered for it, beats.
    pub held_beats: f64,
    /// The made-up clip is written this long after the keys, beats.
    pub written_beats: f64,
    /// And exported over this long, beats.
    pub export_beats: f64,
    /// Where along the opening's frames the game comes from, a share of the width.
    pub now: f64,
    /// The words' note under the made-up game, px high and at most this wide.
    pub panel: [f64; 2],
    /// How wide it is in the app, px.
    pub note: f64,
    /// The lights stand alone this long between two chapters, beats.
    pub chapter_beats: f64,
    /// How dark the ground under it is, 0 to 1.
    pub ground: f64,
    /// An answer's card, px: wide and high.
    pub card: [f64; 2],
    /// The ring the answers write, its radius and width, px.
    pub ring: [f64; 2],
    /// Glint's mark in the last scene, its side, and the words' distance under its
    /// middle, px.
    pub mark: [f64; 2],
    /// How wide the made-up game's screen is, px: the overlay is read larger on it than
    /// on a real one.
    pub screen: f64,
    /// The switch that starts Glint with Windows, against one in System.
    pub switch: f64,
    /// The lights cover the window, or leave it, over this long, beats.
    pub cover_beats: f64,
    /// The lights' colors by scene, each from the night high above to the brightest:
    /// `void`, `deep`, `glow`, `veil`, `crest`.
    pub hues: [[Color; 5]; 6],
}

/// Studio's stage: how much of the content the canvas
/// takes while the sources are closed, and the handle they fold into.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudioStage {
    /// The canvas's share of the content's width and height, 0 to 1.
    pub stage: f64,
    /// The sources' handle on the canvas's foot, px wide: its glyph's row, then a
    /// short meter. The scenes follow.
    pub handle: f64,
    /// A named scene's segment in the handle, px wide; a scene without a
    /// name is a row wide, its number.
    pub scene: f64,
    /// The turn handle's stem above a selected source's top edge, px.
    pub turn_reach: f64,
    /// The turns the turn handle holds to and the keyboard steps by, degrees.
    pub turn_step: f64,
    /// How near a step the turn handle must come to hold to it, degrees.
    pub turn_snap: f64,
    /// Glint goes to the background: the canvas frosts over this long, beats.
    pub frost_in_beats: f64,
    /// Glint is back: the canvas clears this long, beats.
    pub frost_out_beats: f64,
    /// The canvas's edge is light: the room's two lights along it, at
    /// this share of the Island rim's light, 0 to 1.
    pub edge_light: f64,
    /// The canvas's light round it at this share of a screen's
    /// (`glass.<theme>.bloom`), 0 to 1: it sits between the Island and the sources,
    /// which it must not tint.
    pub light: f64,
    /// How far past the canvas's edge its light goes, px: wider than a screen's,
    /// so the room is lit softly rather than the canvas framed.
    pub light_reach: f64,
    /// A dragged source the snap takes glides onto its line on this, and off it
    /// when the hand pulls it free: a tiny spring, constant tier.
    pub snap_spring: SpringName,
}

/// Every slider's handle and the mixer's fader: a slim bar
/// that stands taller under the hand and taller still held; the mixer's lights
/// what it lets through and shows its gain in a tag only while dragged.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliderLook {
    /// How bright what the fader lets through is, 0 to 1, over the meter's track.
    pub reach: f64,
    /// The bar's width, px.
    pub bar_width: f64,
    /// Its height at rest, under the hand and held, px, each at least the last.
    pub bar: f64,
    /// Under the hand.
    pub bar_hover: f64,
    /// Held.
    pub bar_held: f64,
    /// The gain's tag: its height in lines of its text.
    pub tag_height: f64,
}

/// The Island: Glint's navigation, a glass capsule at the top
/// center, its rim lit by two turning lights and, on a
/// navigation, a comet.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Island {
    /// Px from the window's top.
    pub top: f64,
    /// Px, idle and open.
    pub height: f64,
    /// The pointer rests on it this long and it opens, beats.
    pub open_beats: f64,
    /// The pointer is away this long and it closes, beats.
    pub close_beats: f64,
    /// Its size between idle and open.
    pub spring: SpringName,
    /// The rim starts to light as the pointer comes this near, px, and is whole
    /// on it.
    pub reach: f64,
    /// The rim's light following the pointer.
    pub glow_spring: SpringName,
    /// One turn of the rim's lights on the ambient clock, beats.
    pub turn_beats: f64,
    /// The rim's line, px.
    pub rim: f64,
    /// The rim's soft outer light, px.
    pub glow: f64,
    /// The rim's light at its brightest, 0 to 1.
    pub strength: f64,
    /// The outer light where it meets the rim, 0 to 1.
    pub glow_strength: f64,
    /// The comet's peak light.
    pub comet: f64,
    /// Once round, beats.
    pub comet_beats: f64,
    /// The comet's tail, fraction of the rim.
    pub tail: f64,
    /// Night.
    pub dark: IslandTheme,
    /// Dawn.
    pub light: IslandTheme,
    /// The Island as a search.
    pub search: IslandSearch,
}

/// The Island as a search: one question over every place, setting, clip
/// and source.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandSearch {
    /// Its width at most, px.
    pub width: f64,
    /// The most it finds at once.
    pub rows: usize,
    /// It grows from the Island and back on this spring.
    pub spring: SpringName,
    /// The library's search grows from the Island and back on this
    /// one, with next to no overshoot.
    pub seek_spring: SpringName,
}

impl Island {
    /// The strip along the window's top it floats in, px: its height with its gap
    /// above and below.
    pub fn strip(&self) -> f64 {
        self.height + 2.0 * self.top
    }
}

/// The Island's two rim lights in one theme.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandTheme {
    /// The warm light.
    pub warm: Color,
    /// The cool light, opposite it.
    pub cool: Color,
    /// The warm light mixed into the comet's white, 0 to 1.
    pub comet_tint: f64,
}

/// The sky's lights: three soft fields over the gradient, each
/// breathing out and back once per drift. Both renderers draw the same math
/// (`glint_ui::sky`). Places and sizes are fractions of the window's width and height.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sky {
    /// One breath, out and back, seconds (ambient).
    pub drift_seconds: f64,
    /// How far a light moves either way: across and down.
    pub drift: [f64; 2],
    /// How much a light grows at the far end of its breath, a share of its size.
    pub breathe: f64,
    /// The most often the sky alone redraws, per second.
    pub ambient_fps: f64,
    /// The lights: cool, warm, pearl (their colors are the palette's `lights`).
    pub lights: [SkyLight; 3],
    /// In Studio, the hues the canvas lends the lights.
    pub ambient: SkyAmbient,
}

/// In Studio, each light takes its hue from the part of the canvas nearest it, as a
/// screen's backlight does. It keeps its own lightness.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyAmbient {
    /// The part of the canvas a light reads: a share of its width and height.
    pub zone: f64,
    /// Points read across and down in that part.
    pub samples: u32,
    /// How much of its color a light takes where pictures cover its part, 0 to 1.
    pub share: f64,
    /// The picture's chroma times this.
    pub gain: f64,
    /// The OKLab chroma a lent hue is held to.
    pub chroma: f64,
    /// A change smaller than this (in OKLab a, b or share) is not followed.
    pub still: f64,
    /// How often the canvas is read, beats.
    pub every_beats: f64,
    /// How long the lights take to change, beats.
    pub fade_beats: f64,
    /// The change's easing.
    pub easing: EasingName,
}

/// One of the sky's lights.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyLight {
    /// Its center at rest: across and down.
    pub at: [f64; 2],
    /// Where it has fallen to about an eighth: across and down.
    pub size: [f64; 2],
    /// Where in its breath it starts, radians.
    pub phase: f64,
}

/// Corner shapes: soft lenses.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// A part inside a control (a chosen segment), px.
    pub radius_xs: f64,
    /// Controls, inputs and rows, px.
    pub radius_sm: f64,
    /// Cards, tiles, toasts and keycaps, px.
    pub radius_md: f64,
    /// Menus, and the player: a lens holding a picture, px.
    pub radius_lg: f64,
    /// Panels and sheets: the glass that holds the rest, px.
    pub radius_lens: f64,
    /// Studio's canvas: the recording's own frame, px.
    pub radius_canvas: f64,
}

// ---- sound ---------------------------------------------------------------------------------

/// Sound synthesis and check limits.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sfx {
    /// Samples per second.
    pub sample_rate: u32,
    /// Longest cue, ms.
    pub max_ms: f64,
    /// Highest sample level, dBFS.
    pub peak_dbfs: f64,
    /// First and last samples must be below this, dBFS.
    pub edge_dbfs: f64,
    /// Largest allowed mean.
    pub dc_max: f64,
    /// Loudest minus quietest cue, dB.
    pub loudness_spread_db: f64,
    /// Fade at both ends, ms.
    pub fade_ms: f64,
    /// Cues by event name.
    pub cue: BTreeMap<String, Cue>,
}

/// One sound cue: tones and noise bursts mixed.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    /// Output gain, dB.
    pub gain_db: f64,
    /// Glassy tones.
    #[serde(default)]
    pub tones: Vec<Tone>,
    /// Filtered noise bursts.
    #[serde(default)]
    pub noises: Vec<Noise>,
}

/// A glassy tone: sine partials with an exponential decay.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tone {
    /// Pitch above the key's tonic.
    pub semitones: i32,
    /// Octave of the tonic (4 holds A4 = 440 Hz).
    pub octave: i32,
    /// Start, in beats.
    pub onset_beats: f64,
    /// Rise time, ms (click prevention, not rhythm).
    pub attack_ms: f64,
    /// Time to fall 60 dB, in beats.
    pub decay_beats: f64,
    /// Pitch glide over the decay, cents.
    #[serde(default)]
    pub glide_cents: f64,
    /// `[frequency ratio, gain]` pairs.
    pub partials: Vec<[f64; 2]>,
}

/// A band-passed noise burst.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Noise {
    /// Band center, Hz.
    pub center_hz: f64,
    /// Band-pass Q.
    pub q: f64,
    /// Start, in beats.
    pub onset_beats: f64,
    /// Rise time, ms.
    pub attack_ms: f64,
    /// Time to fall 60 dB, in beats.
    pub decay_beats: f64,
    /// Linear gain.
    pub gain: f64,
}

// ---- hot reload --------------------------------------------------------------------------

/// Watches a tokens file for edits. Polled by the caller (once a frame is fine); it
/// only touches the file system once per `interval`, so it costs nothing between
/// polls and needs no thread or timer.
#[derive(Debug)]
pub struct TokenWatcher {
    path: PathBuf,
    interval: Duration,
    last_check: Option<Timestamp>,
    last_modified: Option<SystemTime>,
}

impl TokenWatcher {
    /// Watches `path`, checking at most once per `interval`.
    pub fn new(path: PathBuf, interval: Duration) -> Self {
        let last_modified = modified(&path);
        Self {
            path,
            interval,
            last_check: None,
            last_modified,
        }
    }

    /// The watched file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns new tokens if the file changed since the last poll. An invalid edit
    /// returns the error once; keep the previous tokens in that case.
    pub fn poll(&mut self, now: Timestamp) -> Option<Result<Tokens, TokenError>> {
        if let Some(last) = self.last_check
            && now.saturating_since(last) < self.interval
        {
            return None;
        }
        self.last_check = Some(now);
        let current = modified(&self.path);
        if current == self.last_modified {
            return None;
        }
        self.last_modified = current;
        Some(Tokens::load(&self.path))
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok() // edge: dev hot reload polls the file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_tokens_are_valid() {
        let tokens = Tokens::parse(BUILTIN).unwrap_or_else(|error| panic!("{error}"));
        assert!(tokens.problems().is_empty());
    }

    #[test]
    fn tempo_retimes_beats_and_springs() {
        let mut tokens = Tokens::builtin();
        assert_eq!(tokens.beats(1.0), Duration::from_millis(500));
        let before = tokens.spring(SpringName::Smooth);
        tokens.rhythm.bpm = 240.0;
        assert_eq!(tokens.beats(1.0), Duration::from_millis(250));
        let after = tokens.spring(SpringName::Smooth);
        assert!((after.settle_secs() - before.settle_secs() / 2.0).abs() < 1e-9);
        assert!((after.overshoot() - before.overshoot()).abs() < 1e-12);
    }

    #[test]
    fn spring_math_matches_the_comments_in_tokens_toml() {
        let tokens = Tokens::builtin();
        let snappy = tokens.spring(SpringName::Snappy);
        assert!((snappy.damping_ratio() - 0.778).abs() < 0.001);
        assert!(snappy.overshoot() < 0.03);
        let gentle = tokens.spring(SpringName::Gentle);
        assert!(gentle.overshoot() > 0.1 && gentle.overshoot() < 0.15);
    }

    #[test]
    fn an_overshooting_spring_is_rejected() {
        let mut tokens = Tokens::builtin();
        tokens.springs.snappy.damping = 20.0;
        let problems = tokens.problems();
        assert!(
            problems
                .iter()
                .any(|p| p.contains("springs.snappy overshoots")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_menu_brighter_than_the_card_under_it_is_rejected() {
        // Floating higher reads by shadow and edge, never by being clearer.
        let mut tokens = Tokens::builtin();
        tokens.glass.surface.menu.contact = 0.0;
        tokens.glass.surface.menu.alpha = 0.3;
        let problems = tokens.problems();
        assert!(
            problems.iter().any(|p| p.contains("glass.surface.menu")),
            "{problems:?}"
        );
    }

    #[test]
    fn unknown_keys_and_bad_colors_are_rejected() {
        let text = BUILTIN.replace("[rhythm]\n", "[rhythm]\ntempo = 3\n");
        assert!(matches!(Tokens::parse(&text), Err(TokenError::Parse(_))));
        let text = BUILTIN.replace("bg = \"#0C101B\"", "bg = \"navy\"");
        assert_ne!(text, BUILTIN, "the bad color must reach the parser");
        assert!(matches!(Tokens::parse(&text), Err(TokenError::Parse(_))));
    }

    #[test]
    fn low_contrast_is_rejected() {
        let mut tokens = Tokens::builtin();
        tokens.color.dark.text_primary = tokens.color.dark.bg;
        assert!(
            tokens
                .problems()
                .iter()
                .any(|p| p.contains("primary text contrast"))
        );
        // The old camera-off wash (a quarter-strength fill) lets a bright frame through.
        let mut tokens = Tokens::builtin();
        tokens.look.scrim = 0.24;
        assert!(
            tokens
                .problems()
                .iter()
                .any(|p| p.contains("look.scrim over"))
        );
    }

    #[test]
    fn stagger_is_capped() {
        let stagger = Stagger {
            item_beats: 0.0625,
            cap_beats: 1.0,
        };
        assert_eq!(stagger.delay_beats(3, 5), 0.1875);
        // 100 items would need 6.2 beats; compressed to the cap instead.
        assert!((stagger.delay_beats(99, 100) - 1.0).abs() < 1e-12);
        assert_eq!(stagger.delay_beats(0, 1), 0.0);
    }

    #[test]
    fn easing_hits_its_endpoints_and_is_monotonic_for_standard() {
        let tokens = Tokens::builtin();
        let curve = tokens.ease(EasingName::Standard);
        assert!(curve.ease(0.0).abs() < 1e-6);
        assert!((curve.ease(1.0) - 1.0).abs() < 1e-6);
        let mut last = 0.0;
        for i in 1..=100 {
            let v = curve.ease(f64::from(i) / 100.0);
            assert!(v >= last - 1e-9);
            last = v;
        }
        assert!((tokens.ease(EasingName::Linear).ease(0.3) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn key_gives_concert_pitch() {
        let a = PitchClass(9);
        assert!((a.frequency(4, 0.0) - 440.0).abs() < 1e-9);
        let d = Tokens::builtin().rhythm.key;
        assert!((d.frequency(5, 0.0) - 587.329_535_6).abs() < 1e-6);
    }

    #[test]
    fn watcher_reloads_valid_edits_and_reports_bad_ones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokens.toml");
        std::fs::write(&path, BUILTIN).unwrap();
        let mut watcher = TokenWatcher::new(path.clone(), Duration::from_millis(250));
        let t0 = Timestamp::ZERO;
        assert!(watcher.poll(t0).is_none(), "unchanged file");

        std::fs::write(&path, BUILTIN.replacen("bpm = 120 ", "bpm = 140 ", 1)).unwrap();
        bump_mtime(&path);
        // Within the interval nothing is read.
        assert!(watcher.poll(t0 + Duration::from_millis(100)).is_none());
        let reloaded = watcher
            .poll(t0 + Duration::from_millis(300))
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.rhythm.bpm, 140.0);

        std::fs::write(&path, "not toml [").unwrap();
        bump_mtime(&path);
        assert!(
            watcher
                .poll(t0 + Duration::from_millis(600))
                .unwrap()
                .is_err()
        );
        assert!(
            watcher.poll(t0 + Duration::from_millis(900)).is_none(),
            "reported once"
        );
    }

    /// File systems with coarse timestamps can give two quick writes the same mtime.
    fn bump_mtime(path: &Path) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        let later = SystemTime::now() + Duration::from_secs(2 + rand_offset());
        file.set_modified(later).unwrap();
    }

    fn rand_offset() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    }
}
