//! The sky's lights in Studio: each takes its hue from the part of the
//! canvas nearest it, as a screen's backlight does, and changes slowly when the
//! canvas does. Decisions only: the canvas and the time come in, colors go out.
//!
//! What a light is lent is a glow, `[a, b, w]`: the hue's OKLab a and b already times
//! `w`, then `w`, how much of the light's color it takes. Glows mix linearly, so a
//! change can turn mid-way without a jump. The light keeps its own lightness
//! ([`glint_ui::sky::lend`]).

use glint_core::clock::Timestamp;
use glint_core::scene::PxRect;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::scene::Picture;
use glint_ui::sky;

/// What a light is lent: a hue's a and b times its share, then that share.
pub type Lent = [f64; 3];

/// One source as the canvas is read: where it lands in frame px, how much of it
/// shows, and its picture once it has one.
#[derive(Clone, Copy, Debug)]
pub struct Seen<'a> {
    /// Where it lands, frame px.
    pub dest: PxRect,
    /// How much of it shows, 0 to 1 (0 while hidden).
    pub opacity: f64,
    /// Its pixels, if it has any yet.
    pub picture: Option<&'a Picture>,
}

/// What the canvas lends each light: the cool, the warm and the pearl. Each light
/// reads `sky.ambient.zone` of the canvas around its own place in the window, held
/// inside the canvas, at `samples` points across and down. The sources are laid
/// over each other back to front, as they are drawn; where none covers a point,
/// the light keeps its own color there.
pub fn read(sources: &[Seen<'_>], frame: (u32, u32), tokens: &Tokens, theme: Theme) -> [Lent; 3] {
    let k = &tokens.sky.ambient;
    let (fw, fh) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
    let n = k.samples.max(1);
    let half = k.zone / 2.0;
    std::array::from_fn(|i| {
        let at = sky::place(tokens, theme, i);
        let (cx, cy) = (at[0].clamp(half, 1.0 - half), at[1].clamp(half, 1.0 - half));
        let (mut sum, mut cover) = ([0.0; 3], 0.0);
        for row in 0..n {
            for col in 0..n {
                let step = |j: u32| (f64::from(j) + 0.5) / f64::from(n);
                let x = (cx - half + k.zone * step(col)) * fw;
                let y = (cy - half + k.zone * step(row)) * fh;
                let (c, a) = composite(sources, x, y);
                for (s, v) in sum.iter_mut().zip(c) {
                    *s += v;
                }
                cover += a;
            }
        }
        if cover <= 0.0 {
            return [0.0; 3];
        }
        let seen = sum.map(|v| v / cover);
        let w = k.share * cover / f64::from(n * n);
        let [a, b] = sky::hue(seen, k.gain, k.chroma);
        [a * w, b * w, w]
    })
}

/// The sources over each other at `(x, y)`, frame px, back to front: the color
/// (times its cover) and how much is covered.
fn composite(sources: &[Seen<'_>], x: f64, y: f64) -> ([f64; 3], f64) {
    let (mut c, mut a) = ([0.0; 3], 0.0);
    for s in sources {
        let Some(picture) = s.picture else {
            continue;
        };
        let d = s.dest;
        let (dx, dy, dw, dh) = (
            f64::from(d.x),
            f64::from(d.y),
            f64::from(d.w),
            f64::from(d.h),
        );
        if s.opacity <= 0.0 || dw <= 0.0 || dh <= 0.0 {
            continue;
        }
        if x < dx || y < dy || x >= dx + dw || y >= dy + dh {
            continue;
        }
        let Some([r, g, b, alpha]) = pixel(picture, (x - dx) / dw, (y - dy) / dh) else {
            continue;
        };
        let t = (s.opacity * alpha).clamp(0.0, 1.0);
        for (v, p) in c.iter_mut().zip([r, g, b]) {
            *v = *v * (1.0 - t) + p * t;
        }
        a = a * (1.0 - t) + t;
    }
    (c, a)
}

/// The picture's pixel at `(u, v)`, fractions of its width and height: sRGB and
/// alpha, 0 to 1.
fn pixel(picture: &Picture, u: f64, v: f64) -> Option<[f64; 4]> {
    let (w, h) = (picture.width as usize, picture.height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let x = ((u * w as f64) as usize).min(w - 1);
    let y = ((v * h as f64) as usize).min(h - 1);
    let at = (y * w + x) * 4;
    let p = picture.bgra.get(at..at + 4)?;
    let unit = |c: u8| f64::from(c) / 255.0;
    Some([unit(p[2]), unit(p[1]), unit(p[0]), unit(p[3])])
}

/// The lights' glows while they change: from what they were to what the canvas lends
/// now, over `sky.ambient.fade_beats`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glow {
    from: [Lent; 3],
    to: [Lent; 3],
    /// When the change began.
    since: Option<Timestamp>,
    /// When the canvas was last read.
    read: Option<Timestamp>,
}

impl Glow {
    fn length(tokens: &Tokens) -> f64 {
        tokens
            .beats(tokens.sky.ambient.fade_beats)
            .as_secs_f64()
            .max(1e-6)
    }

    /// The glows at `now`.
    pub fn value(&self, now: Timestamp, tokens: &Tokens) -> [Lent; 3] {
        let Some(at) = self.since else {
            return self.to;
        };
        let t = now.saturating_since(at).as_secs_f64() / Self::length(tokens);
        if t >= 1.0 {
            return self.to;
        }
        let e = tokens.ease(tokens.sky.ambient.easing).ease(t);
        std::array::from_fn(|i| std::array::from_fn(|j| mix(self.from[i][j], self.to[i][j], e)))
    }

    /// Whether the lights are still changing at `now`.
    pub fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.since
            .is_some_and(|at| now.saturating_since(at).as_secs_f64() < Self::length(tokens))
    }

    /// Whether the canvas lends the lights anything, or is about to.
    pub fn lent(&self) -> bool {
        self.to.iter().any(|g| g[2] > 0.0)
    }

    /// Whether it is time to read the canvas again.
    pub fn due(&self, now: Timestamp, tokens: &Tokens) -> bool {
        let every = tokens.beats(tokens.sky.ambient.every_beats);
        self.read.is_none_or(|at| now.saturating_since(at) >= every)
    }

    /// Another picture took over: it is read as soon as it shows.
    pub fn look_again(&mut self) {
        self.read = None;
    }

    /// The canvas was read at `now` and lends `seen`: the lights turn toward it from
    /// where they are, unless it is too little a change to follow.
    pub fn take(&mut self, seen: [Lent; 3], now: Timestamp, tokens: &Tokens) {
        self.read = Some(now);
        let far = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .map(|(i, j)| (seen[i][j] - self.to[i][j]).abs())
            .fold(0.0, f64::max);
        if far > tokens.sky.ambient.still {
            self.go(seen, now, tokens);
        }
    }

    /// Studio is left: the lights go back to their own colors, and the canvas is
    /// read again as soon as it shows.
    pub fn give_back(&mut self, now: Timestamp, tokens: &Tokens) {
        self.read = None;
        self.go([[0.0; 3]; 3], now, tokens);
    }

    fn go(&mut self, to: [Lent; 3], now: Timestamp, tokens: &Tokens) {
        self.from = self.value(now, tokens);
        self.to = to;
        self.since = Some(now);
    }

    /// The lights' colors for the sky at `now`: `None` while nothing is lent.
    pub fn colors(&self, now: Timestamp, tokens: &Tokens, theme: Theme) -> Option<[[f64; 3]; 3]> {
        let glows = self.value(now, tokens);
        if glows.iter().all(|g| g[2] <= 0.0) {
            return None;
        }
        let own = tokens.palette(theme).lights.map(sky::rgb);
        Some(std::array::from_fn(|i| sky::lend(own[i], glows[i])))
    }
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// A picture as the sky reads it when it covers its whole frame.
pub fn whole(picture: &Picture) -> Seen<'_> {
    Seen {
        dest: PxRect {
            x: 0.0,
            y: 0.0,
            w: picture.width as f32,
            h: picture.height as f32,
        },
        opacity: 1.0,
        picture: Some(picture),
    }
}

/// A picture's light round it: each corner's color, sRGB times how much
/// of its quarter is covered, then that cover; top left, top right, bottom left,
/// bottom right. Mixing two mixes what they light.
pub type Corners = [[f64; 4]; 4];

/// What the canvas, or a picture over all of it, lights round it: each
/// quarter read at `glass.bloom.samples` points across and down, the sources laid
/// over each other as they are drawn, its color made more vivid by `glass.bloom.gain`
/// (a screen's light is more vivid than its picture).
pub fn corners(sources: &[Seen<'_>], frame: (u32, u32), tokens: &Tokens) -> Corners {
    let k = &tokens.glass.bloom;
    let (fw, fh) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
    let n = k.samples.max(1);
    std::array::from_fn(|q| {
        let (qx, qy) = ((q % 2) as f64 / 2.0, (q / 2) as f64 / 2.0);
        let (mut sum, mut cover) = ([0.0; 3], 0.0);
        for row in 0..n {
            for col in 0..n {
                let step = |j: u32| (f64::from(j) + 0.5) / f64::from(n) / 2.0;
                let (c, a) = composite(sources, (qx + step(col)) * fw, (qy + step(row)) * fh);
                for (s, v) in sum.iter_mut().zip(c) {
                    *s += v;
                }
                cover += a;
            }
        }
        if cover <= 0.0 {
            return [0.0; 4];
        }
        let [l, a, b] = sky::oklab(sum.map(|v| v / cover));
        let lit = sky::srgb([l, a * k.gain, b * k.gain]);
        let w = cover / f64::from(n * n);
        [lit[0] * w, lit[1] * w, lit[2] * w, w]
    })
}

/// Corners as a bloom draws them: each one's color, and how strongly the whole
/// lights (their mean cover); `None` while it lights nothing. A corner with nothing
/// over it takes the others' color, so only the strength says it is dark.
pub fn lit(corners: &Corners) -> Option<([[f64; 3]; 4], f64)> {
    let w = corners.iter().map(|c| c[3]).sum::<f64>() / 4.0;
    if w <= 1e-6 {
        return None;
    }
    let mean: [f64; 3] =
        std::array::from_fn(|ch| corners.iter().map(|c| c[ch]).sum::<f64>() / (4.0 * w));
    let colors = corners.map(|c| {
        if c[3] > 1e-6 {
            [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
        } else {
            mean
        }
    });
    Some((colors, w.min(1.0)))
}

/// The open clip's and the canvas's light as it changes: from what it was
/// to what is read now, over `glass.bloom.fade_beats`. It is read when the sky's
/// lights are, so it follows a playing clip calmly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Backlight {
    from: Corners,
    to: Corners,
    /// When the change began.
    since: Option<Timestamp>,
}

impl Backlight {
    fn length(tokens: &Tokens) -> f64 {
        tokens
            .beats(tokens.glass.bloom.fade_beats)
            .as_secs_f64()
            .max(1e-6)
    }

    /// Its corners at `now`.
    pub fn value(&self, now: Timestamp, tokens: &Tokens) -> Corners {
        let Some(at) = self.since else {
            return self.to;
        };
        let t = now.saturating_since(at).as_secs_f64() / Self::length(tokens);
        if t >= 1.0 {
            return self.to;
        }
        let e = tokens.ease(tokens.sky.ambient.easing).ease(t);
        std::array::from_fn(|i| std::array::from_fn(|j| mix(self.from[i][j], self.to[i][j], e)))
    }

    /// Whether it is still changing at `now`.
    pub fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.since
            .is_some_and(|at| now.saturating_since(at).as_secs_f64() < Self::length(tokens))
    }

    /// Whether it lights anything, or is about to.
    pub fn lit(&self) -> bool {
        self.to.iter().any(|c| c[3] > 0.0)
    }

    /// The picture was read at `now` and lights `seen`: it turns toward it from where
    /// it is, unless it is too little a change to follow (`sky.ambient.still`).
    pub fn take(&mut self, seen: Corners, now: Timestamp, tokens: &Tokens) {
        let far = (0..4)
            .flat_map(|i| (0..4).map(move |j| (i, j)))
            .map(|(i, j)| (seen[i][j] - self.to[i][j]).abs())
            .fold(0.0, f64::max);
        if far > tokens.sky.ambient.still {
            self.go(seen, now, tokens);
        }
    }

    /// No picture shows: its light goes out.
    pub fn give_back(&mut self, now: Timestamp, tokens: &Tokens) {
        self.go([[0.0; 4]; 4], now, tokens);
    }

    fn go(&mut self, to: Corners, now: Timestamp, tokens: &Tokens) {
        self.from = self.value(now, tokens);
        self.to = to;
        self.since = Some(now);
    }

    /// Its colors and strength for a bloom at `now` ([`lit`]).
    pub fn bloom(&self, now: Timestamp, tokens: &Tokens) -> Option<([[f64; 3]; 4], f64)> {
        lit(&self.value(now, tokens))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    /// A picture: its left half `left`, its right half `right` (sRGB bytes).
    fn halves(left: [u8; 3], right: [u8; 3]) -> Picture {
        let (w, h) = (32u32, 18u32);
        let mut bgra = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let c = if x < w / 2 { left } else { right };
                bgra.extend_from_slice(&[c[2], c[1], c[0], 255]);
            }
        }
        Picture {
            key: 7,
            width: w,
            height: h,
            bgra: Arc::from(bgra),
        }
    }

    const FRAME: (u32, u32) = (1920, 1080);

    fn whole(picture: &Picture, opacity: f64) -> Seen<'_> {
        Seen {
            dest: PxRect {
                x: 0.0,
                y: 0.0,
                w: 1920.0,
                h: 1080.0,
            },
            opacity,
            picture: Some(picture),
        }
    }

    #[test]
    fn each_light_takes_the_hue_of_the_canvas_nearest_it() {
        let tokens = Tokens::builtin();
        // Red on the left, blue on the right: at dawn the cool light (high on the
        // right) turns blue, the warm one (low on the left) red.
        let picture = halves([230, 30, 20], [20, 40, 230]);
        let lent = read(&[whole(&picture, 1.0)], FRAME, &tokens, Theme::Light);
        let [cool, warm, _] = lent;
        // Each takes more than half the share a light may.
        let half = tokens.sky.ambient.share / 2.0;
        assert!(cool[2] > half && warm[2] > half, "{lent:?}");
        // OKLab: red has a > 0; blue has b < 0.
        assert!(warm[0] > 0.0, "{warm:?}");
        assert!(cool[1] < 0.0, "{cool:?}");
        // At night both stand on the right: both turn blue.
        let [cool, low, _] = read(&[whole(&picture, 1.0)], FRAME, &tokens, Theme::Dark);
        assert!(cool[1] < 0.0 && low[1] < 0.0, "{cool:?} {low:?}");
        // Held to the chroma token.
        for g in lent {
            let c = (g[0] / g[2]).hypot(g[1] / g[2]);
            assert!(c <= tokens.sky.ambient.chroma + 1e-9, "{c}");
        }
    }

    #[test]
    fn where_no_picture_covers_the_canvas_the_lights_keep_their_own() {
        let tokens = Tokens::builtin();
        let picture = halves([230, 30, 20], [230, 30, 20]);
        assert_eq!(read(&[], FRAME, &tokens, Theme::Dark), [[0.0; 3]; 3]);
        // Hidden, or without its picture yet, a source lends nothing.
        assert_eq!(
            read(&[whole(&picture, 0.0)], FRAME, &tokens, Theme::Dark),
            [[0.0; 3]; 3]
        );
        let none = Seen {
            picture: None,
            ..whole(&picture, 1.0)
        };
        assert_eq!(read(&[none], FRAME, &tokens, Theme::Dark), [[0.0; 3]; 3]);
        // Half shown, it lends half as much.
        let full = read(&[whole(&picture, 1.0)], FRAME, &tokens, Theme::Dark);
        let half = read(&[whole(&picture, 0.5)], FRAME, &tokens, Theme::Dark);
        assert!((half[0][2] - full[0][2] / 2.0).abs() < 1e-9);
    }

    #[test]
    fn the_front_source_is_what_is_read() {
        let tokens = Tokens::builtin();
        let red = halves([230, 30, 20], [230, 30, 20]);
        let blue = halves([20, 40, 230], [20, 40, 230]);
        let lent = read(
            &[whole(&red, 1.0), whole(&blue, 1.0)],
            FRAME,
            &tokens,
            Theme::Dark,
        );
        assert!(lent.iter().all(|g| g[1] < 0.0), "{lent:?}");
    }

    #[test]
    fn each_corner_lights_with_its_own_quarter_more_vividly() {
        let tokens = Tokens::builtin();
        let picture = halves([200, 60, 50], [50, 70, 200]);
        let c = corners(&[whole(&picture, 1.0)], FRAME, &tokens);
        // Left corners red, right ones blue, all covered.
        for q in [0, 2] {
            assert!(c[q][0] > c[q][2] && c[q][3] == 1.0, "{c:?}");
        }
        for q in [1, 3] {
            assert!(c[q][2] > c[q][0] && c[q][3] == 1.0, "{c:?}");
        }
        // More vivid than the picture: further from its own grey.
        let spread = |v: [f64; 4]| v[0].max(v[2]) - v[0].min(v[2]);
        assert!(spread(c[0]) > (200.0 - 50.0) / 255.0, "{c:?}");
        // Nothing over the frame lights nothing; half shown, half as strongly.
        assert_eq!(lit(&corners(&[], FRAME, &tokens)), None);
        let (colors, w) = lit(&corners(&[whole(&picture, 0.5)], FRAME, &tokens)).expect("lit");
        assert!((w - 0.5).abs() < 1e-9, "{w}");
        assert!(colors[0][0] > colors[0][2], "{colors:?}");
    }

    #[test]
    fn the_backlight_fades_to_what_is_read_and_out() {
        let tokens = Tokens::builtin();
        let mut light = Backlight::default();
        assert!(!light.lit() && light.bloom(ms(0), &tokens).is_none());
        let red = [[0.9, 0.1, 0.1, 1.0]; 4];
        light.take(red, ms(0), &tokens);
        let length = tokens.beats(tokens.glass.bloom.fade_beats).as_millis() as u64;
        // It comes in: its color is the picture's all the way, its strength grows.
        let (colors, w) = light.bloom(ms(length / 2), &tokens).expect("coming");
        assert!(w > 0.0 && w < 1.0, "{w}");
        assert!((colors[0][0] - 0.9).abs() < 1e-9, "{colors:?}");
        assert!(light.moving(ms(length / 2), &tokens));
        assert_eq!(
            light.bloom(ms(length), &tokens),
            Some(([[0.9, 0.1, 0.1]; 4], 1.0))
        );
        assert!(!light.moving(ms(length), &tokens));
        // Too small a change is not followed.
        let mut nudged = red;
        nudged[0][0] += tokens.sky.ambient.still / 2.0;
        light.take(nudged, ms(5000), &tokens);
        assert!(!light.moving(ms(5001), &tokens));
        // It goes out, without a jump.
        let before = light.value(ms(6000), &tokens);
        light.give_back(ms(6000), &tokens);
        assert_eq!(light.value(ms(6000), &tokens), before);
        assert!(!light.lit());
        assert_eq!(light.bloom(ms(6000 + length), &tokens), None);
    }

    #[test]
    fn the_lights_change_slowly_and_turn_mid_way_without_a_jump() {
        let tokens = Tokens::builtin();
        let mut glow = Glow::default();
        assert!(!glow.lent() && glow.due(ms(0), &tokens));
        assert_eq!(glow.colors(ms(0), &tokens, Theme::Dark), None);
        let red = [[0.05, 0.03, 0.9]; 3];
        glow.take(red, ms(0), &tokens);
        assert!(glow.lent() && glow.moving(ms(500), &tokens));
        assert!(!glow.due(ms(500), &tokens), "read once in a while");
        let mid = glow.value(ms(500), &tokens)[0][2];
        assert!(mid > 0.0 && mid < 0.9, "{mid}");
        // A new reading mid-way turns it from where it is.
        let blue = [[-0.02, -0.05, 0.9]; 3];
        let before = glow.value(ms(1000), &tokens);
        glow.take(blue, ms(1000), &tokens);
        assert_eq!(glow.value(ms(1000), &tokens), before);
        // It lands, and the frames can stop.
        let length = tokens.beats(tokens.sky.ambient.fade_beats).as_millis() as u64;
        assert_eq!(glow.value(ms(1000 + length), &tokens), blue);
        assert!(!glow.moving(ms(1000 + length), &tokens));
        // Too small a change is not followed.
        let mut nudged = blue;
        nudged[0][0] += tokens.sky.ambient.still / 2.0;
        glow.take(nudged, ms(9000), &tokens);
        assert!(!glow.moving(ms(9001), &tokens));
        // Given back, the lights go home and the canvas is read at once on return.
        glow.give_back(ms(10_000), &tokens);
        assert!(!glow.lent() && glow.due(ms(10_000), &tokens));
        assert!(
            glow.colors(ms(10_000 + length), &tokens, Theme::Dark)
                .is_none()
        );
    }
}
