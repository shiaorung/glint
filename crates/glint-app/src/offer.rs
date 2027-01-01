//! The card that offers a newer Glint, laid out and drawn: which one, and its buttons.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::icons::Icon;
use glint_ui::scene::{Ink, Rect, Surface};
use glint_ui::strings;

use crate::app::App;
use crate::app::offer::Update;
use crate::editor_view::{ember, glyph_word, progress};
use crate::view::{Painter, Target};
use crate::widgets;

/// Where the card's parts are while it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OfferLayout {
    /// Its glass.
    pub card: Rect,
    title: Rect,
    news: Rect,
    /// Not while the update is under way, which has its place too.
    later: Option<Rect>,
    update: Rect,
}

impl OfferLayout {
    /// The card in the middle of a window `size` big, its update as far as `update`.
    pub fn new(update: Update, size: (f64, f64), tokens: &Tokens) -> Self {
        let (t, s) = (&tokens.layout, &tokens.space);
        let inner = t.row + 2.0 * (s.sm + t.skip_button);
        let line = tokens.type_.title * tokens.type_.line;
        let (w, h) = (inner + 2.0 * s.xl, line + s.lg + t.row + 2.0 * s.xl);
        let card = Rect::new((size.0 - w) / 2.0, (size.1 - h) / 2.0, w, h);
        let (x, y) = (card.x + s.xl, card.y + s.xl);
        let row = y + line + s.lg;
        let later = Rect::new(x + t.row + s.sm, row, t.skip_button, t.row);
        let apart = later.w + s.sm;
        let under_way = matches!(update, Update::Coming(_) | Update::Runs);
        let update = if under_way {
            Rect::new(later.x, row, later.w + apart, t.row)
        } else {
            Rect::new(later.x + apart, row, later.w, t.row)
        };
        Self {
            card,
            title: Rect::new(x, y, inner, line),
            news: Rect::new(x, row, t.row, t.row),
            later: (!under_way).then_some(later),
            update,
        }
    }

    /// Its buttons, in the keyboard's order.
    pub fn buttons(&self) -> Vec<(Rect, Target)> {
        let later = self.later.map(|r| (r, Target::Later));
        std::iter::once((self.news, Target::News))
            .chain(later)
            .chain([(self.update, Target::Update)])
            .collect()
    }
}

/// Draws the card.
pub(crate) fn draw(p: &mut Painter<'_>, app: &App, l: &OfferLayout, now: Timestamp) {
    let tokens = p.tokens;
    let radius = l.update.h / 2.0;
    p.glass_item("offer", l.card, tokens.shape.radius_lg, Surface::Menu);
    let tag = app.offer.tag.as_deref().unwrap_or_default();
    let words = format!(
        "{} {} {}",
        strings::APP_NAME,
        tag.trim_start_matches(['v', 'V']),
        strings::IS_AVAILABLE
    );
    p.centered_sized(
        "offer title",
        &words,
        l.title,
        tokens.type_.title,
        Ink::Primary,
    );
    let hover = |target| app.hover == target;
    let quiet = Ink::Secondary;
    widgets::button(p, l.news, Icon::Export, hover(Target::News), quiet);
    if let Some(r) = l.later {
        p.ground("offer later", r, radius, hover(Target::Later));
        p.centered("offer word", strings::LATER, r, Ink::Primary);
    }
    let (r, hover) = (l.update, hover(Target::Update));
    match app.offer.update {
        Update::Coming(share) => progress(p, r, share, hover),
        update @ (Update::Not | Update::Here | Update::Runs) => {
            let can = crate::able::can(app, Target::Update);
            let strength = if can { 1.0 } else { tokens.look.disabled };
            p.fill("offer update", r, radius, Ink::Accent, strength);
            if hover && update != Update::Runs {
                p.fill(
                    "offer update hover",
                    r,
                    radius,
                    Ink::Primary,
                    tokens.look.chosen,
                );
            }
            if let Some(at) = app.offer.ember {
                let since = now.saturating_since(at);
                ember(p, app, "offer ember", r, radius, since);
            }
            glyph_word(p, r, Icon::Update, strings::UPDATE, Ink::OnAccent, strength);
        }
    }
}
