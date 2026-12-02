// The covers that hide a quick respawn (`cover/render.rs`). Compiled at run time (vs_5_0 /
// ps_5_0) from this file followed by `grace.hlsl` and `gate.hlsl`. Every pass is one full-screen
// triangle with the same root signature:
//   b0  28 root constants (`cover/timeline.rs` Constants)
//   t0  copy of the frame (when c2.w = 1)
//   t1  the fogs' two sheets (baked once by `ps_gate_bake`: r veins, g clouds; tiling)
//   s0  point clamp, s1 linear clamp, s2 linear wrap
//
// c0 = (time s, phase progress 0..1, phase 0 envelop / 1 hold / 2 dissipate, aspect w/h)
// c1 = (focus x, focus y: the character's usual screen position (uv); -, fogs: noise seed)
// c2 = (HDR10 paper white (nits), -, back buffer encoding (0 sRGB, 1 linear scRGB, 2 HDR10 PQ /
//       BT.2020), 1 when t0 holds this frame)
// c3 = (Grace: 1 for the veil, -, Grace: the current phase's length s / fogs: the palette, -)
// c4 = (-, -, -, Grace: seconds held covered)
// c5 = Grace: (body centre x, y on screen (uv), scale (reference distance / distance), 1 if valid)
// c6 = Grace: (-, the uncover's slowdown, the final ray's travel s, the timed letters' opacity
//      (-1 = not timed))
// "-" = unused, always 0.

#define RS "RootConstants(num32BitConstants=28, b0), " \
           "DescriptorTable(SRV(t0, numDescriptors=2)), " \
           "StaticSampler(s2, filter=FILTER_MIN_MAG_MIP_LINEAR, " \
           "addressU=TEXTURE_ADDRESS_WRAP, addressV=TEXTURE_ADDRESS_WRAP, " \
           "addressW=TEXTURE_ADDRESS_WRAP), " \
           "StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_POINT, " \
           "addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP, " \
           "addressW=TEXTURE_ADDRESS_CLAMP), " \
           "StaticSampler(s1, filter=FILTER_MIN_MAG_MIP_LINEAR, " \
           "addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP, " \
           "addressW=TEXTURE_ADDRESS_CLAMP)"

cbuffer Cover : register(b0) {
    float4 c0; float4 c1; float4 c2; float4 c3; float4 c4; float4 c5; float4 c6;
};
Texture2D<float4> frame_copy : register(t0);
Texture2D<float4> gate_sheets : register(t1);
SamplerState nearest : register(s0);
SamplerState lin : register(s1);
SamplerState wrap : register(s2);

struct VsOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

[RootSignature(RS)]
VsOut vs_main(uint id : SV_VertexID) {
    VsOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return o;
}

// Keep the arithmetic as written: adjacent noise cells must compute the same value for a shared
// lattice corner, or frac turns a rounding difference into a jump across the cell boundary.
precise float hash13(float3 p3) {
    p3 = frac(p3 * 0.1031);
    p3 += dot(p3, p3.zyx + 31.32);
    return frac((p3.x + p3.y) * p3.z);
}

// ---- HDR10 (c2.z = 2): PQ (SMPTE ST 2084) values in BT.2020 ----
// Looks are designed on sRGB values. For HDR10, colours go to PQ with sRGB white at c2.x nits,
// frame reads are decoded to (unclipped) sRGB, and multipliers of the frame go through `pq_gain`.

bool out_pq() {
    return c2.z > 1.5;
}

static const float3x3 BT709_TO_BT2020 = {
    0.627404, 0.329283, 0.043313,
    0.069097, 0.919540, 0.011362,
    0.016391, 0.088013, 0.895595};
static const float3x3 BT2020_TO_BT709 = {
    1.660491, -0.587641, -0.072850,
    -0.124551, 1.132900, -0.008349,
    -0.018151, -0.100579, 1.118730};

float3 srgb_to_linear(float3 c) {
    c = max(c, 0.0);
    return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}

float3 linear_to_srgb(float3 c) {
    c = max(c, 0.0);
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

// Absolute luminance (nits) to PQ, and back.
float3 pq_encode(float3 nits) {
    float3 y = pow(max(nits, 0.0) / 10000.0, 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), 78.84375);
}

float3 pq_decode(float3 v) {
    float3 e = pow(saturate(v), 1.0 / 78.84375);
    return 10000.0 * pow(max(e - 0.8359375, 0.0) / (18.8515625 - 18.6875 * e), 1.0 / 0.1593017578125);
}

// An sRGB value (may exceed 1) to the HDR10 back buffer, and a back-buffer value to sRGB.
float3 pq_from_srgb(float3 srgb) {
    return pq_encode(mul(BT709_TO_BT2020, srgb_to_linear(srgb)) * c2.x);
}

float3 srgb_from_pq(float3 v) {
    return linear_to_srgb(mul(BT2020_TO_BT709, pq_decode(v)) / max(c2.x, 1.0));
}

// A multiplier `k` of the sRGB-encoded frame as a PQ multiplier with the same effect on paper
// white (PQ is close to a power law over the game's range, so it fits the other levels too).
float3 pq_gain(float3 k) {
    float white = pq_encode(c2.x).x;
    return pq_encode(srgb_to_linear(k) * c2.x) / white;
}

// A value read from the frame copy, as sRGB (decoded on HDR10).
float3 frame_in(float3 v) {
    return out_pq() ? srgb_from_pq(v) : v;
}

// The inverse: back to the back buffer's encoding.
float3 frame_out(float3 v) {
    return out_pq() ? pq_from_srgb(v) : v;
}

// The black fade (`black`): alpha-blended black, linear in and out, opaque while held.
[RootSignature(RS)]
float4 ps_black(VsOut i) : SV_Target {
    float a = c0.z < 0.5 ? c0.y : (c0.z < 1.5 ? 1.0 : 1.0 - c0.y);
    return float4(0.0, 0.0, 0.0, saturate(a));
}
