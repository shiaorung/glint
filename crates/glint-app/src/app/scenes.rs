//! Studio's scenes: showing one and adding one from the handle,
//! the pill that glides to the scene shown, and the shown scene's popover: its name
//! typed in place, its place in the row, and removing it.

use glint_core::clock::Timestamp;
use glint_core::tokens::{SpringName, Tokens};

use super::{App, Cmd, Key, Mods, Popover, cue};
use crate::studio::{Edit, SCENE_NAME_MAX, Studio};

/// The shown scene's name being typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameDraft {
    /// The scene's id: the same scene wherever it moves in the row.
    pub id: u32,
    /// Its name before typing began.
    pub before: String,
    /// Nothing typed yet: the name shows chosen, and the first key replaces it.
    pub fresh: bool,
}

impl App {
    /// A press on a scene's segment: another scene shows; the one already shown
    /// opens its popover, its name ready to be typed over.
    pub(super) fn scene_pressed(
        &mut self,
        index: usize,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        if self.studio.profile.shown_index() == Some(index) {
            self.popover = Some(Popover::Scene);
            self.start_name();
            return vec![Cmd::Cue(cue::SELECT)];
        }
        self.show_scene(index, now, tokens)
    }

    /// Shows the scene at `index`: the pill glides to it and the
    /// service switches the picture hot. Words being typed are kept first: they are
    /// the scene's that showed.
    fn show_scene(&mut self, index: usize, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        self.go_to_scene(|studio| studio.show_scene(index), now, tokens)
    }

    /// Adds a copy of the scene shown after it, and shows it.
    pub(super) fn add_scene(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        self.go_to_scene(Studio::add_scene, now, tokens)
    }

    /// Words being typed are kept, then `change` shows another scene: the pill
    /// glides to it, the popover closes and the service switches the picture hot.
    fn go_to_scene(
        &mut self,
        change: impl FnOnce(&mut Studio) -> Edit,
        now: Timestamp,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let was = self.studio.profile.shown_index();
        let mut out = self.commit_words(now);
        let edit = change(&mut self.studio);
        if edit == Edit::None {
            return out;
        }
        self.scene_moved(was, tokens.motion.scenes.spring, now, tokens);
        self.popover = None;
        out.extend(self.send_profile(edit, now));
        out.push(Cmd::Cue(cue::SELECT));
        out
    }

    /// Moves the shown scene a place `later` or earlier in the row; the pill goes
    /// with it, and its popover stays open on it.
    pub(super) fn move_shown(&mut self, later: bool, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        let Some(was) = self.studio.profile.shown_index() else {
            return Vec::new();
        };
        let edit = self.studio.move_scene(was, later);
        if edit == Edit::None {
            return Vec::new();
        }
        self.scene_moved(Some(was), tokens.motion.scenes.spring, now, tokens);
        self.send_profile(edit, now)
    }

    /// Removes the shown scene, but the last one: the one after it shows (the
    /// picture changes), and its popover closes. Undo brings it back.
    pub(super) fn remove_shown(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(index) = self.studio.profile.shown_index() else {
            return Vec::new();
        };
        let edit = self.studio.remove_scene(index);
        if edit == Edit::None {
            return Vec::new();
        }
        self.scene_pill.stop();
        self.popover = None;
        let mut out = self.send_profile(edit, now);
        out.push(Cmd::Cue(cue::SELECT));
        out
    }

    /// The pill sets off from scene `was` toward the scene that shows now, on
    /// `spring`.
    pub(super) fn scene_moved(
        &mut self,
        was: Option<usize>,
        spring: SpringName,
        now: Timestamp,
        tokens: &Tokens,
    ) {
        let to = self.studio.profile.shown_index();
        match (was, to) {
            (Some(was), Some(to)) if was != to => {
                self.scene_pill
                    .go(was as f64, to as f64, now, spring, tokens, self.reduced);
            }
            _ => self.scene_pill.stop(),
        }
    }

    /// The service's profiles came: a scene stepped to by a hotkey in the same game
    /// glides there on the faster spring; another game's scenes are
    /// other places, so the pill is there at once.
    pub(super) fn scene_stepped(
        &mut self,
        exe: &str,
        was: Option<usize>,
        now: Timestamp,
        tokens: &Tokens,
    ) {
        if self.studio.profile.exe != exe {
            self.scene_pill.stop();
        } else if self.studio.profile.shown_index() != was {
            self.scene_moved(was, tokens.motion.scenes.keyboard, now, tokens);
        }
    }

    /// Starts typing the shown scene's name, chosen.
    pub(super) fn start_name(&mut self) {
        let Some(scene) = self.studio.profile.shown() else {
            return;
        };
        self.scene_name = Some(NameDraft {
            id: scene.id,
            before: scene.name.clone(),
            fresh: true,
        });
    }

    /// The typed name's scene, while it is still there.
    fn name_scene(&mut self) -> Option<&mut String> {
        let id = self.scene_name.as_ref()?.id;
        self.studio
            .profile
            .scenes
            .iter_mut()
            .find(|s| s.id == id)
            .map(|s| &mut s.name)
    }

    /// Text typed into the name, if it is being typed: the first replaces it. One
    /// line, kept to [`SCENE_NAME_MAX`] characters.
    pub(super) fn name_typed(&mut self, text: &str) -> bool {
        let Some(fresh) = self.scene_name.as_ref().map(|d| d.fresh) else {
            return false;
        };
        let printable: String = text.chars().filter(|c| !c.is_control()).collect();
        if printable.is_empty() {
            return true;
        }
        if let Some(name) = self.name_scene() {
            if fresh {
                name.clear();
            }
            let room = SCENE_NAME_MAX.saturating_sub(name.chars().count());
            name.extend(printable.chars().take(room));
        }
        if let Some(d) = &mut self.scene_name {
            d.fresh = false;
        }
        true
    }

    /// The keys that edit a name being typed: Backspace, Enter to keep it, Escape to
    /// put back what was there. Every other key waits, but Ctrl's shortcuts.
    pub(super) fn name_key(&mut self, key: Key, mods: Mods, now: Timestamp) -> Option<Vec<Cmd>> {
        let fresh = self.scene_name.as_ref()?.fresh;
        match key {
            Key::Backspace => {
                if let Some(name) = self.name_scene() {
                    if fresh {
                        name.clear();
                    } else {
                        name.pop();
                    }
                }
                if let Some(d) = &mut self.scene_name {
                    d.fresh = false;
                }
                Some(Vec::new())
            }
            Key::Enter => {
                self.popover = None;
                Some(self.commit_name(now))
            }
            Key::Escape => {
                self.cancel_name();
                self.popover = None;
                Some(Vec::new())
            }
            // Tab goes on to the popover's other controls, keeping it.
            _ if mods.ctrl || key == Key::Tab => None,
            _ => Some(Vec::new()),
        }
    }

    /// Keeps the typed name, as one step. Typed away to nothing, the scene shows
    /// its number again.
    pub(super) fn commit_name(&mut self, now: Timestamp) -> Vec<Cmd> {
        let Some(draft) = self.scene_name.take() else {
            return Vec::new();
        };
        let Some(index) = self
            .studio
            .profile
            .scenes
            .iter()
            .position(|s| s.id == draft.id)
        else {
            return Vec::new();
        };
        let typed = std::mem::replace(&mut self.studio.profile.scenes[index].name, draft.before);
        let edit = self.studio.rename_scene(index, &typed);
        self.send_profile(edit, now)
    }

    /// Puts back the name as it was before typing.
    pub(super) fn cancel_name(&mut self) {
        let Some(draft) = self.scene_name.take() else {
            return;
        };
        if let Some(scene) = self
            .studio
            .profile
            .scenes
            .iter_mut()
            .find(|s| s.id == draft.id)
        {
            scene.name = draft.before;
        }
    }
}
