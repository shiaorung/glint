//! Slideshow sources on the Studio canvas. Each folder is listed
//! once by the shell. Only the picture shown and the next are loaded; the rest are
//! let go. A show runs on this app's clock from when it first showed here, by the
//! schedule the service runs ([`Source::slide_at`]); a new pace goes on from the
//! picture shown.

use std::collections::BTreeSet;
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::scene::{Kind, ShowClock, SlideAt, Source};
use glint_ui::scene::Picture;

use super::{App, Cmd, Tab};

/// A slideshow at a moment, as the canvas draws it.
#[derive(Clone, Copy, Debug)]
pub struct SlideView<'a> {
    /// The picture shown, once loaded.
    pub shown: Option<&'a Picture>,
    /// The picture after it, once loaded.
    pub next: Option<&'a Picture>,
    /// How far the fade into the next has gone: 0 before it starts, toward 1.
    pub fade: f32,
}

impl App {
    /// Where a slideshow source is at `now`, with its pictures' paths: once its folder
    /// is listed and its show has started here.
    fn slide_at(&self, source: &Source, now: Timestamp) -> Option<(SlideAt, &[String])> {
        let key = source.slides_key()?;
        let files = self.slide_lists.get(&source.path)?.as_ref()?;
        let (clock, _) = self.show_clocks.get(&key)?;
        let at = source.slide_at(clock.elapsed(now, &source.slides), files.len())?;
        Some((at, files))
    }

    /// The pictures a slideshow source shows at `now`, for the canvas.
    pub fn slide_view(&self, source: &Source, now: Timestamp) -> Option<SlideView<'_>> {
        let (at, files) = self.slide_at(source, now)?;
        let picture = |i: usize| self.images.get(&files[i]).and_then(Option::as_ref);
        Some(SlideView {
            shown: picture(at.shown),
            next: picture(at.next),
            fade: at.fade,
        })
    }

    /// Where each slideshow on the canvas is at `now`, while Studio shows with someone
    /// here: alt-tabbed away (to a game), a show is not drawn on, as the meters are
    /// not.
    fn shows_at(&self, now: Timestamp) -> impl Iterator<Item = SlideAt> + '_ {
        let here = self.tab == Tab::Studio && self.first_run.is_none() && self.focused;
        self.studio
            .profile
            .sources()
            .iter()
            .filter(move |s| here && s.kind == Kind::Slideshow)
            .filter_map(move |s| self.slide_at(s, now).map(|(at, _)| at))
    }

    /// Whether a slideshow on the canvas is fading at `now`.
    pub(super) fn slides_fading(&self, now: Timestamp) -> bool {
        self.shows_at(now).any(|at| at.due == Some(Duration::ZERO))
    }

    /// How long from `now` until a slideshow on the canvas changes, if one will: the
    /// shell draws then, though nothing else moves.
    pub fn slides_due(&self, now: Timestamp) -> Option<Duration> {
        self.shows_at(now).filter_map(|at| at.due).min()
    }

    /// Lists each slideshow folder not yet listed, starts each show not started (and
    /// re-paces each whose pace changed), asks for the pictures shown and next (and
    /// the folder's first, until the canvas knows its shape), and lets go of every
    /// picture no show or image needs. Two slideshows of one folder are one show,
    /// at the first's pace, as in the service.
    pub(super) fn want_slides(&mut self, now: Timestamp) -> Vec<Cmd> {
        let shows: Vec<&Source> = self
            .studio
            .profile
            .sources()
            .iter()
            .filter(|s| s.slides_key().is_some())
            .collect();
        let folders: BTreeSet<&str> = shows.iter().map(|s| s.path.as_str()).collect();
        let keys: BTreeSet<String> = shows.iter().filter_map(|s| s.slides_key()).collect();
        self.slide_lists
            .retain(|folder, _| folders.contains(folder.as_str()));
        self.show_clocks.retain(|key, _| keys.contains(key));
        self.studio.shows.retain(|key, _| keys.contains(key));
        let mut out = Vec::new();
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        let mut done: BTreeSet<String> = BTreeSet::new();
        for source in shows {
            let Some(key) = source.slides_key().filter(|k| done.insert(k.clone())) else {
                continue;
            };
            let Some(listed) = self.slide_lists.get(&source.path) else {
                self.slide_lists.insert(source.path.clone(), None);
                out.push(Cmd::ListSlides(source.path.clone()));
                continue;
            };
            let Some(files) = listed.as_ref().filter(|f| !f.is_empty()) else {
                continue;
            };
            let clock = match self.show_clocks.get(&key) {
                Some((clock, was)) if *was != source.slides => clock.repaced(now, was),
                Some((clock, _)) => *clock,
                None => ShowClock::new(now),
            };
            self.show_clocks
                .insert(key.clone(), (clock, source.slides.clone()));
            let count = files.len();
            if let Some(at) = source.slide_at(clock.elapsed(now, &source.slides), count) {
                wanted.insert(files[at.shown].clone());
                wanted.insert(files[at.next].clone());
            }
            // The folder's first picture sets the canvas's shape, as in the service.
            if !self.studio.shows.contains_key(&key) {
                let path = &files[0];
                match self.images.get(path) {
                    Some(Some(p)) => {
                        self.studio
                            .shows
                            .insert(key, (p.width.max(1), p.height.max(1)));
                    }
                    _ => {
                        wanted.insert(path.clone());
                    }
                }
            }
        }
        let images: BTreeSet<&str> = self
            .studio
            .profile
            .sources()
            .iter()
            .filter(|s| s.kind == Kind::Image)
            .map(|s| s.path.as_str())
            .collect();
        let needed = |path: &String| wanted.contains(path) || images.contains(path.as_str());
        self.images.retain(|path, _| needed(path));
        self.studio.images.retain(|path, _| needed(path));
        for path in wanted {
            if !self.images.contains_key(&path) {
                self.images.insert(path.clone(), None);
                out.push(Cmd::LoadImage(path));
            }
        }
        out
    }

    /// A folder listed: its show starts on the next look.
    pub(super) fn slides_listed(&mut self, folder: &str, files: Vec<String>) {
        if let Some(slot) = self.slide_lists.get_mut(folder) {
            *slot = Some(files);
        }
    }

    /// A picture that could not be read leaves every show, as in the service.
    pub(super) fn slide_unread(&mut self, path: &str) {
        for files in self.slide_lists.values_mut().flatten() {
            files.retain(|f| f != path);
        }
    }
}
