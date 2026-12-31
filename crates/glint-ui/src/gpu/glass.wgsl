// Glint glass renderer. Every color, alpha and size arrives from design tokens
// through `Globals` or per-instance data; this file holds only geometry and light
// math. Colors are linear; the swapchain is sRGB.

struct Globals {
    screen: vec2<f32>,      // physical px
    time: f32,              // seconds, backdrop drift only
    scale: f32,             // physical px per logical px
    sky0: vec4<f32>,
    sky1: vec4<f32>,
    sky2: vec4<f32>,
    glow: vec4<f32>,        // rgb + strength
    accent: vec4<f32>,
    tint: vec4<f32>,        // glass tint rgb
    glass: vec4<f32>,       // the bezel's sheen, rim, inner glow, grain
    shadow: vec4<f32>,      // rgb + strength
    shadow_geo: vec4<f32>,  // offset y, blur, spread (logical px), saturate
    text: vec4<f32>,        // primary text color, used by the fake thumbnail
    extras: vec4<f32>,      // x: stand-in content in the backdrop, 0 or 1; y: rim light; z: the brightest the backdrop shows through glass, 0 for as it is
    sky_srgb: array<vec4<f32>, 3>,  // the sky's stops, sRGB (mixed as the CPU mixes)
    lights: array<vec4<f32>, 3>,       // sky.rs lights: center x, y, size x, y (fractions)
    light_colors: array<vec4<f32>, 3>, // their colors, sRGB; a: alpha times strength
    haze: vec4<f32>,                   // x: the warm haze, y: sky::FALLOFF
    lens: vec4<f32>,                   // lens.rs: bezel, refraction (logical px), dispersion, highlight width
    light: vec4<f32>,                  // toward the light (x, y), the edge facing it, the far edge
    pointer: vec4<f32>,                // the pointer (physical px x, y), strength, reach (physical px)
    pointer_look: vec4<f32>,           // its edge line's width (physical px), on that line, glow under it, tint
    contact: vec4<f32>,                // the near shadow's offset y, blur, spread (logical px), strength
    lit: vec4<f32>,                    // the light a glint and the pointer turn white toward: glacier
    intro_ink: array<vec4<f32>, 4>,          // the intro's ink stops, sRGB; a: where each sits
    intro_lights: array<vec4<f32>, 4>,       // its ground's lights: where (shares), reach (of the width), drift
    intro_light_colors: array<vec4<f32>, 4>, // their colors, sRGB; a: where in its drift each starts
    intro_night: vec4<f32>,                  // the night, sRGB; a: each light's strength over it
    intro_drift: vec4<f32>,                  // the lights' drift: how far (shares), how fast (radians a second)
    intro_look: vec4<f32>,                   // the vignette (at most, from where); the last stroke's ink turning
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(1) @binding(0) var src: texture_2d<f32>;

// ---- shared ----------------------------------------------------------------------

struct FullOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> FullOut {
    // One triangle covering the screen.
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var out: FullOut;
    out.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

// PCG integer hash: no visible pattern, unlike sin-based hashes.
fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash(p: vec2<f32>) -> f32 {
    let x = u32(max(p.x, 0.0));
    let y = u32(max(p.y, 0.0));
    return f32(pcg(x + pcg(y))) / 4294967295.0;
}

// ---- backdrop: the sky and some drifting content, so the blur has something to show

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// The sky (sky.rs: color) at `uv`, in sRGB: the gradient, the warm haze low down,
// then each light's Gaussian field mixed over it.
fn sky_at(uv: vec2<f32>) -> vec3<f32> {
    var s = mix(g.sky_srgb[0].rgb, g.sky_srgb[1].rgb, smoothstep(0.0, 0.55, uv.y));
    s = mix(s, g.sky_srgb[2].rgb, smoothstep(0.55, 1.0, uv.y));
    s = mix(s, g.light_colors[1].rgb, clamp(g.haze.x * smoothstep(0.55, 1.0, uv.y), 0.0, 1.0));
    for (var i = 0u; i < 3u; i = i + 1u) {
        let l = g.lights[i];
        let d = (uv - l.xy) / max(l.zw, vec2<f32>(1e-6));
        let field = exp(-g.haze.y * dot(d, d));
        s = mix(s, g.light_colors[i].rgb, clamp(g.light_colors[i].a * field, 0.0, 1.0));
    }
    return s;
}

// The sky, made linear, with stand-ins for content in the lab.
@fragment
fn fs_backdrop(in: FullOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let aspect = g.screen.x / g.screen.y;
    var c = srgb_to_linear(sky_at(uv));
    // Drifting tiles: stand-ins for thumbnails behind the glass.
    let t = g.time;
    let grid = vec2<f32>(uv.x * aspect * 5.0 + t * 0.05, uv.y * 5.0);
    let cell = floor(grid);
    let f = fract(grid);
    let r = hash(cell);
    let box = step(0.1, f.x) * step(f.x, 0.9) * step(0.15, f.y) * step(f.y, 0.85);
    let tile = mix(g.accent.rgb, g.glow.rgb, r) * (0.05 + 0.08 * r);
    c = mix(c, tile + c * 0.7, box * step(0.45, r) * 0.7 * g.extras.x);
    // Two soft lights moving slowly.
    let b1 = vec2<f32>(0.3 + 0.2 * sin(t * 0.7), 0.4 + 0.15 * cos(t * 0.5));
    let b2 = vec2<f32>(0.7 + 0.15 * cos(t * 0.4), 0.65 + 0.1 * sin(t * 0.9));
    c += g.accent.rgb * 0.18 * g.extras.x * (1.0 - smoothstep(0.0, 0.18, distance(uv, b1)));
    c += g.glow.rgb * 0.22 * g.extras.x * (1.0 - smoothstep(0.0, 0.22, distance(uv, b2)));
    return vec4<f32>(c, 1.0);
}

// ---- blur: dual Kawase down and up samples ----------------------------------------

struct BlurParams {
    texel: vec2<f32>,   // 1 / source size
    _pad: vec2<f32>,
};
@group(2) @binding(0) var<uniform> bp: BlurParams;

@fragment
fn fs_down(in: FullOut) -> @location(0) vec4<f32> {
    let h = bp.texel * 0.5;
    var s = textureSample(src, samp, in.uv) * 4.0;
    s += textureSample(src, samp, in.uv - h);
    s += textureSample(src, samp, in.uv + h);
    s += textureSample(src, samp, in.uv + vec2<f32>(h.x, -h.y));
    s += textureSample(src, samp, in.uv - vec2<f32>(h.x, -h.y));
    return s / 8.0;
}

@fragment
fn fs_up(in: FullOut) -> @location(0) vec4<f32> {
    let h = bp.texel * 0.5;
    var s = textureSample(src, samp, in.uv + vec2<f32>(-h.x * 2.0, 0.0));
    s += textureSample(src, samp, in.uv + vec2<f32>(-h.x, h.y)) * 2.0;
    s += textureSample(src, samp, in.uv + vec2<f32>(0.0, h.y * 2.0));
    s += textureSample(src, samp, in.uv + vec2<f32>(h.x, h.y)) * 2.0;
    s += textureSample(src, samp, in.uv + vec2<f32>(h.x * 2.0, 0.0));
    s += textureSample(src, samp, in.uv + vec2<f32>(h.x, -h.y)) * 2.0;
    s += textureSample(src, samp, in.uv + vec2<f32>(0.0, -h.y * 2.0));
    s += textureSample(src, samp, in.uv + vec2<f32>(-h.x, -h.y)) * 2.0;
    return s / 12.0;
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

// The window blends in linear light; its snapshots, like most text, in sRGB, where
// a glyph's soft edge reads as drawn. The coverage that, blended in linear light
// over a ground of luminance `ground`, gives what `a` gives in sRGB, for ink of
// luminance `ink` (text.rs: cover).
fn glyph_cover(a: f32, ink: f32, ground: f32) -> f32 {
    let t = linear_to_srgb(vec3<f32>(ink)).x;
    let gs = linear_to_srgb(vec3<f32>(ground)).x;
    if (abs(t - gs) < 1e-3) {
        return a;
    }
    let want = srgb_to_linear(vec3<f32>(gs + a * (t - gs))).x;
    return clamp((want - ground) / (ink - ground), 0.0, 1.0);
}

// `c`, sRGB, dithered at the pixel `at`: a triangular half-step of noise, so a dark
// gradient written to 8 bits shows no bands.
fn dithered(c: vec3<f32>, at: vec2<f32>) -> vec3<f32> {
    let p = floor(at);
    let n = hash(p) + hash(p + vec2<f32>(7.0, 113.0)) - 1.0;
    return clamp(c + vec3<f32>(n / 255.0), vec3<f32>(0.0), vec3<f32>(1.0));
}

// The sky to the screen.
@fragment
fn fs_copy(in: FullOut) -> @location(0) vec4<f32> {
    let c = textureSample(src, samp, in.uv);
    let s = dithered(linear_to_srgb(max(c.rgb, vec3<f32>(0.0))), in.pos.xy);
    return vec4<f32>(srgb_to_linear(s), c.a);
}

// ---- items: shadow, glass, ring, arc, thumbnail, solid, fill, glyph, picture --------

// The glyph atlas or a picture, for kinds 7 and 8; a 1x1 texture otherwise.
// Kind 11, frost, reads the blurred backdrop (`src`) at its own pixel.
// Kind 10, a picture's light round it, reads its corners' colors from color, p1, p2
// and p3. Kind 9, the Island's rim, reads its two lights from `color` (warm) and p3 (cool,
// then the outer light's strength), p1 (turn, comet head, comet light, strength) and
// p2 (line px, outer light px, tail, comet tint).
@group(3) @binding(0) var content: texture_2d<f32>;

struct Item {
    @location(0) rect: vec4<f32>,    // x, y, w, h (physical px, after scale)
    @location(1) color: vec4<f32>,   // solid color (premultiplied) for kind 5
    @location(2) p0: vec4<f32>,      // kind, corner (radius; a picture's chamfer), opacity, brightness
    @location(3) p1: vec4<f32>,      // glint: position, intensity, width, angle deg
    @location(4) p2: vec4<f32>,      // ring/arc: radius, width, start|turn, sweep|intensity; thumb: blur; picture: -, radius, clip radius, clip on
    @location(5) p3: vec4<f32>,      // glass: alpha, glint tint, edge light, unused; fill and picture: turn (pivot, cos, sin; zeros for none)
    @location(6) fade: vec4<f32>,    // soft top edge: where gone, where whole (physical px), strength
};

struct ItemOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) local: vec2<f32>,   // px from the item center
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
    @location(3) @interpolate(flat) p0: vec4<f32>,
    @location(4) @interpolate(flat) p1: vec4<f32>,
    @location(5) @interpolate(flat) p2: vec4<f32>,
    @location(6) @interpolate(flat) p3: vec4<f32>,
    @location(7) @interpolate(flat) fade: vec4<f32>,
};

@vertex
fn vs_item(@builtin(vertex_index) vi: u32, item: Item) -> ItemOut {
    let corner = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    )[vi];
    // Shadows reach past the rect; everything else gets 2 px for anti-aliasing.
    let kind = item.p0.x;
    var pad = 2.0;
    if (kind < 0.5) {
        pad = (max(g.shadow_geo.y + abs(g.shadow_geo.x), g.contact.y + abs(g.contact.x)) + 4.0) * g.scale;
    }
    if (kind > 8.5 && kind < 9.5) {
        pad = item.p2.y + 2.0;
    }
    if (kind > 9.5 && kind < 10.5) {
        pad = item.color.w + 2.0;
    }
    if (kind > 17.5 && kind < 18.5) {
        pad = item.p1.z + 2.0;
    }
    let lo = item.rect.xy - vec2<f32>(pad);
    let size = item.rect.zw + vec2<f32>(pad * 2.0);
    var px = lo + corner * size;
    var out: ItemOut;
    // Measured before any turn, so a turned fill or picture is shaded in its own frame.
    out.local = px - (item.rect.xy + item.rect.zw * 0.5);
    let fill_or_picture = (kind > 5.5 && kind < 6.5) || (kind > 7.5 && kind < 8.5);
    if (fill_or_picture && any(item.p3.zw != vec2<f32>(0.0))) {
        let d = px - item.p3.xy;
        px = item.p3.xy + vec2<f32>(d.x * item.p3.z - d.y * item.p3.w, d.x * item.p3.w + d.y * item.p3.z);
    }
    out.pos = vec4<f32>(px.x / g.screen.x * 2.0 - 1.0, 1.0 - px.y / g.screen.y * 2.0, 0.0, 1.0);
    out.rect = item.rect;
    out.color = item.color;
    out.p0 = item.p0;
    out.p1 = item.p1;
    out.p2 = item.p2;
    out.p3 = item.p3;
    out.fade = item.fade;
    return out;
}

// Signed distance to a rectangle with every corner rounded by `radius`: a lens.
fn sd_round(p: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
    let r = min(radius, min(half.x, half.y));
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Signed distance to a rectangle with its top-left and bottom-right corners cut: a
// source's chamfered mask, which the user chose (pictures only).
fn sd_chamfer(p: vec2<f32>, half: vec2<f32>, chamfer: f32) -> f32 {
    let q = abs(p) - half;
    var d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
    let c = min(chamfer, min(half.x, half.y));
    let n = vec2<f32>(0.70710678, 0.70710678);
    // Top-left cut: the line through (-half.x + c, -half.y) and (-half.x, -half.y + c).
    let tl = dot(-p - (half - vec2<f32>(c, 0.0)), n);
    // Bottom-right cut, mirrored.
    let br = dot(p - (half - vec2<f32>(c, 0.0)), n);
    d = max(d, max(tl, br));
    return d;
}

// How far round a lens's outline the point `p` lies, 0 at the top center, clockwise,
// measured by length (rim.rs, Outline::turn_of).
fn outline_turn(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let c = half - vec2<f32>(r);
    let arc = 1.5707963 * r;
    let q = c.x + arc + c.y;
    if (q <= 0.0) {
        return 0.0;
    }
    let a = abs(p);
    let dx = a.x - c.x;
    let dy = a.y - c.y;
    let side = c.x + arc + (c.y - a.y);
    var s = side;
    if (dx > 0.0 && dy >= 0.0) {
        s = c.x + r * atan2(dx, dy);
    } else if (dx > 0.0) {
        s = side;
    } else if (dy >= 0.0 || half.y - a.y <= half.x - a.x) {
        s = a.x;
    }
    if (p.x >= 0.0 && p.y <= 0.0) {
        // top right: as measured
    } else if (p.x >= 0.0) {
        s = 2.0 * q - s;
    } else if (p.y > 0.0) {
        s = 2.0 * q + s;
    } else {
        s = 4.0 * q - s;
    }
    return fract(s / (4.0 * q) + 1.0);
}

// Where `p` lies on a lens (lens.rs: edge): the outward normal of its outline, and
// how far in from the edge it is (negative outside).
fn lens_edge(p: vec2<f32>, half: vec2<f32>, radius: f32) -> vec3<f32> {
    let r = clamp(radius, 0.0, min(half.x, half.y));
    let sg = select(vec2<f32>(1.0), vec2<f32>(-1.0), p < vec2<f32>(0.0));
    let q = abs(p) - half + vec2<f32>(r);
    var n = vec2<f32>(0.0, sg.y);
    var d = q.y - r;
    if (q.x > 0.0 && q.y > 0.0) {
        let l = length(q);
        n = q / l * sg;
        d = l - r;
    } else if (q.x > q.y) {
        n = vec2<f32>(sg.x, 0.0);
        d = q.x - r;
    }
    return vec3<f32>(n, -d);
}

fn turn_of(p: vec2<f32>) -> f32 {
    // Turns from 12 o'clock, clockwise (y points down).
    return fract(atan2(p.x, -p.y) / 6.2831853 + 1.0);
}

fn turn_distance(a: f32, b: f32) -> f32 {
    let d = abs(a - b);
    return min(d, 1.0 - d);
}

// A soft top edge, as `scene::Edge::alpha`: what scrolls up under a bar
// fades out toward it. No strength, no edge.
fn edge(fade: vec4<f32>, y: f32) -> f32 {
    if (fade.z <= 0.0 || fade.y <= fade.x) {
        return 1.0;
    }
    let t = clamp((y - fade.x) / (fade.y - fade.x), 0.0, 1.0);
    let eased = t * t * (3.0 - 2.0 * t);
    return 1.0 - clamp(fade.z, 0.0, 1.0) * (1.0 - eased);
}

@fragment
fn fs_item(in: ItemOut) -> @location(0) vec4<f32> {
    // 19: northern lights over water.
    if (in.p0.x > 18.5) {
        return aurora(in);
    }
    // 18: light along an edge and a halo past it.
    if (in.p0.x > 17.5) {
        return lit_edge(in) * edge(in.fade, in.pos.y);
    }
    // 12 to 17: the intro, whose instances use every slot.
    if (in.p0.x > 11.5) {
        return intro_color(in);
    }
    return item_color(in) * edge(in.fade, in.pos.y);
}

// A line 1 px wide (p1.w) just inside the edge, p1.x strong, and outside it a halo
// p1.y strong at the edge, gone p1.z px out (`sheet::raster`, `halo`).
fn lit_edge(in: ItemOut) -> vec4<f32> {
    let half = in.rect.zw * 0.5;
    let d = sd_round(in.local, half, min(in.p0.y, min(half.x, half.y)));
    let line = clamp(0.5 - (abs(d + 0.5 * in.p1.w) - 0.5 * in.p1.w), 0.0, 1.0) * in.p1.x;
    let out = max(1.0 - max(d, 0.0) / max(in.p1.z, 0.5), 0.0);
    let halo = out * out * in.p1.y * clamp(d + 0.5, 0.0, 1.0);
    // Blended as the reference blends it, over a ground of luminance p2.x.
    let a = glyph_cover((line + halo * (1.0 - line)) * in.p0.z, luma(in.color.rgb), in.p2.x);
    return vec4<f32>(in.color.rgb * a, a);
}

// The atlas's glyph `slot` (left, top, size) between its texels, at `at` of them.
fn glyph_between(slot: vec4<f32>, at: vec2<f32>) -> f32 {
    let i = floor(at);
    let f = at - i;
    var sum = 0.0;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let o = vec2<f32>(f32(k & 1u), f32(k >> 1u));
        let t = i + o;
        if (all(t >= vec2<f32>(0.0)) && all(t < slot.zw)) {
            let w = mix(vec2<f32>(1.0) - f, f, o);
            sum = sum + w.x * w.y * textureLoad(content, vec2<i32>(slot.xy + t), 0).r;
        }
    }
    return sum;
}

fn item_color(in: ItemOut) -> vec4<f32> {
    let kind = in.p0.x;
    let opacity = in.p0.z;
    let half = in.rect.zw * 0.5;
    let p = in.local;
    let aa = 1.0;

    // 0: shadow: the far one, or with p0.w 2 the near one
    if (kind < 0.5) {
        var geo = vec4<f32>(g.shadow_geo.xyz, g.shadow.a);
        if (in.p0.w > 1.5) {
            geo = g.contact;
        }
        let off = vec2<f32>(0.0, geo.x * g.scale);
        let spread = geo.z * g.scale;
        let blur = max(geo.y * g.scale, 1.0);
        let d = sd_round(p - off, half + vec2<f32>(spread), in.p0.y + max(spread, 0.0));
        let a = (1.0 - smoothstep(-blur * 0.5, blur * 0.5, d)) * geo.w * opacity;
        return vec4<f32>(g.shadow.rgb * a, a);
    }

    // 11: frost: the blurred backdrop under it, as glass reads it but
    // clear (no bend, tint, rim or light), at the strength in p0.z.
    if (kind > 10.5) {
        let d = sd_round(p, half, in.p0.y);
        let a = clamp(0.5 - d / aa, 0.0, 1.0) * opacity;
        let back = textureSampleLevel(src, samp, in.pos.xy / g.screen, 0.0).rgb;
        return vec4<f32>(back * a, a);
    }

    // 10: a picture's light round it: its corners' colors (color, p1, p2,
    // p3: top left, top right, bottom left, bottom right) mixed across it, falling
    // off past its edge over color.w, at the strength in p0.z.
    if (kind > 9.5) {
        let d = max(sd_round(p, half, in.p0.y), 0.0);
        let k = max(1.0 - d / max(in.color.w, 1.0), 0.0);
        let a = k * k * opacity;
        let u = clamp((p + half) / max(in.rect.zw, vec2<f32>(1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
        let top = mix(in.color.rgb, in.p1.rgb, u.x);
        let bottom = mix(in.p2.rgb, in.p3.rgb, u.x);
        return vec4<f32>(mix(top, bottom, u.y) * a, a);
    }

    // 9: the Island's rim (rim.rs): two lights along the edge, the comet over them,
    // and a soft warm light either side of the line.
    if (kind > 8.5) {
        let r = min(in.p0.y, min(half.x, half.y));
        let d = abs(sd_round(p, half, r));
        let u = outline_turn(p, half, r);
        let mixed = 0.5 + 0.5 * cos(6.2831853 * (u - in.p1.x));
        let warm_w = mixed * mixed;
        let cool_w = (1.0 - mixed) * (1.0 - mixed);
        let lit = warm_w + cool_w;
        let light = (in.color.rgb * warm_w + in.p3.rgb * cool_w) / max(lit, 1e-4);
        let line = clamp(0.5 - (d - in.p2.x * 0.5) / aa, 0.0, 1.0);
        let rim_a = line * in.p1.w * lit;
        let reach = max(1.0 - d / max(in.p2.y, 0.5), 0.0);
        let glow_a = in.p3.w * lit * reach * reach;
        let tail = in.p2.z;
        let behind = fract(in.p1.y - u + 1.0);
        let ahead = fract(u - in.p1.y + 1.0);
        let lead = tail / 32.0;
        var k = 0.0;
        if (tail > 0.0 && ahead < lead) {
            k = 1.0 - ahead / lead;
        } else if (behind < tail) {
            let t = 1.0 - behind / tail;
            k = t * t;
        }
        let comet_line = clamp(0.5 - (d - in.p2.x * 0.8) / aa, 0.0, 1.0);
        let comet_a = min(k * in.p1.z * comet_line, 1.0);
        let comet_c = mix(vec3<f32>(1.0), in.color.rgb, in.p2.w);
        let rgb = light * rim_a + in.color.rgb * glow_a + comet_c * comet_a;
        let alpha = clamp(rim_a + glow_a + comet_a, 0.0, 1.0);
        return vec4<f32>(rgb, alpha) * opacity;
    }

    // 6: fill, or an outline `p2.x` wide centered on the edge (UI controls, focus)
    if (kind > 5.5 && kind < 6.5) {
        var d = sd_round(p, half, in.p0.y);
        if (in.p2.x > 0.0) {
            d = abs(d) - in.p2.x * 0.5;
        }
        let a = clamp(0.5 - d / aa, 0.0, 1.0) * opacity;
        return in.color * a;
    }

    // 7: glyph, one atlas texel per pixel (quads are pixel aligned), or stretched p2.x
    // times. Its edge is corrected for the ground's luminance in p0.y, so it reads as
    // in sRGB.
    if (kind > 6.5 && kind < 7.5) {
        let stretched = in.p2.x > 0.0;
        let local = floor(in.pos.xy - in.rect.xy);
        if (!stretched && (any(local < vec2<f32>(0.0)) || any(local >= in.p1.zw))) {
            discard;
        }
        let o = in.color.a * opacity;
        if (o <= 0.0) {
            discard;
        }
        let ink = in.color.rgb / max(in.color.a, 1e-6);
        var glyph = 0.0;
        if (stretched) {
            glyph = glyph_between(in.p1, (in.pos.xy - in.rect.xy) / in.p2.x - vec2<f32>(0.5));
        } else {
            glyph = textureLoad(content, vec2<i32>(in.p1.xy + local), 0).r;
        }
        let a = glyph_cover(glyph * o, dot(ink, vec3<f32>(0.2126, 0.7152, 0.0722)), in.p0.y);
        return vec4<f32>(ink * a, a);
    }

    // 8: picture (straight alpha, sRGB texture), the part `color` names (left, top,
    // right, bottom; a mirror runs backward), cut to the chamfer or rounded by p2.y,
    // and to its frame (p1, rounded by p2.z) where p2.w is 1. Wherever it is not
    // whole (faded, or an icon's soft edge), it blends as the snapshots blend it,
    // over a ground of luminance p2.x; over another picture (a
    // slideshow's next slide, p2.x below 0), as light. The raster does the same sums
    // (`sheet::raster`, `lay_picture`).
    if (kind > 7.5) {
        var d = sd_chamfer(p, half, in.p0.y);
        if (in.p2.y > 0.0) {
            let r = min(in.p2.y, min(half.x, half.y));
            let q = abs(p) - half + vec2<f32>(r);
            d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
        }
        if (in.p2.w > 0.5) {
            let frame = in.p1.zw * 0.5;
            d = max(d, sd_round(in.pos.xy - (in.p1.xy + frame), frame, in.p2.z));
        }
        let coverage = clamp(0.5 - d / aa, 0.0, 1.0);
        let across = (p + half) / max(in.rect.zw, vec2<f32>(1.0));
        let uv = mix(in.color.xy, in.color.zw, across);
        let c = textureSampleLevel(content, samp, uv, 0.0);
        var a = c.a * coverage * opacity;
        if (a < 0.999 && in.p2.x >= 0.0) {
            a = glyph_cover(a, dot(c.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), in.p2.x);
        }
        return vec4<f32>(c.rgb * a, a);
    }

    // 5: solid rect (lab overlay)
    if (kind > 4.5) {
        return in.color;
    }

    // 2, 3: ring and arc
    if (kind > 1.5 && kind < 3.5) {
        let radius = in.p2.x;
        let width = in.p2.y;
        let d = abs(length(p) - radius) - width * 0.5;
        var a = clamp(0.5 - d / aa, 0.0, 1.0);
        let turn = turn_of(p);
        if (kind < 2.5) {
            var c = vec3<f32>(1.0) * a * opacity;
            let near = 1.0 - smoothstep(0.0, 0.04, turn_distance(turn, in.p2.z));
            let glint_d = abs(length(p) - radius) - width * 0.8;
            let glint_a = clamp(0.5 - glint_d / aa, 0.0, 1.0) * near * in.p2.w;
            c += mix(vec3<f32>(1.0), g.accent.rgb, 0.6) * glint_a;
            let alpha = max(a * opacity, glint_a);
            return vec4<f32>(c, alpha);
        }
        // Arc: inside [start, start + sweep], with soft ends.
        let start = in.p2.z;
        let sweep = in.p2.w;
        let rel = fract(turn - start + 1.0);
        let ends = smoothstep(0.0, 0.01, rel) * (1.0 - smoothstep(sweep - 0.01, sweep, rel));
        let inside = select(0.0, ends, rel <= sweep);
        a = a * inside * opacity;
        return vec4<f32>(g.accent.rgb * a, a);
    }

    let d = sd_round(p, half, in.p0.y);
    let coverage = clamp(0.5 - d / aa, 0.0, 1.0);
    if (coverage <= 0.0) {
        discard;
    }
    let uv01 = (p + half) / max(in.rect.zw, vec2<f32>(1.0));

    // 4: thumbnail, a procedural stand-in for a game frame, with blur-up.
    if (kind > 3.5) {
        let blur = max(in.p2.x * g.scale / max(in.rect.w, 1.0), 0.002);
        var c = mix(g.sky0.rgb, g.glow.rgb, smoothstep(0.0, 0.6, uv01.y));
        c = mix(c, g.accent.rgb, smoothstep(0.6, 1.0, uv01.y));
        let aspect = in.rect.z / max(in.rect.w, 1.0);
        let sun = distance(vec2<f32>(uv01.x * aspect, uv01.y), vec2<f32>(0.7 * aspect, 0.55)) - 0.16;
        c = mix(c, g.text.rgb, (1.0 - smoothstep(-blur, blur, sun)) * 0.9);
        let hill = 0.68 + 0.05 * sin(uv01.x * 9.0) + 0.03 * sin(uv01.x * 23.0);
        c = mix(c, g.sky2.rgb, smoothstep(hill - blur, hill + blur, uv01.y));
        // Blur also pulls detail toward the frame's average.
        let mean = (g.sky0.rgb + g.glow.rgb + g.accent.rgb) / 3.0;
        c = mix(c, mean, clamp(in.p2.x / 24.0, 0.0, 0.6));
        let a = coverage * opacity;
        return vec4<f32>(c * a, a);
    }

    // 1: liquid glass (lens.rs). Along the bezel the backdrop is read from further
    // out along the edge's normal, red a little further than blue.
    let e = lens_edge(p, half, in.p0.y);
    let inset = e.z;
    var bezel = g.lens.x * g.scale;
    var refraction = g.lens.y * g.scale;
    let room = 0.5 * min(half.x, half.y);
    if (bezel > room && bezel > 0.0) {
        refraction = refraction * room / bezel;
        bezel = room;
    }
    var bend = 0.0;
    if (bezel > 0.0) {
        let x = clamp(1.0 - inset / bezel, 0.0, 1.0);
        bend = x * x;
    }
    let shift = e.xy * refraction * bend / g.screen;
    let screen_uv = in.pos.xy / g.screen;
    var back = vec3<f32>(
        textureSampleLevel(src, samp, screen_uv + shift * (1.0 + g.lens.z), 0.0).r,
        textureSampleLevel(src, samp, screen_uv + shift, 0.0).g,
        textureSampleLevel(src, samp, screen_uv + shift * (1.0 - g.lens.z), 0.0).b,
    );
    let lum = dot(back, vec3<f32>(0.2126, 0.7152, 0.0722));
    back = mix(vec3<f32>(lum), back, g.shadow_geo.w);
    // A bright picture is held back (blend::held_back), so what is on the glass reads.
    let knee = 0.5 * g.extras.z;
    if (knee > 0.0 && lum > knee) {
        back *= (knee + knee * (1.0 - exp(-(lum - knee) / knee))) / lum;
    }
    let alpha = in.p3.x;
    var c = mix(back, g.tint.rgb, alpha);

    // Sky light inside the rim, strongest at the top.
    let top = clamp((p.y + half.y) / max(in.rect.w * 0.5, 1.0), 0.0, 1.0);
    c += g.glow.rgb * g.glass.z * (1.0 - top);

    // Glint band: travels along the diagonal, tilted from vertical.
    if (in.p1.y > 0.0) {
        let diag = length(in.rect.zw);
        let center = -half + in.p1.x * in.rect.zw;
        let theta = radians(in.p1.w);
        let n = vec2<f32>(cos(theta), sin(theta));
        let dist = dot(p - center, n) / max(in.p1.z * diag * 0.5, 0.5);
        let band = exp(-dist * dist * 3.0);
        let light = mix(vec3<f32>(1.0), g.lit.rgb, in.p3.y);
        c += light * in.p1.y * band;
    }

    // Edges come from light: a hairline all round, lit by the cool light (rim_light),
    // and the curved edge catching the light where it faces it, a weaker reflection
    // on the far side (lens.rs: highlight).
    let rim = 1.0 - smoothstep(0.0, 1.5 * g.scale, abs(d + 0.75 * g.scale));
    let rim_color = mix(vec3<f32>(1.0), g.glow.rgb, g.extras.y);
    c += rim_color * g.glass.y * in.p3.z * rim;
    let facing_sheen = dot(e.xy, g.light.xy);
    c += rim_color * g.glass.x * bend * (0.625 + 0.375 * facing_sheen);
    let width = g.lens.w * g.scale;
    if (width > 0.0 && inset >= 0.0) {
        let along = clamp(1.0 - inset / width, 0.0, 1.0);
        let facing = dot(e.xy, g.light.xy);
        let lit = (g.light.z * pow(max(facing, 0.0), 2.0) + g.light.w * pow(max(-facing, 0.0), 2.0)) * in.p3.z;
        c += vec3<f32>(1.0) * lit * along * along * coverage;
    }

    // The pointer is a light (lens.rs: pointer): the edge near it turns to its
    // light, a little more where it faces it, and the glass under it faintly. Mixed in, not
    // added, so it shows on white glass too.
    if (g.pointer.z > 0.0 && inset >= 0.0) {
        let to = g.pointer.xy - in.pos.xy;
        let dist = length(to);
        let near = exp(-pow(dist / max(g.pointer.w, 1e-3), 2.0));
        var facing = 0.0;
        if (dist > 1e-3) {
            facing = dot(e.xy, to) / dist;
        }
        var line = 0.0;
        if (g.pointer_look.x > 0.0) {
            let along = clamp(1.0 - inset / g.pointer_look.x, 0.0, 1.0);
            line = g.pointer_look.y * near * along * along * (0.75 + 0.25 * facing);
        }
        let hand = mix(vec3<f32>(1.0), g.lit.rgb, g.pointer_look.w);
        let k = min((line * coverage + g.pointer_look.z * near) * g.pointer.z, 1.0);
        c = mix(c, hand, k);
    }

    // Grain keeps dark gradients from banding. Multiplicative, so it scales with
    // brightness instead of swamping dark linear values.
    c *= 1.0 + (hash(floor(in.pos.xy)) - 0.5) * 2.0 * g.glass.w;

    c *= in.p0.w;
    // Fading, it hides what is under it ahead of what it holds (lens.rs: body).
    let shown = clamp(opacity, 0.0, 1.0);
    let a = coverage * (1.0 - (1.0 - shown) * (1.0 - shown));
    return vec4<f32>(c * a, a);
}

// ---- the intro: lit as welcome.rs lights it -----------------------------------------

const TAU: f32 = 6.283185307;
const HALF_PI: f32 = 1.570796327;
// welcome::FALL: the ground's lights fall off as exp(-FALL d²) to none at their edge.
const FALL: f32 = 3.2;
// welcome::VIGNETTE_SPAN: the ground's vignette reaches its darkest this far out, in
// half the window's width and height.
const VIGNETTE_SPAN: f32 = 1.69;

// A color's luminance in linear light (blend::luminance).
fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// welcome::smoothstep: safe where its edges meet.
fn ss(a: f32, b: f32, x: f32) -> f32 {
    if (b <= a) {
        return select(0.0, 1.0, x >= b);
    }
    let u = clamp((x - a) / (b - a), 0.0, 1.0);
    return u * u * (3.0 - 2.0 * u);
}

// welcome::phi: the share of a unit Gaussian below `x`. Clamped at welcome::PHI_WHOLE
// first: deep inside a shape the cube's tanh overflows to NaN on some drivers (DX12
// on an RX 9070 XT), and max(NaN, 0) is 0, so the shape vanished.
fn phi(x: f32) -> f32 {
    let y = clamp(x, -8.0, 8.0);
    return 0.5 * (1.0 + tanh(0.7978845608 * (y + 0.044715 * y * y * y)));
}

// welcome::across: how much of a pixel a band `half` px each side of its centreline
// covers, the pixel's centre `d` px from it.
fn band_cover(d: f32, half: f32) -> f32 {
    return clamp(min(d + 0.5, half) - max(d - 0.5, -half), 0.0, 1.0);
}

// `c` (sRGB) at `a`, premultiplied, laid down over the night to read as in sRGB.
fn over(c: vec3<f32>, a: f32) -> vec4<f32> {
    let lin = srgb_to_linear(c);
    let k = glyph_cover(clamp(a, 0.0, 1.0), luma(lin), luma(srgb_to_linear(g.intro_night.rgb)));
    return vec4<f32>(lin * k, k);
}

// `top` over `under`, both premultiplied.
fn atop(top: vec4<f32>, under: vec4<f32>) -> vec4<f32> {
    return top + under * (1.0 - top.a);
}

// welcome::ink_at: the ink `u` along its stops, sRGB.
fn ink_at(u: f32) -> vec3<f32> {
    let x = clamp(u, 0.0, 1.0);
    for (var k = 0u; k < 3u; k = k + 1u) {
        let a = g.intro_ink[k];
        let b = g.intro_ink[k + 1u];
        if (x <= b.a || k == 2u) {
            return mix(a.rgb, b.rgb, clamp((x - a.a) / max(b.a - a.a, 1e-6), 0.0, 1.0));
        }
    }
    return g.intro_ink[3].rgb;
}

// welcome::ink_down: the ink at `y` down its span from `top`, `height` tall.
fn ink_down(y: f32, top: f32, height: f32) -> vec3<f32> {
    return ink_at((y - top) / max(height, 1.0));
}

// welcome::over_letters: over the letters' cover `under`, what a line's `a` adds.
fn over_letters(a: f32, under: f32) -> f32 {
    if (a <= under || under >= 1.0) {
        return 0.0;
    }
    return (a - under) / (1.0 - under);
}

// The intro's field under this pixel as its four bytes; outside it, none of a path
// (255) and no letters.
fn field_at(in: ItemOut) -> vec4<u32> {
    let uv = (in.pos.xy - in.rect.xy) / max(in.rect.zw, vec2<f32>(1.0));
    if (any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) {
        return vec4<u32>(0u, 0u, 0u, 255u);
    }
    let size = vec2<f32>(textureDimensions(content));
    let texel = vec2<i32>(clamp(floor(uv * size), vec2<f32>(0.0), size - vec2<f32>(1.0)));
    return vec4<u32>(round(textureLoad(content, texel, 0) * 255.0));
}

// The quadratic curve's point `t` along, from `dv` (its start less p), as squared
// distance (welcome::bezier_distance).
fn bez_at(t: f32, dv: vec2<f32>, cv: vec2<f32>, bv: vec2<f32>) -> f32 {
    let u = clamp(t, 0.0, 1.0);
    let v = dv + (cv + bv * u) * u;
    return dot(v, v);
}

// welcome::bezier_distance: from `p` to the quadratic curve from `a` to `c` pulled by
// `b` (Inigo Quilez's closed form).
fn bezier_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
    let av = b - a;
    let bv = a - 2.0 * b + c;
    let cv = av * 2.0;
    let dv = a - p;
    let kk = 1.0 / max(dot(bv, bv), 1e-12);
    let kx = kk * dot(av, bv);
    let ky = kk * (2.0 * dot(av, av) + dot(dv, bv)) / 3.0;
    let kz = kk * dot(dv, av);
    let pp = ky - kx * kx;
    let q = kx * (2.0 * kx * kx - 3.0 * ky) + kz;
    let h = q * q + 4.0 * pp * pp * pp;
    if (h >= 0.0) {
        let hs = sqrt(h);
        let x = vec2<f32>((hs - q) * 0.5, (-hs - q) * 0.5);
        let uv = sign(x) * pow(abs(x), vec2<f32>(1.0 / 3.0));
        return sqrt(bez_at(uv.x + uv.y - kx, dv, cv, bv));
    }
    let z = sqrt(-pp);
    let v = acos(clamp(q / (pp * z * 2.0), -1.0, 1.0)) / 3.0;
    let m = cos(v);
    let n = sin(v) * 1.732050808;
    return sqrt(min(bez_at((m + m) * z - kx, dv, cv, bv), bez_at((-n - m) * z - kx, dv, cv, bv)));
}

// welcome::glint_distance: how far `p` is outside the glint centred on `c` with half
// width and height `arms` (negative inside), its sides pulled `pinch` toward it.
fn glint_distance(p: vec2<f32>, c: vec2<f32>, arms: vec2<f32>, pinch: f32) -> f32 {
    let q = abs(p - c);
    let w = max(arms.x, 1e-6);
    let h = max(arms.y, 1e-6);
    let b = vec2<f32>((1.0 - pinch) * w * 0.5, (1.0 - pinch) * h * 0.5);
    let d = bezier_distance(q, vec2<f32>(0.0, h), b, vec2<f32>(w, 0.0));
    var inside = false;
    if (q.x <= w) {
        let qa = w - 2.0 * b.x;
        let qb = 2.0 * b.x;
        var t = q.x / max(qb, 1e-6);
        if (abs(qa) > 1e-6) {
            t = (-qb + sqrt(max(qb * qb + 4.0 * qa * q.x, 0.0))) / (2.0 * qa);
        }
        let v = 1.0 - t;
        inside = q.y <= v * v * h + 2.0 * v * t * b.y;
    }
    return select(d, -d, inside);
}

// A band of light along a slanted line (welcome::Band::at): `band` its x at `top`,
// `top`, its lean and its width; `strength` at its line.
fn band_at(p: vec2<f32>, band: vec4<f32>, strength: f32) -> f32 {
    let off = (p.x - (band.x + band.z * (p.y - band.y))) / max(band.w, 1e-6);
    return strength * exp(-off * off);
}

fn intro_color(in: ItemOut) -> vec4<f32> {
    let kind = in.p0.x;
    let opacity = in.p0.z;
    let p = in.pos.xy;

    // 12: the ground (welcome::ground): the night's lights drifting (p1.x seconds),
    // darker toward the corners, at p1.y; over the flat night, at p1.z; over the app.
    if (kind < 12.5) {
        let w = in.rect;
        let t = in.p1.x;
        var c = g.intro_night.rgb;
        let floor_v = exp(-FALL);
        for (var k = 0u; k < 4u; k = k + 1u) {
            let l = g.intro_lights[k];
            let lc = g.intro_light_colors[k];
            let x = (l.x + g.intro_drift.x * l.w * sin(t * g.intro_drift.z + lc.a)) * w.z + w.x;
            let y = (l.y + g.intro_drift.y * l.w * cos(t * g.intro_drift.w + lc.a)) * w.w + w.y;
            let d = length(p - vec2<f32>(x, y)) / max(l.z * w.z, 1e-6);
            if (d < 1.0) {
                let v = (exp(-FALL * d * d) - floor_v) / (1.0 - floor_v) * g.intro_night.a;
                c = mix(c, lc.rgb, v);
            }
        }
        let uv = ((p - w.xy) / max(w.zw, vec2<f32>(1e-6)) - vec2<f32>(0.5)) * 2.0 / VIGNETTE_SPAN;
        let dark = g.intro_look.x * ss(g.intro_look.y, 1.0, min(length(uv), 1.0));
        let s = in.p1.y;
        let n = in.p1.z;
        let rgb = srgb_to_linear(dithered(c * (1.0 - dark), p)) * s + srgb_to_linear(g.intro_night.rgb) * n * (1.0 - s);
        return vec4<f32>(rgb, s + n * (1.0 - s)) * opacity;
    }

    // 13: the mark (welcome::mark), about its middle grown by p2.z and blurred by
    // p2.w: the ring (centre, radius, width in color; from p0.y turns, p0.w of
    // them written), the glint (p1; its pinch fade.w), the band of light (p3,
    // strength fade.x), its ink down the window (fade.yz).
    if (kind < 13.5) {
        let gr = max(in.p2.z, 1e-6);
        let q = in.p2.xy + (p - in.p2.xy) / gr;
        let sigma = max(in.p2.w, 1e-3);
        var ring = 0.0;
        if (in.p0.w > 0.0) {
            let dxy = q - in.color.xy;
            let rho = length(dxy);
            let dr = (rho - in.color.z) * gr;
            let half = in.color.w * 0.5 * gr;
            let band = max(phi((half - dr) / sigma) + phi((half + dr) / sigma) - 1.0, 0.0);
            let turn = fract((atan2(dxy.y, dxy.x) + HALF_PI) / TAU);
            let len = in.p0.w;
            var rel = fract(turn - in.p0.y);
            if (rel > (1.0 + len) * 0.5) {
                rel = rel - 1.0;
            }
            ring = band * phi(min(rel, len - rel) * TAU * rho * gr / sigma);
        }
        var glint = 0.0;
        if (in.p1.z > 0.0) {
            glint = phi(-glint_distance(q, in.p1.xy, in.p1.zw, in.fade.w) * gr / sigma);
        }
        let cover = max(ring, glint) * opacity;
        let ink = over(ink_down(p.y, in.fade.y, in.fade.z), cover);
        return atop(over(vec3<f32>(1.0), band_at(p, in.p3, in.fade.x) * cover), ink);
    }

    // 14: a line along its field's path (welcome::line): its stretch (color.zw of
    // color.x, the field reaching color.y), width p0.y, taper p1.xy, light along it
    // (p1.zw, p2.x), over the letters at p0.w; its ink down the window (p3.yz) or the
    // letter's (p2.z across) rising from p2.w to p3.x.
    if (kind < 14.5) {
        let f = field_at(in);
        if (f.a == 255u) {
            return vec4<f32>(0.0);
        }
        let s = f32((f.g << 8u) | f.b) / 65535.0 * in.color.x;
        let d = f32(f.a) / 254.0 * in.color.y;
        let tail = in.color.z;
        let head = in.color.w;
        if (head <= tail || s < tail - 1.0 || s > head + 1.0) {
            return vec4<f32>(0.0);
        }
        let x = clamp((s - tail) / (head - tail), 0.0, 1.0);
        let env = (1.0 - in.p1.x) + in.p1.x * ss(0.0, in.p1.y, x);
        let ends = clamp(s - tail + 0.5, 0.0, 1.0) * clamp(head - s + 0.5, 0.0, 1.0);
        var light = 1.0;
        if (in.p1.z < 1.0) {
            light = in.p1.z + (1.0 - in.p1.z) * ss(in.p1.w, in.p2.x, s);
        }
        let a = over_letters(band_cover(d, in.p0.y * env * 0.5) * ends * light, f32(f.r) / 255.0 * in.p0.w);
        var ink = ink_down(p.y, in.p3.y, in.p3.z);
        if (in.p2.y > 0.5) {
            let u = clamp((in.p2.w - p.y) / max(in.p2.w - in.p3.x, 1e-6), 0.0, 1.0);
            ink = mix(ink_at(in.p2.z), ink, ss(g.intro_look.z, g.intro_look.w, u));
        }
        return over(ink, a * opacity);
    }

    // 15: the greeting (welcome::greeting): its field's letters as far as the front
    // (color: front, wet edge, lean, baseline) has written, at p1.x; its ink across
    // (p0.y, p0.w); the band of light (p1.yzw, p2.x, strength p2.y).
    if (kind < 15.5) {
        let f = field_at(in);
        let order = p.x + (in.color.w - p.y) * in.color.z;
        let wet = clamp((in.color.x - order) / max(in.color.y, 1e-6), 0.0, 1.0);
        let a = f32(f.r) / 255.0 * wet * opacity;
        let ink = over(ink_at((p.x - in.p0.y) / max(in.p0.w, 1e-6)), a * in.p1.x);
        return atop(over(vec3<f32>(1.0), band_at(p, vec4<f32>(in.p1.yzw, in.p2.x), in.p2.y) * a), ink);
    }

    // 16: the Island's outline (welcome::outline): the Island (color), drawn p0.y
    // round from its left end, p0.w wide; its ink down the window (p1.xy).
    if (kind < 16.5) {
        let r = in.color;
        let rad = r.w * 0.5;
        let cl = r.x + rad;
        let cr = r.x + r.z - rad;
        let cy = r.y + rad;
        let straight = max(r.z - 2.0 * rad, 0.0);
        let quarter = rad * HALF_PI;
        let total = 2.0 * straight + 4.0 * quarter;
        var pos = 0.0;
        var d = 0.0;
        if (p.x < cl) {
            let th = atan2(p.y - cy, p.x - cl);
            pos = select(total - (2.0 * HALF_PI - th) * rad, (th + 2.0 * HALF_PI) * rad, th < 0.0);
            d = abs(length(p - vec2<f32>(cl, cy)) - rad);
        } else if (p.x > cr) {
            let th = atan2(p.y - cy, p.x - cr);
            pos = quarter + straight + (th + HALF_PI) * rad;
            d = abs(length(p - vec2<f32>(cr, cy)) - rad);
        } else if (p.y < cy) {
            pos = quarter + (p.x - cl);
            d = abs(p.y - r.y);
        } else {
            pos = 3.0 * quarter + straight + (cr - p.x);
            d = abs(p.y - (r.y + r.w));
        }
        let a = band_cover(d, in.p0.w * 0.5) * clamp(in.p0.y * total - pos + 0.5, 0.0, 1.0) * opacity;
        return over(ink_down(p.y, in.p1.x, in.p1.y), a);
    }

    // 17: a soft light (welcome::light) of color (sRGB, strength a) at p1.xy reaching
    // p1.z, added in sRGB over the night as the preview added it.
    let dist = length(p - in.p1.xy) / max(in.p1.z, 1e-6);
    if (dist >= 1.0) {
        return vec4<f32>(0.0);
    }
    let v = (1.0 - dist) * (1.0 - dist) * in.color.a * opacity;
    let gs = g.intro_night.rgb;
    return vec4<f32>(srgb_to_linear(min(gs + in.color.rgb * v, vec3<f32>(1.0))) - srgb_to_linear(gs), 0.0);
}

// ---- northern lights (aurora.rs, the same sums) -----------------------------------

fn au_hash(p: vec2<f32>) -> f32 {
    var q = fract(p.xyx * 0.1031);
    q = q + vec3<f32>(dot(q, q.yzx + vec3<f32>(33.33)));
    return fract((q.x + q.y) * q.z);
}

fn au_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return mix(
        mix(au_hash(i), au_hash(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(au_hash(i + vec2<f32>(0.0, 1.0)), au_hash(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y,
    );
}

// The sky `x` across and `e` over the horizon, in heights.
fn au_sky(in: ItemOut, x: f32, e: f32, fine: f32) -> vec3<f32> {
    let t = in.color.w;
    let glow = in.p2.rgb;
    let veil = in.p3.rgb;
    let crest = in.fade.rgb;
    let strength = in.p0.y;
    var c = mix(in.p1.rgb * 0.62, in.color.rgb, smoothstep(0.0, 0.75, e));
    c = c + glow * 0.16 * exp(-e * 5.0);
    if (fine > 0.0) {
        let p = vec2<f32>(x, e) * 46.0;
        let cell = floor(p);
        let h = au_hash(cell + 3.1);
        if (h > 0.9) {
            let at = vec2<f32>(au_hash(cell + 7.7), au_hash(cell + 19.3)) * 0.7 + 0.15;
            let d = p - cell - at;
            let beat = 0.55 + 0.45 * sin(t * (1.1 + 2.0 * au_hash(cell)) + h * 90.0);
            c = c + crest * exp(-dot(d, d) * 420.0) * beat * fine * (h - 0.9) * 9.0 * smoothstep(0.02, 0.25, e);
        }
    }
    for (var i = 0u; i < 3u; i = i + 1u) {
        let f = f32(i);
        let s = 1.7 + f * 2.37;
        let k = 1.0 + 0.22 * f;
        let slow = t * (0.05 + 0.014 * f);
        let u = x + (au_noise(vec2<f32>(x * 1.1 * k + s * 3.0, slow * 1.6)) - 0.5) * 0.42;
        let hem = 0.13 + 0.105 * f + 0.095 * sin(u * 1.75 * k + s * 1.9 + slow * 2.2)
            + 0.04 * sin(u * 4.3 * k - s - slow * 3.4);
        let d = e - hem;
        let lean = u + d * 0.1 * sin(s * 4.0);
        let ray = 0.55 * au_noise(vec2<f32>(lean * 13.0 + s * 9.0, slow * 3.0))
            + 0.45 * au_noise(vec2<f32>(lean * 37.0 + 60.0 - s * 5.0, slow * 5.5 + 4.0));
        let up = exp(-max(d, 0.0) / (0.13 + 0.3 * ray * ray));
        let below = exp(min(d, 0.0) * 17.0) * 0.2;
        let turn = 0.5 + 0.5 * sin(u * 2.3 + s * 5.1 + slow * 1.7);
        let lit = (0.16 + 0.84 * turn * turn) * (0.5 + 0.8 * ray);
        let hue = clamp(d / 0.42, 0.0, 1.0);
        var v = mix(crest * 0.8, veil, smoothstep(0.0, 0.22, hue));
        v = mix(v, glow, smoothstep(0.18, 0.95, hue));
        c = c + v * (up * smoothstep(-0.03, 0.012, d) + below) * lit * strength * (0.44 - 0.055 * f);
        let thread = d / 0.0055;
        c = c + crest * exp(-thread * thread) * lit * lit * strength * 0.1 * fine;
    }
    return c;
}

fn aurora(in: ItemOut) -> vec4<f32> {
    let uv = (in.pos.xy - in.rect.xy) / max(in.rect.zw, vec2<f32>(1.0));
    let aspect = in.rect.z / max(in.rect.w, 1e-6);
    let t = in.color.w;
    let e = in.p0.w - uv.y;
    let x = (uv.x - 0.5) * aspect + in.p1.w;
    var c = vec3<f32>(0.0);
    if (e >= 0.0) {
        c = au_sky(in, x, e, 1.0);
    } else {
        let down = -e;
        let near = clamp(down * 5.0, 0.0, 1.0);
        let z = 0.5 / max(down, 0.0006);
        let w = vec2<f32>((uv.x - 0.5) * aspect * z * 1.6, z * 1.6) + 200.0;
        let nx = au_noise(w * vec2<f32>(4.6, 3.2) + vec2<f32>(t * 0.22, t * 0.1) + 40.0) - 0.5
            + 0.45 * near * (au_noise(w * vec2<f32>(15.0, 10.0) + vec2<f32>(-t * 0.5, t * 0.4) + 40.0) - 0.5);
        let ny = au_noise(w * vec2<f32>(3.8, 5.0) + vec2<f32>(9.0 - t * 0.12, t * 0.26) + 40.0) - 0.5
            + 0.45 * near * (au_noise(w * vec2<f32>(12.0, 16.5) + vec2<f32>(t * 0.4, 3.0 + t * 0.6) + 40.0) - 0.5);
        let e2 = down * (1.0 - 0.15 * near) + abs(ny) * (0.05 + 0.16 * near);
        let hit = au_sky(in, x + nx * (0.05 + 0.1 * near), e2, 0.0);
        c = hit * mix(0.42, 0.9, exp(-down * 8.3)) * vec3<f32>(0.86, 0.95, 1.0);
    }
    let mist = exp(-abs(e) * 21.0) * 0.2 * in.p0.y;
    c = c + mix(in.p2.rgb, in.p3.rgb, 0.5) * mist;
    return vec4<f32>(c, 1.0) * in.p0.z;
}
