//! Which controls can act now. A disabled control is shown,
//! faded, where it would be: it takes no hover (no wash, no lift), refuses a press
//! or Enter with the failed cue and lets nothing under it act, and the keys pass
//! it by. Its tip still names it. The views fade what this rule says cannot act,
//! and the app keeps the hand and the keys off it, so the two never disagree.
//!
//! Something that can act but does not apply now (a muted track's volume, the
//! Island's way of opening with no Island, a readout of what is not running) is
//! inactive instead: whole, in secondary ink, and it takes the hand as ever.
//!
//! Pure: the app's state and a control in, a yes or no out.

use glint_core::edits::{Piece, SPEED_MAX, SPEED_MIN, TRANSITION_LENGTHS};
use glint_core::tokens::Tokens;
use glint_ui::scene::Ink;

use crate::app::offer::Update;
use crate::app::{App, FirstRun, Tab};
use crate::editor::{Editor, Sending, Tool};
use crate::view::Target;

/// How a control, or what it sets, reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reads {
    /// It acts and applies.
    #[default]
    Live,
    /// It acts but does not apply now: whole, in secondary ink.
    Inactive,
    /// It cannot act: faded whole.
    Disabled,
}

impl Reads {
    /// Live, or else `otherwise`.
    pub fn unless(live: bool, otherwise: Self) -> Self {
        if live { Self::Live } else { otherwise }
    }

    /// The ink and strength of something drawn in `ink` while live.
    pub fn ink(self, ink: Ink, tokens: &Tokens) -> (Ink, f64) {
        match self {
            Self::Live => (ink, 1.0),
            Self::Inactive => (Ink::Secondary, 1.0),
            Self::Disabled => (ink, tokens.look.disabled),
        }
    }
}

/// Whether `target` can act now. A control not named here always can.
pub fn can(app: &App, target: Target) -> bool {
    let editor = || app.editor.as_ref().filter(|_| app.tab == Tab::Clips);
    let held = || editor().is_some_and(Editor::exporting);
    // The clip's saved edits cannot be read: nothing changes them.
    let locked = || editor().is_some_and(|e| e.locked);
    match target {
        Target::Tool(Tool::Undo) => editor().is_some_and(|e| e.history.can_undo()),
        Target::Tool(Tool::Redo) => editor().is_some_and(|e| e.history.can_redo()),
        // A picture that fills 16:9 already has nothing to stretch.
        Target::Tool(Tool::Scale) => !locked() && editor().is_some_and(Editor::scales),
        Target::Tool(tool) => tool == Tool::Snap || !locked(),
        Target::PieceSpeed(faster) => piece(app).is_some_and(|p| {
            if faster {
                p.speed() < u64::from(SPEED_MAX)
            } else {
                p.speed() > u64::from(SPEED_MIN)
            }
        }),
        // A camera that is off has nothing to write.
        Target::SeparateFile => app.config.webcam.enabled,
        // At recorded speed there is no pitch to keep.
        Target::PiecePitch => piece(app).is_some_and(|p| !p.is_recorded_speed()),
        Target::TitleSize(bigger) => title_steps(app, bigger),
        Target::TransitionLength(longer) => editor()
            .and_then(|e| e.knob.and_then(|k| e.transition(k)))
            .is_some_and(|t| {
                if longer {
                    TRANSITION_LENGTHS.last().is_some_and(|last| t.us < *last)
                } else {
                    TRANSITION_LENGTHS
                        .first()
                        .is_some_and(|first| t.us > *first)
                }
            }),
        // While a render runs, only its own place stays: a press there stops it.
        Target::RenderTo(n) => {
            let chosen = app.destination().map_or(0, |i| i + 1);
            app.destination_open(n) && (!held() || n == chosen)
        }
        Target::Cap(c) => !held() && app.destination().is_some_and(|d| app.cap_fits(d, c)),
        // The export page's settings: a format the machine makes; the
        // size, rate and quality once it is not the clip's own, the quality only
        // where no cap sets the bitrate.
        Target::OutFormat(c) => !held() && app.formats().contains(&c),
        Target::OutSize(_) | Target::OutRate(_) => !held() && app.output.codec.is_some(),
        Target::OutQuality(_) => !held() && app.output.codec.is_some() && !app.capped(),
        Target::Aspect(_) | Target::Uncrop => {
            let shape = match target {
                Target::Aspect(a) => Some(a),
                _ => None,
            };
            !held() && !locked() && app.locked_shape().is_none_or(|l| Some(l) == shape)
        }
        Target::Webcam => {
            !held() && !locked() && editor().is_some_and(|e| e.webcam_frame.is_some())
        }
        Target::Export => {
            let chosen = app.destination().map_or(0, |i| i + 1);
            held() || app.destination_fits(chosen)
        }
        Target::Send => editor().is_some() && app.sending() != Some(Sending::Running),
        Target::Reorder(forward) => {
            let [up, down, _] = crate::studio_view::tools_live(app);
            if forward { up } else { down }
        }
        Target::MoveScene(later) => {
            let [earlier, after, _] = crate::studio_view::scene_tools_live(app);
            if later { after } else { earlier }
        }
        Target::RemoveScene => crate::studio_view::scene_tools_live(app)[2],
        Target::Dial(dial, _) => dial.live(&app.config),
        Target::Length(crate::system::AFTER_LENGTH) => app.config.save.after,
        // The overlay's settings, while it is off.
        Target::Hud
        | Target::Orbit
        | Target::InteractKeys
        | Target::Knob(..)
        | Target::Event(_)
        | Target::Corner(_) => app.overlay.enabled,
        // Convergence: the orbit always has it.
        Target::Convergence => app.overlay.enabled && !app.overlay.orbit,
        // The overlay's play button: it plays on the overlay, through the service.
        Target::PlayOverlay => app.overlay.enabled && app.connected,
        // The welcome's check, while another program holds the keys it would keep.
        Target::Confirm => app.first_run != Some(FirstRun::Hotkey) || !app.save_keys_taken(),
        // An update, once it breaks into nothing; one that is coming can be left.
        Target::Update => matches!(app.offer.update, Update::Coming(_)) || !app.update_waits(),
        // Saving, while nothing holds the last moments.
        Target::Ring => app.connected,
        // Starting with Windows, until Windows says whether it does.
        Target::Startup => app.system.startup.is_some(),
        _ => true,
    }
}

/// The selected piece, with the editor open.
fn piece(app: &App) -> Option<Piece> {
    let e = app.editor.as_ref()?;
    e.edits().pieces.get(e.selection()?).copied()
}

/// Whether the title being sized (one being made, else the selected one) can step
/// `bigger` or smaller.
fn title_steps(app: &App, bigger: bool) -> bool {
    let Some(e) = app.editor.as_ref() else {
        return false;
    };
    let title = match &e.drafting {
        Some(d) if d.index.is_none() => Some(&d.title),
        Some(d) => d.index.and_then(|i| e.edits().titles.get(i)),
        None => e.title_selection().and_then(|i| e.edits().titles.get(i)),
    };
    title.is_some_and(|t| t.step_size(bigger) != t.size)
}
