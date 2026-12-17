// Glint's BGRA pictures to NV12 for the encoder. BT.709's matrix in the
// stream's range, its rows from `Color::to_yuv` (weights of R, G, B, then the
// offset, all over 255). Luma for each pixel; chroma for each 2x2 block, sited at
// its left column as H.264, HEVC and AV1 assume: [1 2 1] / 4 across, [1 1] / 2 down.

cbuffer Color : register(b0) {
    float4 y_row;
    float4 cb_row;
    float4 cr_row;
    int4 size; // the encoded width and height; the picture may be larger
};

Texture2D<float4> picture : register(t0);

// One triangle over the whole target.
float4 vs(uint id : SV_VertexID) : SV_Position {
    float2 p = float2((id << 1) & 2, id & 2);
    return float4(p * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

// The picture's pixel at `p`, its edge repeated past the encoded size.
float3 rgb(int2 p) {
    return picture.Load(int3(clamp(p, int2(0, 0), size.xy - 1), 0)).rgb;
}

float ps_luma(float4 pos : SV_Position) : SV_Target {
    float3 c = rgb(int2(pos.xy));
    return dot(y_row.rgb, c) + y_row.a;
}

float2 ps_chroma(float4 pos : SV_Position) : SV_Target {
    int2 at = int2(pos.xy) * 2;
    float3 c = 0.0;
    [unroll] for (int dy = 0; dy < 2; dy++) {
        c += 0.25 * rgb(at + int2(-1, dy)) + 0.5 * rgb(at + int2(0, dy))
            + 0.25 * rgb(at + int2(1, dy));
    }
    c *= 0.5;
    return float2(dot(cb_row.rgb, c) + cb_row.a, dot(cr_row.rgb, c) + cr_row.a);
}
