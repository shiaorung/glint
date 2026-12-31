//! The guide's note: a step's words, with the chapters and the buttons. Under the
//! made-up game it lies across the window's foot; in the app it is small, stands beside
//! what it speaks of, and covers none of it. Pure.

use glint_core::tokens::Tokens;
use glint_ui::scene::Rect;

use super::steps::Chapter;

/// Where the note's parts are, window px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Note {
    /// All of it.
    pub rect: Rect,
    /// Its words, and the sentence under them.
    pub words: Rect,
    /// The save keys, in it.
    pub keys: Rect,
    /// Back, and the button that goes on.
    pub buttons: [Rect; 2],
    /// The way out of the guide.
    pub skip: Rect,
    /// Where the star waits: by the words.
    pub star: (f64, f64),
    /// It lies across the foot, its chapters by their names.
    pub wide: bool,
}

impl Note {
    /// It across the foot of a window `size` big.
    pub fn wide(size: (f64, f64), tokens: &Tokens) -> Self {
        let (t, l, s) = (&tokens.tour, &tokens.layout, &tokens.space);
        let [h, most] = t.panel;
        let w = most.min(size.0 - 2.0 * s.xl);
        let rect = Rect::new((size.0 - w) / 2.0, size.1 - s.lg - h, w, h);
        let words_h = (t.words[2] + t.says) * tokens.type_.line + s.xs;
        // Under the chapters' row.
        let (top, room) = (rect.y + s.md + l.row, h - 2.0 * s.md - l.row);
        let star = t.star + s.md;
        let words = Rect::new(
            rect.x + s.xl + star,
            top + (room - words_h) / 2.0,
            w - 2.0 * s.xl - star - 2.0 * l.step_button - s.sm - s.lg,
            words_h,
        );
        let keys_w = 2.0 * l.step_button;
        let y = words.y + (words_h - l.row) / 2.0;
        Self {
            rect,
            words,
            keys: Rect::new(words.x + words.w - keys_w, top, keys_w, room),
            buttons: buttons(rect.x + w - s.xl, y, tokens),
            // At the end of the chapters' row, over the button that goes on.
            skip: Rect::new(
                rect.x + w - s.xl - l.step_button,
                rect.y + s.sm - s.xs / 2.0,
                l.step_button,
                l.row,
            ),
            star: (rect.x + s.xl + t.star / 2.0, words.y + words_h / 2.0),
            wide: true,
        }
    }

    /// How big the small one is.
    pub fn size(tokens: &Tokens) -> (f64, f64) {
        let s = &tokens.space;
        let words = small_words(tokens);
        let h = s.md + s.lg + s.sm + words + s.md + tokens.layout.row + s.lg;
        (tokens.tour.note, h)
    }

    /// The small one, its top left corner at `at`.
    pub fn small(at: (f64, f64), tokens: &Tokens) -> Self {
        let s = &tokens.space;
        let (w, h) = Self::size(tokens);
        let rect = Rect::new(at.0, at.1, w, h);
        let words = Rect::new(
            at.0 + s.lg,
            at.1 + s.md + s.lg + s.sm,
            w - 2.0 * s.lg,
            small_words(tokens),
        );
        let l = &tokens.layout;
        let y = words.y + words.h + s.md;
        Self {
            rect,
            words,
            keys: Rect::default(),
            buttons: buttons(at.0 + w - s.lg, y, tokens),
            // Its word under the others'.
            skip: Rect::new(at.0 + s.xs, y, l.step_button, l.row),
            star: (at.0 + w - s.sm, at.1 + s.sm),
            wide: false,
        }
    }

    /// Its chapters, in a row at its head.
    pub fn chapters(&self, tokens: &Tokens) -> Vec<Rect> {
        let (s, r) = (&tokens.space, self.rect);
        let (side, y, h) = if self.wide {
            (s.xl, r.y + s.sm, tokens.layout.row)
        } else {
            (s.lg, r.y + s.md, s.lg)
        };
        let skip = if self.wide { self.skip.w + s.lg } else { 0.0 };
        let part = (r.w - 2.0 * side - skip) / Chapter::ALL.len() as f64;
        (0..Chapter::ALL.len())
            .map(|i| Rect::new(r.x + side + i as f64 * part, y, part, h))
            .collect()
    }
}

/// How high the small one's words are: a line, and a sentence of two.
fn small_words(tokens: &Tokens) -> f64 {
    let t = &tokens.tour;
    (t.words[2] + 2.0 * t.says) * tokens.type_.line + tokens.space.xs
}

/// Back and Next, side by side, ending at `right`.
fn buttons(right: f64, y: f64, tokens: &Tokens) -> [Rect; 2] {
    let (w, h) = (tokens.layout.step_button, tokens.layout.row);
    let next = right - w;
    [next - tokens.space.sm - w, next].map(|x| Rect::new(x, y, w, h))
}

/// What a note is placed by, window px.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    /// Where it may be.
    pub room: Rect,
    /// What it speaks of; nothing, and it lies low in the middle.
    pub of: Option<Rect>,
    /// What it must not cover.
    pub clear: Vec<Rect>,
    /// What it had better not.
    pub full: Vec<Rect>,
}

/// How many places across the room, and down it, a note is tried at.
const TRIED: (u32, u32) = (48, 24);
/// Covering what it must not is this much worse than covering what it had better not.
const WORSE: f64 = 1000.0;
/// A px farther from what it speaks of is as bad as covering this many px.
const FAR: f64 = 30.0;

/// Where a note `(w, h)` big goes: it stays where it `was` while it covers nothing
/// it must not; else it goes `gap` off what it speaks of, or as near to that as there
/// is room.
pub fn place((w, h): (f64, f64), around: &Around, gap: f64, was: Option<Rect>) -> Rect {
    let room = around.room;
    let far = ((room.w - w).max(0.0), (room.h - h).max(0.0));
    let within = |x: f64, y: f64| {
        let x = x.min(room.x + far.0).max(room.x);
        Rect::new(x, y.min(room.y + far.1).max(room.y), w, h)
    };
    let over = |r: &Rect, of: &[Rect]| of.iter().map(|c| shared(r, c)).sum::<f64>();
    let stays = was.map(|r| within(r.x, r.y));
    if let Some(r) = stays.filter(|r| over(r, &around.clear) <= 0.0) {
        return r;
    }
    let low = within(room.x + far.0 / 2.0, room.y + far.1);
    let Some(of) = around.of else { return low };
    let (cx, cy) = of.center();
    let beside = [
        within(of.x + of.w + gap, cy - h / 2.0),
        within(of.x - gap - w, cy - h / 2.0),
        within(cx - w / 2.0, of.y - gap - h),
        within(cx - w / 2.0, of.y + of.h + gap),
    ];
    let (across, down) = TRIED;
    let step = |i: u32, of: u32| f64::from(i) / f64::from(of);
    let grid = (0..=across).flat_map(|i| (0..=down).map(move |k| (i, k)));
    let grid = grid.map(|(i, k)| {
        within(
            room.x + far.0 * step(i, across),
            room.y + far.1 * step(k, down),
        )
    });
    let keep = grown(of, gap);
    let bad = |r: &Rect| {
        let (x, y) = r.center();
        let must = over(r, &around.clear) + shared(r, &keep);
        must * WORSE + over(r, &around.full) + (x - cx).hypot(y - cy) * FAR
    };
    let mut best = (low, bad(&low));
    for r in beside.into_iter().chain(grid) {
        let bad = bad(&r);
        if bad < best.1 {
            best = (r, bad);
        }
    }
    best.0
}

/// `r`, `by` px farther out on every side.
pub fn grown(r: Rect, by: f64) -> Rect {
    Rect::new(r.x - by, r.y - by, r.w + 2.0 * by, r.h + 2.0 * by)
}

/// How much `a` and `b` share, square px.
pub fn shared(a: &Rect, b: &Rect) -> f64 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    w.max(0.0) * h.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(of: Option<Rect>, full: &[Rect]) -> Around {
        Around {
            room: Rect::new(0.0, 0.0, 900.0, 500.0),
            of,
            clear: of.into_iter().collect(),
            full: full.to_vec(),
        }
    }

    const NOTE: (f64, f64) = (300.0, 150.0);

    #[test]
    fn it_stands_beside_what_it_speaks_of_and_covers_none_of_it() {
        for of in [
            Rect::new(10.0, 10.0, 200.0, 100.0),
            Rect::new(860.0, 5.0, 30.0, 30.0),
            Rect::new(0.0, 400.0, 900.0, 90.0),
            Rect::new(400.0, 200.0, 80.0, 80.0),
        ] {
            let by = around(Some(of), &[]);
            let r = place(NOTE, &by, 20.0, None);
            assert!(shared(&r, &of) <= 0.0, "{r:?} is over {of:?}");
            assert!((shared(&r, &by.room) - 300.0 * 150.0).abs() < 1e-6, "{r:?}");
        }
    }

    #[test]
    fn it_goes_where_there_is_room_near_by() {
        let of = Rect::new(10.0, 10.0, 150.0, 100.0);
        let next = Rect::new(170.0, 10.0, 300.0, 480.0);
        let r = place(NOTE, &around(Some(of), &[next]), 20.0, None);
        assert!(shared(&r, &next) <= 0.0, "{r:?}");
    }

    #[test]
    fn it_stays_until_it_would_be_in_the_way() {
        let of = Rect::new(10.0, 10.0, 200.0, 100.0);
        let was = place(NOTE, &around(Some(of), &[]), 20.0, None);
        let beside = Rect::new(820.0, 460.0, 60.0, 30.0);
        let still = place(NOTE, &around(Some(beside), &[]), 20.0, Some(was));
        assert_eq!(still, was);
        let under = Rect::new(was.x + 5.0, was.y + 5.0, 60.0, 30.0);
        let gone = place(NOTE, &around(Some(under), &[]), 20.0, Some(was));
        assert!(shared(&gone, &under) <= 0.0);
    }

    #[test]
    fn it_lies_low_in_the_middle_with_nothing_to_speak_of() {
        let r = place(NOTE, &around(None, &[]), 20.0, None);
        assert_eq!((r.x, r.y), (300.0, 350.0));
    }
}
