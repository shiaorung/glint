// One layer of the scene (glint-compose). The same math as `mask.rs` and `cpu.rs`:
// signed distance to the mask, one pixel of antialiasing, a border inside the edge,
// sampling at pixel centers with the output's downscale filter (`filter.rs`),
// straight alpha over the frame. A turned layer
// is drawn in its own frame: its quad is turned about the pivot, and each
// pixel is turned back before the same math.

cbuffer Layer : register(b0) {
    float4 dest;         // x, y, w, h in frame pixels
    float4 uv;           // u0, v0, u1, v1
    float4 border_color; // straight r, g, b, a
    float2 frame;        // frame width, height
    float radius;        // corner radius or chamfer cut, px
    float border;        // border width, px
    float opacity;
    uint shape;          // 0 rect, 1 rounded, 2 circle, 3 chamfer
    float2 pad;
    float4 turn;         // pivot x, y in frame pixels; cosine, sine of the turn
    float4 sampling;     // source px per output px on x, y; source width, height
    uint filter;         // 0 bilinear, 1 bicubic, 2 Lanczos, 3 area
    float2 footprint;    // filter::footprint of each scale
    float pad2;
};

// filter.rs's MAX_TAPS: the most source pixels read on each axis.
#define MAX_TAPS 12
#define PI 3.14159265

Texture2D source : register(t0);
SamplerState linear_clamp : register(s0);

struct VsOut {
    float4 pos : SV_Position;
};

// A quad over the layer's rectangle, one pixel larger on every side so edge pixels
// whose centers fall just outside still get their antialiased coverage.
// Frame point `p` turned about the pivot by the layer's turn (`back`: the other way).
float2 turned(float2 p, float back) {
    float2 d = p - turn.xy;
    float s = turn.w * back;
    return turn.xy + float2(d.x * turn.z - d.y * s, d.x * s + d.y * turn.z);
}

VsOut vs(uint id : SV_VertexID) {
    float2 corner = float2(id & 1, id >> 1);
    float2 px = turned(dest.xy - 1.0 + corner * (dest.zw + 2.0), 1.0);
    VsOut o;
    o.pos = float4(px / frame * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

float boxed(float2 p, float2 half_size, float r) {
    float2 q = abs(p) - half_size + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float distance_to_edge(float2 p, float2 half_size) {
    if (shape == 1) {
        return boxed(p, half_size, min(radius, min(half_size.x, half_size.y)));
    }
    if (shape == 2) {
        return length(p) - min(half_size.x, half_size.y);
    }
    float d = boxed(p, half_size, 0.0);
    if (shape == 3) {
        float cut = min(radius, min(half_size.x, half_size.y));
        float diag = 0.70710678;
        float top_left = (cut - (p.x + half_size.x) - (p.y + half_size.y)) * diag;
        float bottom_right = (cut - (half_size.x - p.x) - (half_size.y - p.y)) * diag;
        d = max(d, max(top_left, bottom_right));
    }
    return d;
}

// filter.rs: how far from the sample point the filter reads, at footprint `s`.
float reach(float s) {
    if (filter == 1) {
        return 2.0 * max(s, 1.0);
    }
    if (filter == 2) {
        return 3.0 * max(s, 1.0);
    }
    return s * 0.5 + 0.5;
}

float catmull_rom(float x) {
    x = abs(x);
    if (x < 1.0) {
        return (1.5 * x - 2.5) * x * x + 1.0;
    }
    if (x < 2.0) {
        return ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0;
    }
    return 0.0;
}

float lanczos3(float x) {
    x = abs(x);
    if (x < 1e-5) {
        return 1.0;
    }
    if (x < 3.0) {
        float px = PI * x;
        return 3.0 * sin(px) * sin(px / 3.0) / (px * px);
    }
    return 0.0;
}

// filter.rs `weight`: a source pixel `d` px from the sample point, at footprint `s`.
float weight(float d, float s) {
    if (filter == 1) {
        return catmull_rom(d / max(s, 1.0));
    }
    if (filter == 2) {
        return lanczos3(d / max(s, 1.0));
    }
    return max(min(s * 0.5, d + 0.5) - max(-s * 0.5, d - 0.5), 0.0);
}

// filter.rs `sample`: premultiplied sums over the taps, back to straight color.
float4 filtered(float2 p) {
    int2 size = int2(sampling.zw);
    float2 r = float2(reach(footprint.x), reach(footprint.y));
    int2 first = int2(ceil(p - r - 0.5));
    int2 last = min(int2(floor(p + r - 0.5)), first + MAX_TAPS - 1);
    float4 sum = 0.0;
    float total = 0.0;
    [loop] for (int j = first.y; j <= last.y; j++) {
        float wy = weight(j + 0.5 - p.y, footprint.y);
        if (wy == 0.0) {
            continue;
        }
        [loop] for (int k = first.x; k <= last.x; k++) {
            float w = weight(k + 0.5 - p.x, footprint.x) * wy;
            if (w == 0.0) {
                continue;
            }
            float4 c = source.Load(int3(clamp(int2(k, j), 0, size - 1), 0));
            sum += w * float4(c.rgb * c.a, c.a);
            total += w;
        }
    }
    if (abs(total) < 1e-6) {
        return 0.0;
    }
    float alpha = saturate(sum.a / total);
    if (alpha < 1e-6) {
        return 0.0;
    }
    return float4(saturate(sum.rgb / sum.a), alpha);
}

float4 ps(VsOut i) : SV_Target {
    float2 pixel = turned(i.pos.xy, -1.0); // the pixel's center, in the layer's frame
    float2 half_size = dest.zw * 0.5;
    float d = distance_to_edge(pixel - (dest.xy + half_size), half_size);
    float alpha = saturate(0.5 - d) * opacity;
    if (alpha <= 0.0) {
        discard;
    }
    float2 t = (pixel - dest.xy) / dest.zw;
    float2 at = lerp(uv.xy, uv.zw, t);
    float4 s = filter == 0 ? source.SampleLevel(linear_clamp, at, 0) : filtered(at * sampling.zw);
    float edge = border > 0.0 ? saturate(0.5 + d + border) * border_color.a : 0.0;
    alpha *= s.a + (1.0 - s.a) * edge;
    return float4(lerp(s.rgb, border_color.rgb, edge), alpha);
}
