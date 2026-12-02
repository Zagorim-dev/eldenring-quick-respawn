// The Grace light (`grace` and `grace_veil`): one full-screen pass with dual-source blending
// (back buffer = SV_Target0.rgb + back buffer x SV_Target1.rgb), so it adds light, tints and
// darkens the world without reading it; plus the wave's light-up pass `ps_grace_light`. Colours
// are sRGB values, converted for linear (FP16) and HDR10 back buffers by `grace_out`.

struct GraceOut {
    float4 light : SV_Target0;
    float4 keep : SV_Target1;
};

// sRGB value to the back buffer's encoding (cheap fit of the sRGB curve for FP16 targets).
float3 grace_out(float3 srgb) {
    if (out_pq()) {
        return pq_from_srgb(srgb);
    }
    return c2.z > 0.5 ? srgb * srgb * (0.3 + 0.7 * srgb) : srgb;
}

static const float3 GR_CORE = float3(1.0, 0.99, 0.95);
static const float3 GR_LIGHT = float3(1.0, 0.937, 0.749);
static const float3 GR_GOLD = float3(1.0, 0.933, 0.620);
static const float3 GR_MOTE = float3(0.95, 0.89, 0.71);
static const float3 GR_FLAKE = float3(0.58, 0.67, 0.36);
// The fading world's warm cast.
static const float3 GR_TINT = float3(1.0, 0.90, 0.72);

// 2D value noise in 0..1 (4 hashes).
float gr_noise(float2 x) {
    float2 i = floor(x);
    float2 f = frac(x);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash13(float3(i, 7.0));
    float b = hash13(float3(i + float2(1.0, 0.0), 7.0));
    float c = hash13(float3(i + float2(0.0, 1.0), 7.0));
    float d = hash13(float3(i + float2(1.0, 1.0), 7.0));
    return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
}

// The wisp sheet: x = soft density (0..1), y = thin bright strands. Two layers stretched
// upright, scrolling up at different rates, with a slow sideways sway.
float2 gr_wisps(float2 q, float t) {
    float2 a = float2(q.x * 3.2, q.y * 1.3 - t * 0.33);
    a.x += 0.35 * sin(a.y * 1.7 + t * 0.4);
    float n1 = gr_noise(a) * 0.65 + gr_noise(a * 2.07 + 5.3) * 0.35;
    float2 b = float2(q.x * 5.1 + 3.0, q.y * 2.0 - t * 0.52);
    b.x += 0.25 * sin(b.y * 2.3 - t * 0.5);
    float n2 = gr_noise(b);
    float r1 = saturate(1.0 - abs(n1 * 2.0 - 1.0));
    float r2 = saturate(1.0 - abs(n2 * 2.0 - 1.0));
    float body = n1 * 0.6 + n2 * 0.4;
    // Strands only where the sheet is dense: patches of wisps, not an even mesh of contours.
    float strands = (pow(r1, 10.0) * 0.8 + pow(r2, 14.0) * 0.5) * smoothstep(0.4, 0.7, body);
    return float2(body, strands);
}

// Wandering motes: sparse points on two grids, each drifting on its own slow loop and rising a
// little; layer 1 has some olive-gold flakes.
float3 gr_motes(float2 q, float t) {
    float3 sum = 0.0;
    [unroll] for (int layer = 0; layer < 2; layer++) {
        float scale = 14.0 + 8.0 * layer;
        float2 g = (q - float2(0.0, t * (0.03 + 0.015 * layer))) * scale;
        float2 cell = floor(g);
        float h = hash13(float3(cell, 23.0 + layer));
        float2 pos = 0.5 + 0.28 * float2(sin(t * (0.6 + h) + h * 20.0),
            sin(t * (0.45 + 0.7 * h) + h * 31.0));
        float dist = length(frac(g) - pos) / scale;
        float twinkle = 0.6 + 0.4 * sin(t * (2.0 + 2.0 * h) + h * 40.0);
        float lit = step(0.8, h) * exp(-dist * dist / (0.0015 * 0.0015)) * twinkle * 1.4;
        sum += lit * (layer == 1 && h > 0.93 ? GR_FLAKE : GR_MOTE);
    }
    return sum;
}

// Golden dust around the ember: GR_DUST specks rising slowly from beside it, each on its own
// loop, fading in and out over its life. q relative to the ember, screen heights.
static const int GR_DUST = 4;
static const float GR_DUST_X[4] = { -0.034, 0.021, -0.011, 0.041 };
static const float GR_DUST_PERIOD[4] = { 2.7, 3.3, 2.3, 3.0 };
float3 gr_dust(float2 q, float t) {
    float3 sum = 0.0;
    [unroll] for (int k = 0; k < GR_DUST; k++) {
        float life = frac(t / GR_DUST_PERIOD[k] + k * 0.29);
        float2 pos = float2(GR_DUST_X[k] + 0.01 * sin(t * (0.8 + 0.15 * k) + k * 2.1)
            + 0.012 * life * (k & 1 ? 1.0 : -1.0), -0.015 + 0.12 * life);
        float2 d = q - pos;
        float fade = sin(3.14159 * life);
        float twinkle = 0.75 + 0.25 * sin(t * (3.1 + k) + k * 1.7);
        float dd = dot(d, d);
        // Bright point plus a faint halo, so a 2 px speck reads on black without blooming.
        float speck = 1.8 * exp(-dd / (0.0014 * 0.0014)) + 0.12 * exp(-dd / (0.005 * 0.005));
        sum += (k == 2 ? GR_GOLD : GR_MOTE) * speck * fade * fade * twinkle;
    }
    return sum;
}

// The ember at f (relative to it, screen heights): a small near-white core in a cream-gold
// glow, with a short tongue torn by the wisp sheet `w`. `warm` 0..1 turns its colours toward a
// warmer gold (core first), `lum` scales its light.
static const float3 GR_WARM_CORE = float3(1.0, 0.88, 0.55);
static const float3 GR_WARM_LIGHT = float3(1.0, 0.78, 0.4);
static const float3 GR_WARM_GOLD = float3(1.0, 0.66, 0.22);
float3 gr_ember_lit(float2 f, float t, float2 w, float warm, float lum) {
    float flick = 1.0 + 0.06 * sin(t * 9.1) + 0.04 * sin(t * 13.7 + 1.3);
    float2 e = float2(f.x / 0.009, (f.y - 0.004) / (0.016 * flick));
    float core = exp(-dot(e, e));
    float up = max(f.y, 0.0);
    float tx = f.x / (0.004 + 0.18 * up);
    float tongue = exp(-tx * tx) * smoothstep(-0.006, 0.004, f.y)
        * (1.0 - smoothstep(0.015, 0.06 * flick, f.y)) * (0.35 + 1.2 * w.y + 0.35 * w.x);
    // Tight glow only (gone by the edge of the caller's box); the wide glow is drawn everywhere.
    float glow = exp(-length(f) / 0.025) * 0.45;
    float wl = saturate(warm * 1.5 - 0.5 * saturate(length(f) / 0.03));
    return (lerp(GR_CORE, GR_WARM_CORE, wl) * core * 1.3
        + lerp(GR_LIGHT, GR_WARM_LIGHT, wl) * tongue * 0.7
        + lerp(GR_GOLD, GR_WARM_GOLD, wl) * glow) * lum;
}

float3 gr_ember(float2 f, float t, float2 w) {
    return gr_ember_lit(f, t, w, 0.0, 1.0);
}

// ---- The cover (`ps_grace`) ----
// Coming in: the world's colour drains, then it cross-fades to dark while motes of light gather
// into a spark at the character (`g4_gather`); the "YOU DIED" letters keep their colour.
// Covered, on the covered clock (c4.w): near-black smoke with drifting motes and out-of-focus
// specks (`g4_bokeh`), a slow push-in on the flame (`g4_push`), and three stages:
// 1. The first strand of light reaches the spark, which grows into the flame (G4_GROW_S).
// 2. A strand lands every G4_STRAND_EVERY_S until the reveal is released; each makes the flame
//    pulse, grow and warm a little, and builds the circle of grace around it (`g4_ring`).
// 3. At the release no new strand starts. The flame flares (G4_FLARE_S), the circle closes, and
//    the Grace wave (`g4_wave`) expands from the flame past the screen with the world coming back
//    behind it, lit as it passes (`ps_grace_light`). A shimmer stays on the character.
// c3.z = the current phase's length (s); c2.w = 1 when t0 holds this frame.
static const float3 G4_CORE = float3(1.0, 0.894, 0.62);
static const float3 G4_GLOW = float3(0.784, 0.541, 0.18);
static const float3 G4_DEEP = float3(0.29, 0.18, 0.043);
// Seconds over which the overlay's alpha rises 0 -> 1 on the way in.
static const float G4_ENTRY_S = 0.3;
// The flame's size (1 = the ember): the spark, the vessel the first strand forms, the full
// flame; seconds the vessel's growth takes. Each later strand adds G4_INFUSE_STEP of what is
// left up to G4_FULL_SIZE.
static const float G4_SPARK_SIZE = 0.3;
static const float G4_VESSEL_SIZE = 1.0;
static const float G4_FULL_SIZE = 1.6;
static const float G4_GROW_S = 0.3;
// Strands (covered seconds): the first landing, the interval between landings, the travel from
// the screen edge, the ease-in of each one's growth and warmth, the share of the remaining
// warmth and size each adds, its pulse. G4_STRANDS = the fixed paths the wave and the outgoing
// trails follow.
static const int G4_STRANDS = 4;
static const float G4_FIRST_LAND_S = 0.4;
static const float G4_STRAND_EVERY_S = 0.26;
static const float G4_STRAND_TRAVEL_S = 0.4;
static const float G4_INFUSE_S = 0.2;
static const float G4_INFUSE_STEP = 0.12;
static const float G4_PULSE_S = 0.25;
// A reveal released before the first strand landed plays it over at most G4_CATCH_UP_S real
// seconds; then the flare, then the wave. Mirrored by `cover/timeline.rs` `grace_wave_started`.
static const float G4_CATCH_UP_S = 0.35;
static const float G4_FLARE_S = 0.12;
// Outgoing trails' gain (delicate: they cross the revealed world).
static const float G4_TRAIL_GAIN = 0.4;
// The Grace wave (`g4_wave`), on the uncover's clock x (seconds after the flare / the slowdown /
// G4_WAVE_S): its radius eases from G4_WAVE_START to G4_WAVE_REACH (past the screen's corners);
// the revealed area catches up with it within G4_WAVE_CATCH, the world fading in over a band
// G4_WAVE_SOFT.x -> .y wide behind it. Its edge grows irregular over the first G4_WAVE_IRREG of
// its travel and runs G4_GUIDE_LEAD further ahead along the strands' paths.
static const float G4_WAVE_S = 0.32;
static const float G4_WAVE_START = 0.02;
static const float G4_WAVE_REACH = 1.35;
static const float G4_WAVE_CATCH = 0.05;
static const float2 G4_WAVE_SOFT = float2(0.03, 0.2);
static const float G4_WAVE_IRREG = 0.3;
static const float G4_GUIDE_LEAD = 0.03;
// The wave's rim: half-width (screen heights) at the start and added over its travel; peak
// gain; light G4_WAVE_FAINT of the peak at birth, full by x = G4_WAVE_BRIGHTEN, fading out over
// G4_WAVE_FADE. The light-up follows the same envelope.
static const float2 G4_WAVE_RIM_W = float2(0.0025, 0.004);
static const float G4_WAVE_RIM_GAIN = 0.6;
static const float G4_WAVE_FAINT = 0.25;
static const float G4_WAVE_BRIGHTEN = 0.45;
static const float2 G4_WAVE_FADE = float2(0.6, 0.95);
// The wave's light on the world (`ps_grace_light`, dst x (1 + f)): peak f just behind the rim,
// the warmth left inside, the tint.
static const float G4_LIGHT_PEAK = 0.3;
static const float G4_LIGHT_REST = 0.07;
static const float3 G4_LIGHT_TINT = float3(1.0, 0.86, 0.62);
// Desaturation of the world just behind the rim.
static const float G4_WAVE_DESAT = 0.3;
// Desaturation reached over the first half of the fade-in (the banner's red letters excepted).
static const float G4_DRAIN = 0.85;
// Gathering motes: count, seconds each takes to spiral in to the spark (cover seconds), and
// how long each arrival brightens the spark.
static const int G4_GATHER = 10;
static const float G4_GATHER_S = 0.5;
static const float G4_GATHER_PULSE_S = 0.15;
// Hold camera: G4_PUSH more scale over G4_PUSH_S covered seconds, frozen at the release.
static const float G4_PUSH = 0.035;
static const float G4_PUSH_S = 3.0;
// Out-of-focus specks near the camera: count, gain, outward drift relative to the push-in.
static const int G4_BOKEH = 4;
static const float G4_BOKEH_GAIN = 0.02;
static const float G4_BOKEH_PARALLAX = 6.0;
// The flame's wide bloom in the dark (swells with each landing's pulse and the flare).
static const float G4_BLOOM_GAIN = 0.008;
static const float G4_BLOOM_R = 0.15;
// Radius of the flame's draw window (screen heights); its contents are faded to 0 before it.
static const float G4_FLAME_R = 0.17;
// Length of a guidance ray behind its head (screen heights).
static const float G4_WISP_LEN = 0.75;
// Guidance rays, four ribbons each: widest half-width (screen heights); width ratios; texture
// repeats per ribbon; u / v scroll (texture widths per second); cells per texture; the
// texture's grey base relative to its veins; gain.
static const float G4_RAY_HALF_W = 0.027;
static const float G4_RAY_WIDTH[4] = { 1.0, 0.5, 2.0, 1.0 };
static const float G4_RAY_REPEAT[4] = { 1.6, 0.8, 1.2, 0.6 };
static const float G4_RAY_SCROLL_U[4] = { 0.05, 0.025, 0.05, 0.025 };
static const float G4_RAY_SCROLL_V[4] = { 0.03, 0.035, 0.03, 0.035 };
// Few cells along the ray, so the veins become lengthwise streaks.
static const float G4_RAY_CELLS_U = 4.0;
static const float G4_RAY_CELLS_V = 2.5;
static const float G4_RAY_BASE = 0.4;
static const float G4_RAY_GAIN = 0.32;
// The uncover (wave, world tint, motes) plays c6.y times slower than the timings above (4 by
// default, 1 with the fast-uncover option, `cover/timeline.rs`).
// The character's sparks show where the uncover has opened: full until G4_SPARK_KEEP_END_S
// after the hold point, then fading until G4_SPARK_END_S (= `cover/timeline.rs`
// SPARKS_END_US). Real seconds. The spark column is sized for a camera at 3.5 m (c5.z = 3.5 m /
// distance).
static const float G4_SPARK_KEEP_END_S = 1.78;
static const float G4_SPARK_END_S = 2.98;
// "YOU DIED" banner band (uv y, approximate).
static const float G4_BANNER_Y0 = 0.4;
static const float G4_BANNER_Y1 = 0.6;
// Strands, in arrival order: entry direction (rad, 0 = right, ccw), gain, spiral twist (rad per
// screen height of radius). Deliberately not radially symmetric.
static const float G4_WISP_ANGLE[4] = { 2.3, 0.35, 4.15, 5.3 };
static const float G4_WISP_GAIN[4] = { 1.0, 0.8, 0.75, 0.7 };
static const float G4_WISP_TWIST[4] = { 1.1, -0.9, 0.7, -0.8 };

// Triangular-PDF dither of one 8-bit step plus a fine animated grain (`grain` in 8-bit steps),
// so the dark smoke has no banding on 8- or 10-bit back buffers.
float3 g4_dither(float2 pos, float t, float grain) {
    float a = hash13(float3(pos, t * 60.0));
    float b = hash13(float3(pos + 17.0, t * 60.0 + 3.0));
    float tpdf = (a + b - 1.0) / 255.0;
    return tpdf + (a - 0.5) * grain / 255.0;
}

// Signed angle (rad, -pi..pi) from strand k's path at radius r: a spiral twist plus meanders at
// two scales. Shared by the strands, the outgoing trails and the wave. Strands past the 4th
// reuse the 4 paths, each round turned 1.1 rad further.
float g4_wisp_offset(int k, float r, float angle, float t) {
    float path = G4_WISP_ANGLE[k & 3] + 1.1 * (k >> 2) + G4_WISP_TWIST[k & 3] * r
        + (0.2 + 0.45 * r) * sin(r * 5.3 - t * 0.9 + k * 2.1)
        + (0.04 + 0.12 * r) * sin(r * 12.0 + t * 1.3 + k * 4.0);
    float d = angle - path;
    return d - 6.28318 * round(d / 6.28318);
}

float2 g4_hash22(float2 p) {
    float3 p3 = frac(p.xyx * float3(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yzx + 33.33);
    return frac((p3.xx + p3.yz) * p3.zy);
}

// Stand-in for the guidance ray's streak texture: thin bright veins around irregular cells.
// Cellular (F2 - F1) edges: 0 in a cell, 1 on a vein. 9 cells per call.
float g4_caustic(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float d1 = 8.0;
    float d2 = 8.0;
    [unroll] for (int y = -1; y <= 1; y++) {
        [unroll] for (int x = -1; x <= 1; x++) {
            float2 g = float2(x, y);
            float2 o = g + 0.15 + 0.7 * g4_hash22(i + g) - f;
            float d = dot(o, o);
            d2 = d < d1 ? d1 : min(d2, d);
            d1 = min(d1, d);
        }
    }
    float e = sqrt(d2) - sqrt(d1);
    return pow(saturate(1.0 - e / 0.35), 4.0);
}

// Covered seconds at which strand k lands.
float g4_strand_land(int k) {
    return G4_FIRST_LAND_S + k * G4_STRAND_EVERY_S;
}

// A strand's head radius and alpha, `since` seconds after its landing time (negative before):
// from beyond the screen edge into the flame over G4_STRAND_TRAVEL_S, slowing; then it fades.
float g4_ray_head(float since, out float alpha) {
    float life = saturate(1.0 + since / G4_STRAND_TRAVEL_S);
    alpha = smoothstep(0.0, 0.15, life) * (1.0 - smoothstep(0.1, 0.35, since));
    return since < 0.0 ? 1.3 * (1.0 - life) * (1.0 - life * 0.35) : -2.1 * since;
}
float g4_strand_head(int k, float s, out float alpha) {
    return g4_ray_head(s - g4_strand_land(k), alpha);
}

// Strand k at (r, angle) around the drop: a pale ribbon of fine strands over a soft haze, thin
// at both ends, with white motes along it. It follows `g4_wisp_offset`, its head at radius
// `head` leading: `sense` 1 = travelling inward (tail outside the head), -1 = outward.
float3 g4_wisp(int k, float r, float angle, float t, float head, float sense, float3 tint,
    float alpha) {
    float along = sense * (r - head) / G4_WISP_LEN;
    if (alpha <= 0.0 || along < -0.03 || along > 1.0 || r < 1e-4) {
        return 0.0;
    }
    float c = g4_wisp_offset(k, r, angle, t) * r;
    float a = saturate(along);
    // Four ribbons of one streak texture on the same path, each growing from 10 % at the head to
    // full width. Their overlapping grey base is the haze.
    float grow = 0.1 + 0.9 * smoothstep(0.0, 0.45, a);
    float hw_max = G4_RAY_HALF_W * grow;
    float u = c / max(hw_max, 1e-4);
    // Past ~3.5 half-widths only the halo and the scattered motes remain.
    if (abs(u) > 3.5) {
        return 0.0;
    }
    float layers = 0.0;
    [unroll] for (int j = 0; j < 4; j++) {
        float hw = hw_max * G4_RAY_WIDTH[j] * 0.5;
        float v = c / hw;
        if (abs(v) >= 1.6) {
            continue;
        }
        // Feathered edge: the layers blend into a soft profile, not steps.
        float edge = exp(-v * v * 1.6);
        // Texture coordinates fixed to the ribbon, repeated per ribbon and scrolled slowly.
        float2 uv = float2(
            a * G4_RAY_CELLS_U * G4_RAY_REPEAT[j] + t * G4_RAY_SCROLL_U[j] * G4_RAY_CELLS_U
                + j * 0.61 + k * 3.7,
            (v * 0.5 + 0.5 + t * G4_RAY_SCROLL_V[j]) * G4_RAY_CELLS_V + j * 2.3 + k * 5.1);
        float vein = g4_caustic(uv);
        layers += edge * (G4_RAY_BASE + (1.0 - G4_RAY_BASE) * vein);
    }
    float drift = 0.45 + 0.85 * gr_noise(float2(a * 2.2 + k * 4.1 + t * 0.15, k * 7.3));
    // Motes scattered around the ray: cells along it, each with at most one mote at a random
    // sideways offset, twinkling; a few warm gold ones. Placed in screen space so they stay round.
    float mcell = floor(a * 26.0 + k * 3.0);
    float mh = hash13(float3(mcell, k, 71.0));
    float mpos = (frac(mh * 17.3) - 0.5) * 6.0 * hw_max;
    float rm = head
        + sense * ((mcell + 0.3 + 0.4 * frac(mh * 5.1)) / 26.0 - k * 3.0 / 26.0) * G4_WISP_LEN;
    float pa = angle - c / max(r, 1e-3);
    float2 dir = float2(cos(pa), sin(pa));
    float2 dir_q = dir / length(dir * float2(0.85, 1.0));
    float2 q_here = float2(cos(angle), sin(angle));
    q_here /= length(q_here * float2(0.85, 1.0));
    float2 dq = q_here * r - (dir_q * rm + float2(-dir.y, dir.x) * mpos);
    float md = length(dq) / 0.0016;
    // A bright point with a thin 4-point star (on the brighter motes).
    float star = exp(-abs(dq.x) / 0.006 - dq.y * dq.y / 2.5e-7)
        + exp(-abs(dq.y) / 0.006 - dq.x * dq.x / 2.5e-7);
    float motes = step(0.45, mh) * (exp(-md * md) + 0.35 * star * step(0.75, mh))
        * (0.6 + 0.4 * sin(t * 5.0 + mh * 30.0));
    float3 mote_col = mh > 0.9 ? float3(1.0, 0.72, 0.32) : float3(1.0, 1.0, 0.95);
    // Alpha along the trail (0 -> 1 -> 0 from head to tail), faded smoothly toward the flame's
    // centre where the paths meet; the outgoing trails over a wider radius.
    float body = smoothstep(-0.03, 0.08, along) * (1.0 - smoothstep(0.55, 1.0, a));
    float centre = smoothstep(0.0, sense < 0.0 ? 0.12 : 0.03, r);
    float lit = body * alpha * G4_WISP_GAIN[k & 3] * centre;
    return lit * (tint * (layers * drift * G4_RAY_GAIN + exp(-u * u / 5.0) * 0.06)
        + mote_col * motes * 1.4);
}

// The flame of grace at f (relative to it, screen heights): the ember scaled by `size`. Its
// tight glow is ~0 at the caller's window.
float3 g4_flame(float2 f, float t, float2 w, float size, float warm, float lum) {
    return gr_ember_lit(f / max(size, 0.05), t, w, warm, lum);
}

// One tongue of the flame: a tall thin blade, widest a little above mid-height, with ragged
// edges, rising inner licks and a white core. `e` 0..1 its revival (0 = faint, warmer), `scale`
// its size (1 = G4_BLADE_H tall, G4_BLADE_HW half-wide), `mid` the height of its middle (it
// swells about it), `seed` its own flicker. f = relative to the focus.
// Share of the remaining revival each absorbed ray adds.
static const float G4_REVIVE_STEP = 0.3;
static const float G4_BLADE_H = 0.085;
static const float G4_BLADE_HW = 0.0065;
static const float3 G4_EMBER_WARM = float3(1.0, 0.72, 0.36);
float3 g4_tongue(float2 f, float t, float e, float scale, float tall, float mid, float seed) {
    t += seed * 3.7;
    float h = G4_BLADE_H * scale * tall;
    float hw = G4_BLADE_HW * scale;
    float base = mid - 0.45 * h;
    float v = (f.y - base) / h;
    // Halo: a soft glow along the blade, present at every size.
    float2 hq = float2(f.x, (f.y - mid) * 0.45);
    float3 col = GR_GOLD * 0.35 * exp(-length(hq) / (lerp(0.006, 0.02, e) * max(scale, 0.3)));
    if (v > -0.1 && v < 1.15) {
        float p = saturate(v);
        float cx = h * p * p * (0.06 * sin(t * 0.9) + 0.04 * sin(t * 1.7 + 1.0));
        // Profile: widest at ~0.6, tapering to a sharp tip, thinning to nothing at the base.
        float shape = p * pow(1.0 - p, 0.65) / 0.331 * smoothstep(0.0, 0.15, v);
        // Ragged edges (two scales) and width that waver, rising up the blade.
        float rag = gr_noise(float2(v * 5.0 - t * 2.2, 3.1)) - 0.5
            + 0.5 * (gr_noise(float2(v * 13.0 - t * 3.5, 11.7)) - 0.5);
        float wm = 0.7 + 0.6 * gr_noise(float2(v * 3.0 - t * 1.6, 8.3));
        float x = (f.x - cx - hw * 0.9 * rag * shape) / (hw * shape * wm + 1e-4);
        float lick = 0.5 + 1.0 * gr_noise(float2(x * 1.5 + 7.0, v * 9.0 - t * 3.0));
        float along = smoothstep(0.0, 0.3, v) * (1.0 - smoothstep(0.85, 1.05, v));
        float core = exp(-x * x * 4.0);
        float body = exp(-x * x) * lick;
        float3 body_col = lerp(G4_EMBER_WARM, GR_LIGHT, e);
        float3 core_col = lerp(GR_WARM_CORE, GR_CORE, e);
        col += (core_col * core * 1.3 + body_col * body * 0.8) * along;
    }
    return col;
}

// The flame: one small, faint ember that grows about its own middle (G4_FLAME_MID above the
// focus) with `energy`: size G4_EMBER_START.x -> 1, light G4_EMBER_START.y -> 1, a wider and
// brighter glow. `rise` (a landing's pulse) blooms the glow outward and swells the flame.
static const float G4_FLAME_MID = 0.03;
static const float2 G4_EMBER_START = float2(0.3, 0.35);
// The glow around the flame: gain and radius at energy 0 and 1 (screen heights).
static const float2 G4_ABSORB_GLOW = float2(0.08, 0.22);
static const float2 G4_ABSORB_R = float2(0.008, 0.03);
float3 g4_blade(float2 f, float t, float energy, float lum, float rise) {
    float e = saturate(energy);
    // The survivor sputters: its light dips at random, less as it revives (its size stays).
    float weak = 1.0 - e;
    float sputter = 1.0 - weak * 0.45 * smoothstep(0.55, 0.9, gr_noise(float2(t * 6.0, 1.3)));
    float grown = 1.0 - (1.0 - e) * (1.0 - e);
    float scale = lerp(G4_EMBER_START.x, 1.0, grown) * (1.0 + 0.25 * rise);
    float lick = 1.0 + 0.1 * (gr_noise(float2(t * 2.3, 4.1)) - 0.5) * 2.0;
    float3 col = g4_tongue(f, t, e, scale, lick, G4_FLAME_MID, 0.0)
        * lerp(G4_EMBER_START.y, 1.0, e);
    float2 g = float2(f.x, (f.y - G4_FLAME_MID) * 0.7);
    float radius = lerp(G4_ABSORB_R.x, G4_ABSORB_R.y, e) * (1.0 + 0.8 * rise);
    float gain = lerp(G4_ABSORB_GLOW.x, G4_ABSORB_GLOW.y, e) * (1.0 + 1.5 * rise);
    col += lerp(GR_GOLD, GR_LIGHT, 0.5) * gain * exp(-length(g) / radius);
    return col * lum * sputter;
}

// The light the flame casts on the floor around its base (additive): warm near the flame,
// neutral further out, textured by the wisp sheet. `d` = distance in the circles' floor space.
static const float G4_POOL_GAIN = 0.5;
static const float G4_POOL_R = 0.2;
float3 g4_light_pool(float d, float energy, float2 w) {
    float lift = G4_POOL_GAIN * exp(-pow(d / G4_POOL_R, 1.3));
    float3 col = lerp(float3(1.0, 0.89, 0.62), float3(1.0, 1.0, 0.89), smoothstep(0.05, 0.3, d));
    return col * lift * pow(saturate(energy), 1.5) * (0.75 + 0.5 * w.x);
}

// The circle of grace around the flame, built by the strands' hits (`ps_grace`). `vis` 0..1
// shows it as a faint arc over the flame; `level` 0..1 its brightness; `toward` 0..1 moves its
// hue from GR_GOLD to the flame edge's; `thick` 0..1 thickens it; `ext` 0..1 extends it from
// its tips until it closes into a full circle. Tips taper over G4_RING_TIP rad.
static const float G4_RING_R = 0.14;
static const float G4_RING_Y = 0.015;
static const float G4_RING_MID = 1.65;
static const float G4_RING_HALF = 1.1;
static const float G4_RING_TIP = 0.6;
static const float G4_RING_THIN = 0.0032;
static const float G4_RING_THICK = 0.0048;
// Seconds over which each hit's change eases in.
static const float G4_RING_EASE_S = 0.18;
// Brightness each of hits 1-4 adds, as a share of the flame edge's light (`flame`).
static const float4 G4_RING_LEVELS = float4(0.12, 0.26, 0.3, 0.32);
// Where the flame's edge is sampled, relative to its centre in units of its size: beside its
// core, where the visible flame fades into its glow.
static const float2 G4_FLAME_EDGE = float2(0.011, 0.004);
// Replicas (hits 5 and 6): full circles inside the main one, each G4_REPLICA_STEP of its radius
// further in, thinner and a little dimmer. Ripples (later hits, `g4_landing_ripple`): a faint
// wave per hit out to G4_RIPPLE_REACH over G4_RIPPLE_S, at most G4_RIPPLES_ALIVE at once.
static const int G4_RING_REPLICAS = 2;
static const float G4_REPLICA_STEP = 0.2;
static const float G4_REPLICA_THIN = 0.3;
static const float G4_REPLICA_DIM = 0.12;
static const float G4_RIPPLE_S = 0.55;
static const float G4_RIPPLE_REACH = 0.1;
static const float G4_RIPPLE_GAIN = 0.36;
static const float G4_RIPPLE_SPREAD = 0.003;
static const int G4_RIPPLES_ALIVE = 2;
// Pixels farther than this from a ring's radius skip its noise (screen heights).
static const float G4_RING_BAND = 0.03;
// The ring starts as a veil of mist: a feathered band (G4_RING_FEATHER x wider) at G4_RING_VEIL
// of the flame edge's light. `crisp` 0..1 brightens it to the full light (G4_RING_CRISP_STEP of
// what is left per landing). `gold` 0..1 deepens its hue: G4_RING_GOLD_LAND x crisp, plus
// G4_RING_GOLD_CLOSED once the circle closes, plus G4_RING_GOLD_RELEASE with the release's
// flare.
static const float G4_RING_FEATHER = 2.0;
static const float G4_RING_VEIL = 0.3;
static const float G4_RING_GOLD_LAND = 0.35;
static const float G4_RING_GOLD_CLOSED = 0.3;
static const float G4_RING_GOLD_RELEASE = 0.35;
static const float G4_RING_CRISP_STEP = 0.12;
// The circles, ripples and the wave's start lie on the floor under the flame: G4_RING_FLOOR
// 0..1 from upright circles to ellipses flattened G4_RING_SQUASH x, centred at G4_RING_FLOOR_Y.
// Their broken pieces turn G4_SWIRL_DRIFT rad per real second (replicas alternate direction).
static const float G4_RING_FLOOR = 1.0;
static const float G4_RING_SQUASH = 2.6;
static const float G4_RING_FLOOR_Y = -0.015;
static const float G4_SWIRL_DRIFT = 0.03;

float g4_ring_squash() {
    return lerp(1.0, G4_RING_SQUASH, G4_RING_FLOOR);
}

// The circles' own space: centred on them, the floor's flattening undone.
float2 g4_ring_space(float2 q) {
    return (q - float2(0.0, lerp(G4_RING_Y, G4_RING_FLOOR_Y, G4_RING_FLOOR)))
        * float2(1.0, g4_ring_squash());
}

// `scale` = radius scale (1 = the main circle), `wscale` = width scale, `seed` = its own noise,
// `w` = the wisp sheet here, `spin` = its swirl's turn (rad).
float3 g4_ring(float2 q, float t, float2 w, float vis, float level, float thick, float ext,
        float3 flame, float toward, float scale, float wscale, float seed, float crisp,
        float gold_mix, float spin) {
    float2 rq = g4_ring_space(q);
    float len = length(rq);
    float2 dir = rq / max(len, 1e-4);
    // Circle-space distance per screen distance across the ring here (1 upright, up to the
    // squash on the floor): keeps widths even on screen.
    float g = length(float2(dir.x, dir.y * g4_ring_squash()));
    // Cheap reject first: the ring is a thin band, most of the screen is far from it.
    if (abs(len - G4_RING_R * scale) > G4_RING_BAND * g) {
        return 0.0;
    }
    float ang = atan2(rq.y, rq.x);
    float d = ang - G4_RING_MID;
    d = abs(d - 6.28318 * round(d / 6.28318));
    // At ext 1 the tips have run past each other by a whole taper: one even circle.
    float half_span = lerp(G4_RING_HALF, 3.14159 + G4_RING_TIP, ext);
    float tip = smoothstep(0.0, G4_RING_TIP, half_span - d);
    if (tip <= 0.0) {
        return 0.0;
    }
    // Noise sampled on the unit circle (seamless) bends the radius, varies the width and the
    // brightness along it, and frays wisps off both edges. Every drift along the ring is slow.
    float2 s = float2(seed * 7.3, seed * 3.1);
    float bend = (gr_noise(dir * 1.8 + float2(t * 0.05, 1.7) + s) - 0.5) * 0.004
        + (gr_noise(dir * 5.0 + float2(-t * 0.1, 4.3) + s) - 0.5) * 0.0015;
    // The bend and breathing scale down with the replicas but not up (they must stay inside
    // G4_RING_BAND).
    float radius = G4_RING_R * scale + (0.003 * sin(t * 0.7 + seed) + bend) * min(scale, 1.0);
    float swell = 0.85 + 0.3 * gr_noise(dir * 3.0 + float2(5.1, -t * 0.06) + s);
    float width = (lerp(G4_RING_THIN, G4_RING_THICK, thick) * lerp(0.3, 1.0, tip) * swell * wscale
        + 0.0005) * G4_RING_FEATHER;
    float off = len - radius;
    float x = off / (width * g);
    // A soft core and a short glow (~0 by G4_RING_BAND). As `crisp` rises the core sharpens into
    // a flat, slightly thinner band and the glow goes.
    float xs = abs(x) * lerp(1.0, 1.35, crisp);
    float arc = exp(-pow(xs, lerp(2.0, 8.0, crisp)))
        + 0.25 * (1.0 - 0.7 * toward) * (1.0 - crisp) * exp(-x * x / 4.0);
    // Mist: the wisp sheet lights it; gaps break it into arcs that turn with `spin`.
    float2 sd = float2(cos(ang - spin), sin(ang - spin));
    float gaps = 0.25 + 0.75 * smoothstep(0.3, 0.65,
        gr_noise(sd * 2.4 + float2(t * 0.05, 6.1 + seed * 2.9)));
    float mist = (0.35 + 0.6 * w.x + 1.2 * w.y) * gaps;
    float knots = (0.8 + 0.4 * gr_noise(dir * 6.0 + float2(t * 0.08, 9.2) + s)) * mist;
    // Wisps: thin radial streaks that fade within a few widths of the ring.
    float streak = gr_noise(dir * 14.0 + float2(off * 60.0 - t * 0.6, 2.9) + s);
    float fray = pow(streak, 6.0) * exp(-abs(off) / (width * g * 3.0)) * 0.15;
    // The spark's first colour at the flame edge's brightness, then the edge's own hue.
    float3 luma = float3(0.2126, 0.7152, 0.0722);
    float3 own = GR_GOLD * dot(flame, luma) / dot(GR_GOLD, luma);
    // Brightening into gold: the flame edge's light in a deeper gold hue, toward the full light.
    float3 gold = GR_WARM_GOLD * dot(flame, luma) / dot(GR_WARM_GOLD, luma);
    float3 col = lerp(lerp(own, flame, toward), gold, gold_mix) * level
        * lerp(G4_RING_VEIL, 1.0, crisp);
    return col * (arc * knots + fray * mist) * tip * vis
        * (0.85 + 0.15 * sin(t * 1.3 + seed));
}

// A ripple `age` seconds after hit `n` (rq, len: from the circle's centre; w: the wisp sheet):
// a faint wave of light broken into crescents by an angular noise mask (new per hit).
float3 g4_landing_ripple(float2 rq, float len, float age, float t, float2 w, float n) {
    float xp = saturate(age / G4_RIPPLE_S);
    float e = 1.0 - (1.0 - xp) * (1.0 - xp);
    float radius = (0.01 + G4_RIPPLE_REACH * e) * (1.0 + 0.16 * (w.x - 0.5));
    float width = 0.0015 + G4_RIPPLE_SPREAD * e;
    float off = len - radius;
    // Cheap reject before the noise.
    if (abs(off) > width * 4.0) {
        return 0.0;
    }
    float x = off / width;
    float decay = (1.0 - xp) * (1.0 - xp) * (1.0 - xp) * smoothstep(0.0, 0.08, xp);
    float2 dir = rq / max(len, 1e-4);
    float seed = n * 3.7;
    float arcs = smoothstep(0.35, 0.75, gr_noise(dir * 2.2 + float2(seed, t * 0.3)))
        * (0.6 + 0.4 * gr_noise(dir * 5.0 + float2(-t * 0.5, seed + 2.1)));
    float catchlight = 0.08 + 1.4 * w.y + 0.35 * w.x;
    float3 col = lerp(G4_DEEP, G4_GLOW, 0.6 + 0.4 * w.y);
    return col * G4_RIPPLE_GAIN * decay * exp(-x * x) * arcs * catchlight;
}

// The flame's light at its edge (the circle's and ripples' colour) at its current size, warmth
// and light. Sampled with a steady wisp sheet so the circle does not flicker.
float3 g4_flame_edge(float t, float size, float warm, float lum, float3 glow_col) {
    float2 fe = G4_FLAME_EDGE * max(size, 0.05);
    float re = length(fe);
    return g4_flame(fe, t, float2(0.5, 0.5), size, warm, lum)
        + glow_col * min(size * lum, 2.5) * (0.07 * exp(-re / 0.1) + 0.035 * exp(-re / 0.035));
}

// Each landing flares the flame's tongue upward by up to G4_FLARE_UP x its height and kicks up
// 2-3 golden embers that rise and fade over G4_EMBER_S.
static const float G4_FLARE_UP = 0.35;
static const float G4_EMBER_S = 0.9;
float3 g4_landing_embers(float2 q, float t, float story, float latest) {
    float3 sum = 0.0;
    [unroll] for (int j = 0; j < 4; j++) {
        float n = latest - j;
        float age = story - g4_strand_land((int)n);
        if (n < 0.0 || age < 0.0 || age >= G4_EMBER_S) {
            continue;
        }
        float life = age / G4_EMBER_S;
        float fade = smoothstep(0.0, 0.1, life) * (1.0 - life) * (1.0 - life);
        float rise = 1.0 - (1.0 - life) * (1.0 - life);
        [unroll] for (int k = 0; k < 3; k++) {
            float h = hash13(float3(n, k, 53.0));
            float h2 = frac(h * 17.3);
            // The third ember only on about half of the landings.
            if (k == 2 && h2 < 0.5) {
                continue;
            }
            float2 pos = float2((h - 0.5) * 0.03 + (h2 - 0.5) * 0.04 * life
                + 0.005 * sin(t * 3.0 + h * 20.0), 0.005 + (0.1 + 0.06 * h2) * rise);
            float2 d = q - pos;
            float dd = dot(d, d);
            float speck = 1.6 * exp(-dd / (0.0013 * 0.0013)) + 0.1 * exp(-dd / (0.0045 * 0.0045));
            sum += (h > 0.6 ? GR_GOLD : GR_WARM_LIGHT) * speck * fade;
        }
    }
    return sum;
}

// Eased progress 0..1 of the hit of strand n, from `landed` (strands landed so far, fractional).
float g4_hit(float landed, float n) {
    return smoothstep(0.0, 1.0, saturate((landed - n) * G4_STRAND_EVERY_S / G4_RING_EASE_S));
}

// Shimmer around the character: golden sparks rising in a body-sized column, plus a soft
// flickering glow. `env` 0..1, q relative to the focus (screen heights). The column is sized
// for a camera at 3.5 m.
static const float G4_BODY_Y = -0.16;
static const float G4_BODY_HALF_H = 0.24;
static const float G4_BODY_HALF_W = 0.08;
float3 g4_shimmer(float2 q, float t, float env, float2 w) {
    float2 b = float2(q.x / G4_BODY_HALF_W, (q.y - G4_BODY_Y) / G4_BODY_HALF_H);
    // Windowed to exactly 0 at dot(b, b) = 3 (inside the caller's box: no visible edge).
    float column = exp(-dot(b, b)) * (1.0 - smoothstep(2.0, 3.0, dot(b, b)));
    float3 sum = G4_GLOW * 0.4 * column * (0.6 + 0.8 * w.y);
    [unroll] for (int layer = 0; layer < 2; layer++) {
        float scale = 34.0 + 18.0 * layer;
        float2 g = (q - float2(0.0, t * (0.16 + 0.08 * layer))) * scale;
        float2 cell = floor(g);
        float h = hash13(float3(cell, 41.0 + layer));
        float2 pos = 0.5 + 0.3 * float2(sin(t * 2.0 + h * 30.0), sin(h * 17.0));
        float dist = length(frac(g) - pos) / scale;
        float twinkle = 0.6 + 0.4 * sin(t * (6.0 + 4.0 * h) + h * 40.0);
        float spark = step(0.45, h) * exp(-dist * dist / (0.0016 * 0.0016)) * twinkle * 2.0;
        sum += spark * column * (h > 0.85 ? G4_GLOW * 1.4 : G4_CORE);
    }
    return sum * env;
}

// The clocks for this frame (shared by `ps_grace` and `ps_grace_light`):
// - story: covered seconds, sped up to catch up after an early reveal;
//   spawn_until: the story time until which new strands start (the release);
// - flare 0..1; release_age: seconds since the release's flare started (negative before);
// - tr: real seconds after the hold point; x: the wave's clock (0 at its start, 1 at its end);
//   push: the hold camera's scale (frozen at the release).
struct G4Clock {
    float story;
    float spawn_until;
    float flare;
    float release_age;
    // Seconds since the final ray's impact (negative while it travels; < -1e5: none), and how
    // far the story has been carried to its full stage (0..1, complete at the impact).
    float final_since;
    float complete;
    float tr;
    float x;
    float push;
};
float g4_push(float covered) {
    float a = saturate(covered / G4_PUSH_S);
    return 1.0 + G4_PUSH * (1.0 - (1.0 - a) * (1.0 - a));
}
G4Clock g4_clock(float phase, float p, float held) {
    G4Clock k;
    k.story = held;
    k.spawn_until = 1e6;
    k.flare = 0.0;
    k.release_age = -1.0;
    k.final_since = -1e6;
    k.complete = 0.0;
    k.tr = -1.0;
    k.x = -1.0;
    k.push = g4_push(held);
    if (phase < 0.5) {
        k.story = 0.0;
        k.push = 1.0;
    } else if (phase >= 1.5) {
        // c3.z = whole clearing (s; held at its start until the reveal is released), c6.y = the
        // uncover's slowdown (`cover/timeline.rs` timing).
        float len = max(c3.z, 0.05);
        float slow = max(c6.y, 1.0);
        float tr = p * len;
        // No new strand starts after the release. An early reveal first plays the first strand
        // over at most G4_CATCH_UP_S; then the final ray is sent (c6.z seconds to arrive), and
        // its impact flares the flame and launches the wave.
        float trc = max(tr, 0.0);
        float at_release = max(held - trc, 0.0);
        k.spawn_until = at_release;
        float behind = max(G4_FIRST_LAND_S - at_release, 0.0);
        float catch_up = min(behind, G4_CATCH_UP_S);
        k.story = at_release + (catch_up > 0.0 ? behind * saturate(trc / catch_up) : 0.0)
            + max(trc - catch_up, 0.0);
        float impact = catch_up + max(c6.z, 0.0);
        k.flare = smoothstep(impact, impact + G4_FLARE_S, tr);
        k.release_age = tr - impact;
        k.final_since = tr - impact;
        // While the final ray travels in, everything reaches its full stage.
        k.complete = impact > catch_up ? smoothstep(catch_up, impact, tr) : k.flare;
        k.tr = tr;
        k.x = (tr - impact - G4_FLARE_S) / slow / G4_WAVE_S;
        k.push = g4_push(at_release);
    }
    return k;
}

// The Grace wave at q (pushed space; r, angle: its usual radius and angle there; w: the wisp
// sheet) at wave clock x (see G4_WAVE_*):
// - shown 0..1: how much of the world shows here;
// - past: circle-space distance behind the revealed front (> 0 inside), soft: the band's width;
// - rim: signed screen distance from the rim (negative inside); e: the eased travel 0..1;
//   gaps 0..1: the rim's slowly turning brighter and fainter stretches.
struct G4Wave {
    float shown;
    float past;
    float soft;
    float rim;
    float e;
    float gaps;
};
G4Wave g4_wave(float2 q, float r, float angle, float t, float2 w, float x) {
    G4Wave o;
    // Slow to start (born at the flame), gaining speed, easing out past the corners.
    float e = smoothstep(0.0, 1.0, x);
    float rr = G4_WAVE_START + (G4_WAVE_REACH - G4_WAVE_START) * e;
    float2 rq = q;
    float len = length(rq);
    float2 dir = rq / max(len, 1e-4);
    float g = 1.0;
    // Gently irregular (two slowly turning noise layers and the wisp sheet), grown in as it
    // leaves the circle, and a little ahead along the strands' paths. Kept mild: deeper lumps
    // leave black pockets.
    float irreg = smoothstep(0.0, G4_WAVE_IRREG, e);
    float n1 = gr_noise(dir * 1.6 + float2(t * 0.25, 3.1));
    float n2 = gr_noise(q * 3.5 + float2(-t * 0.3, 7.7));
    float guide = 0.0;
    [unroll] for (int k = 0; k < G4_STRANDS; k++) {
        float d = g4_wisp_offset(k, r, angle, t);
        // Wide lobes (~0.3 -> 0.4 rad): never a star.
        float lobe = 0.3 + 0.1 * saturate(r);
        guide = max(guide, exp(-d * d / (lobe * lobe)) * G4_WISP_GAIN[k]);
    }
    guide *= smoothstep(0.02, 0.15, r);
    float edge = len * (1.0 + irreg * (0.04 * (n1 - 0.5) + 0.02 * (w.x - 0.5)
        - G4_GUIDE_LEAD * guide)) + irreg * 0.006 * (n2 - 0.5);
    o.gaps = 0.55 + 0.45 * smoothstep(0.3, 0.7, gr_noise(dir * 2.4 + float2(t * 0.05, 6.1)));
    // The revealed area grows out of the flame and meets the rim by G4_WAVE_CATCH.
    float rv = x > 0.0 ? rr * saturate(x / G4_WAVE_CATCH) : -1.0;
    o.soft = lerp(G4_WAVE_SOFT.x, G4_WAVE_SOFT.y, saturate(rr / 1.1));
    o.past = rv - edge;
    o.shown = x > 0.0 ? max(smoothstep(0.0, o.soft, o.past), smoothstep(0.85, 1.0, x)) : 0.0;
    o.rim = (edge - rr) / max(g, 1e-3);
    o.e = e;
    return o;
}

// The wave's light 0..1 at wave clock x (`G4_WAVE_FAINT`, `_BRIGHTEN`, `_FADE`).
float g4_wave_light(float x) {
    float rise = lerp(G4_WAVE_FAINT, 1.0, smoothstep(0.0, G4_WAVE_BRIGHTEN, x));
    return rise * smoothstep(0.0, 0.03, x) * (1.0 - smoothstep(G4_WAVE_FADE.x, G4_WAVE_FADE.y, x));
}

// Gathering motes (`G4_GATHER*`) at q (screen heights from the focus, not pushed) at cover time
// t; `arrived` = the arrivals' pulse 0..1 for the spark. Each spirals inward, accelerating,
// with a short tail.
float3 g4_gather(float2 q, float t, out float arrived) {
    float3 sum = 0.0;
    arrived = 0.0;
    [unroll] for (int k = 0; k < G4_GATHER; k++) {
        float h = hash13(float3(k, 3.0, 61.0));
        float h2 = frac(h * 23.7);
        float s = (t - (0.02 + 0.3 * h2)) / G4_GATHER_S;
        if (s >= 1.0) {
            float since = (s - 1.0) * G4_GATHER_S / G4_GATHER_PULSE_S;
            arrived = max(arrived, since < 1.0 ? (1.0 - since) * (1.0 - since) : 0.0);
            continue;
        }
        if (s <= 0.0) {
            continue;
        }
        float r0 = 0.32 + 0.33 * h;
        float a0 = k * 2.39996 + h * 0.6;
        float turn = (k & 1 ? 1.0 : -1.0) * (0.9 + 0.5 * h2);
        // Reject far pixels before the specks (the tail stays within ~0.15 of the head).
        float u = s * s;
        float2 head = (1.0 - u) * r0 * float2(cos(a0 + turn * u), sin(a0 + turn * u));
        float2 dh = q - head;
        if (dot(dh, dh) > 0.04) {
            continue;
        }
        float fade = smoothstep(0.0, 0.2, s) * (1.0 - smoothstep(0.8, 1.0, s));
        float3 col = lerp(GR_MOTE, GR_GOLD, h2);
        [unroll] for (int j = 0; j < 3; j++) {
            float sj = max(s - 0.045 * j, 0.0);
            float uj = sj * sj;
            float2 pos = (1.0 - uj) * r0 * float2(cos(a0 + turn * uj), sin(a0 + turn * uj));
            float2 d = q - pos;
            float dd = dot(d, d);
            float speck = 1.8 * exp(-dd / (0.0015 * 0.0015)) + 0.15 * exp(-dd / (0.005 * 0.005));
            sum += col * speck * fade * (j == 0 ? 1.0 : (j == 1 ? 0.45 : 0.2));
        }
    }
    return sum;
}

// Out-of-focus specks near the camera (`G4_BOKEH*`): soft discs with a slightly brighter rim,
// drifting outward with the push-in. q: screen heights from the focus, not pushed; `lit` 0..1:
// the flame's light on them.
float3 g4_bokeh(float2 q, float t, float push, float lit) {
    float3 sum = 0.0;
    float spread = 1.0 + G4_BOKEH_PARALLAX * (push - 1.0);
    [unroll] for (int k = 0; k < G4_BOKEH; k++) {
        float h = hash13(float3(k, 9.0, 71.0));
        float h2 = frac(h * 31.1);
        float2 c = (float2((k & 1 ? 0.35 : -0.35) + (h - 0.5) * 0.5,
            (k & 2 ? 0.22 : -0.2) + (h2 - 0.5) * 0.2)
            + 0.02 * float2(sin(t * 0.21 + k * 1.7), cos(t * 0.17 + k * 2.3))) * spread;
        float rad = 0.05 + 0.04 * h2;
        float d = length(q - c) / rad;
        if (d >= 1.0) {
            continue;
        }
        float disc = (1.0 - smoothstep(0.8, 1.0, d)) * (0.65 + 0.35 * smoothstep(0.45, 0.92, d));
        sum += disc * lerp(G4_GLOW, GR_GOLD, h) * (0.7 + 0.3 * sin(t * 0.5 + h * 9.0));
    }
    return sum * G4_BOKEH_GAIN * lit;
}

// The veil (`Look::GraceVeil`, c3.x = 1): behind the story stays the death scene, the frame
// copy frozen as the cover came in (t0, `cover/render.rs` VEIL_FREEZE). It drifts in with
// `push`, blurs (G4_VEIL_BLUR screen heights) and darkens (G4_VEIL_LIGHT) over G4_VEIL_SINK_S
// cover seconds, nearly colourless; the flame lights it around itself. Returns the scene's
// light, already encoded like t0.
static const float2 G4_VEIL_LIGHT = float2(0.42, 0.2);
static const float G4_VEIL_SINK_S = 3.0;
static const float2 G4_VEIL_BLUR = float2(0.002, 0.012);
static const float G4_VEIL_GREY = 0.8;
float3 g4_veil(float2 uv, float r, float t, float push, float energy) {
    float sink = smoothstep(0.0, G4_VEIL_SINK_S, t);
    float2 suv = c1.xy + (uv - c1.xy) / push;
    float radius = lerp(G4_VEIL_BLUR.x, G4_VEIL_BLUR.y, sink);
    // One screen height in uv: 1 vertically, 1 / aspect horizontally.
    float2 step = float2(radius / max(c0.w, 0.1), radius);
    float3 sum = frame_copy.SampleLevel(lin, suv, 0).rgb;
    [unroll] for (int k = 0; k < 10; k++) {
        float a = k * 2.39996;
        float rr = sqrt((k + 0.5) / 10.0);
        sum += frame_copy.SampleLevel(lin, suv + float2(cos(a), sin(a)) * step * rr, 0).rgb;
    }
    float3 col = frame_in(sum / 11.0);
    float l = dot(col, float3(0.2126, 0.7152, 0.0722));
    col = lerp(col, l, G4_VEIL_GREY) * GR_TINT;
    float light = lerp(G4_VEIL_LIGHT.x, G4_VEIL_LIGHT.y, sink)
        * (1.0 - 0.55 * smoothstep(0.35, 1.1, r));
    light *= 1.0 + 1.2 * energy * exp(-r / 0.3);
    return frame_out(col * light);
}

[RootSignature(RS)]
GraceOut ps_grace(VsOut i) {
    float t = c0.x;
    float phase = c0.z;
    float p = saturate(c0.y);
    float aspect = c0.w;
    // Seconds since the screen became covered (held and clearing).
    float held = max(c4.w, 0.0);
    bool envelop = phase < 0.5;
    bool hold = phase >= 0.5 && phase < 1.5;
    G4Clock clk = g4_clock(phase, p, held);
    // q0: screen heights from the focus; q: the same in the hold camera's pushed-in view (the
    // story's shapes are drawn there).
    float2 q0 = float2((i.uv.x - c1.x) * aspect, c1.y - i.uv.y);
    float2 q = q0 / clk.push;
    float r = length(q * float2(0.85, 1.0));
    float angle = atan2(q.y, q.x);
    angle += angle < 0.0 ? 6.28318 : 0.0;
    float2 w = gr_wisps(q, t);
    float3 luma3 = float3(0.2126, 0.7152, 0.0722);
    float cover;
    float3 keep_tint = 1.0;
    float banner = 0.0;
    float story = clk.story;
    float spawn_until = clk.spawn_until;
    // The drop: visibility, ignition size factor, the resurrection flare 0..1.
    float drop = 1.0;
    float ignite = 1.0;
    float flare = clk.flare;
    // Incoming strands' visibility; outgoing trails' visibility and head radius.
    float strands = 0.0;
    float trails = 0.0;
    float trail_head = 0.0;
    float halo;
    float motes;
    float shimmer = 0.0;
    // The flame's light pool on the floor: shown while covered, fading as the wave starts.
    float pool_vis = 1.0;
    // Light of the wave's rim (exit only).
    float3 rim_light = 0.0;
    // The world's grey (luma of t0) and its share: the colour drain on the way in and the colour
    // returning behind the wave.
    float desat = 0.0;
    float3 world_grey = 0.0;
    G4Wave wave;
    wave.shown = 0.0;
    wave.past = -1.0;
    wave.soft = G4_WAVE_SOFT.x;
    wave.rim = 1.0;
    wave.e = 0.0;
    wave.gaps = 1.0;
    float x = clk.x;
    if (envelop) {
        // The overlay's alpha rises over G4_ENTRY_S of real time (c3.z = fade-in length), edges a
        // touch ahead; a shorter fade-in fades over its whole length.
        float len_in = max(c3.z, 0.05);
        float te = p * len_in;
        float entry = min(G4_ENTRY_S, len_in * 0.9);
        float k = saturate(te / entry + 0.06 * (r - 0.5));
        // Mostly linear in the encoded value (a plain smoothstep reads as shorter), lightly eased
        // at both ends.
        cover = lerp(k, smoothstep(0.0, 1.0, k), 0.3);
        keep_tint = lerp(1.0, GR_TINT, 0.5 * k);
        if (c2.w > 0.5) {
            float3 frame = frame_in(frame_copy.SampleLevel(nearest, i.uv, 0).rgb);
            // The banner's red letters (red well above green and blue) inside its band.
            float red = saturate((frame.r - max(frame.g, frame.b) * 1.6 - 0.04) * 8.0);
            float band = smoothstep(G4_BANNER_Y0, G4_BANNER_Y0 + 0.04, i.uv.y)
                * (1.0 - smoothstep(G4_BANNER_Y1 - 0.04, G4_BANNER_Y1, i.uv.y));
            // Untimed covers (c6.w < 0) pass the game's live letters through until the plate
            // snaps black at p 0.85; a death-timed cover shows them later, from the copy (below).
            if (c6.w < 0.0) {
                banner = red * band * (1.0 - smoothstep(0.68, 0.84, p));
            }
            // The colour drains over the first half of the entry (the letters keep theirs).
            desat = G4_DRAIN * smoothstep(0.0, 0.5 * entry, te) * (1.0 - red * band);
            world_grey = dot(frame, luma3);
        }
        drop = smoothstep(0.05, 0.6, p);
        ignite = lerp(0.4, 1.0, smoothstep(0.1, 0.7, p));
        halo = smoothstep(0.7, 1.0, p);
        motes = 0.6 * smoothstep(0.4, 0.9, p);
    } else if (hold) {
        cover = 1.0;
        strands = 1.0;
        halo = 1.0;
        motes = 0.6;
    } else {
        // After the flare, the circle of grace becomes the wave and the world comes back behind it.
        wave = g4_wave(q, r, angle, t, w, x);
        cover = 1.0 - wave.shown;
        // The world's warm cast lifts behind the band, and is gone by the end.
        keep_tint = lerp(1.0, GR_TINT, (1.0 - smoothstep(0.0, wave.soft + 0.3, wave.past))
            * (1.0 - smoothstep(0.6, 1.0, x)));
        // The rim: the circle's light carried out, wispy, fading as it goes.
        float rim_w = G4_WAVE_RIM_W.x + G4_WAVE_RIM_W.y * wave.e;
        float rd = wave.rim / rim_w;
        if (x > 0.0 && x < 1.0 && abs(rd) < 8.0) {
            float core = exp(-rd * rd);
            float glow = 0.25 * exp(-rd * rd / 12.0);
            float mist = (0.5 + 0.35 * w.x + 0.9 * w.y) * wave.gaps;
            float gain = G4_WAVE_RIM_GAIN * g4_wave_light(x);
            rim_light = (core + glow) * mist * gain;
        }
        // Just behind the rim the world is still a little grey (t0 = this frame).
        if (c2.w > 0.5 && x > 0.0) {
            float3 frame = frame_in(frame_copy.SampleLevel(nearest, i.uv, 0).rgb);
            desat = G4_WAVE_DESAT * (1.0 - smoothstep(0.3 * wave.soft, wave.soft + 0.25,
                wave.past)) * (1.0 - smoothstep(0.7, 1.0, x));
            world_grey = dot(frame, luma3);
        }
        // The flame gives itself to the wave, so none is left on the character, and the circle
        // dims where it lies. Strands still arriving stay in the dark.
        drop = 1.0 - smoothstep(0.0, 0.25, x);
        pool_vis = 1.0 - smoothstep(0.0, 0.3, x);
        strands = cover;
        // Golden trails run out along the strands' paths, just ahead of the rim, and are gone
        // before it crosses most of the world.
        trail_head = (G4_WAVE_START + (G4_WAVE_REACH - G4_WAVE_START) * wave.e)
            * (1.0 + G4_GUIDE_LEAD) + 0.03;
        trails = g4_wave_light(x) * (1.0 - smoothstep(0.3, 0.5, x));
        halo = 1.0 - smoothstep(0.0, 0.3, x);
        float ts = x * G4_WAVE_S * max(c6.y, 1.0);
        motes = 0.6 * (1.0 - smoothstep(0.2, 0.6, ts)) + 0.4 * smoothstep(0.0, 0.1, ts)
            * (1.0 - smoothstep(0.3, 0.6, ts));
        // The character's sparks show only where the world is uncovered, and fade on real
        // seconds after the hold point.
        float fade = saturate((clk.tr - G4_SPARK_KEEP_END_S)
            / (G4_SPARK_END_S - G4_SPARK_KEEP_END_S));
        shimmer = (1.0 - fade) * (1.0 - fade) * wave.shown;
    }
    // The vessel forms on the first strand; each later one adds a small eased step of size and
    // warmth and a slight pulse. Strands that never started add none.
    float grow = saturate((story - G4_FIRST_LAND_S) / G4_GROW_S);
    grow = 1.0 - (1.0 - grow) * (1.0 - grow);
    // Infusions landed so far, eased: the whole ones, plus the latest's eased part.
    float landed_x = (story - G4_FIRST_LAND_S) / G4_STRAND_EVERY_S;
    float started_max = floor((spawn_until - G4_FIRST_LAND_S + G4_STRAND_TRAVEL_S)
        / G4_STRAND_EVERY_S);
    // Before the first landing: none; after the last started strand landed: held at its end.
    landed_x = clamp(landed_x, -1.0, max(started_max, 0.0) + 0.999);
    float latest = floor(landed_x);
    float since_latest = (landed_x - latest) * G4_STRAND_EVERY_S;
    float infusions = latest >= 1.0
        ? latest - 1.0 + smoothstep(0.0, G4_INFUSE_S, since_latest) : 0.0;
    float infused = 1.0 - pow(1.0 - G4_INFUSE_STEP, infusions);
    float size = (lerp(G4_SPARK_SIZE, G4_VESSEL_SIZE, grow)
        + (G4_FULL_SIZE - G4_VESSEL_SIZE) * infused) * ignite;
    float warm = infused;
    float pulse = 0.0;
    float fr = length(q);
    float xp = since_latest / G4_PULSE_S;
    if (latest >= 1.0 && xp < 1.0) {
        pulse = smoothstep(0.0, 0.15, xp) * (1.0 - xp) * (1.0 - xp);
    }
    // The circle of grace (`g4_ring`): shown by hit 1, brighter and closer to the flame edge's
    // colour with hits 1-4, thicker at hit 3; the release completes whatever is left.
    float4 ring_h = float4(g4_hit(landed_x, 0.0), g4_hit(landed_x, 1.0), g4_hit(landed_x, 2.0),
        g4_hit(landed_x, 3.0));
    float ring_vis = ring_h.x;
    float ring_level = dot(ring_h, G4_RING_LEVELS);
    float ring_toward = (ring_h.y + ring_h.z + ring_h.w) / 3.0;
    float ring_thick = ring_h.z;
    // Hits 3 and 4 grow it from its tips; it closes at the 4th.
    float ring_ext = 0.5 * (ring_h.z + ring_h.w);
    float complete = clk.complete;
    ring_vis = lerp(ring_vis, 1.0, complete);
    ring_level = lerp(ring_level, 1.0, complete);
    ring_toward = lerp(ring_toward, 1.0, complete);
    ring_thick = lerp(ring_thick, 1.0, complete);
    ring_ext = lerp(ring_ext, 1.0, complete);
    // Condensing: a step per landing, whole by the impact.
    float ring_crisp = lerp(1.0 - pow(1.0 - G4_RING_CRISP_STEP, max(infusions, 0.0)), 1.0,
        complete);
    // Gold: with the landings, a step as the circle closes, a last one with the impact's flare.
    float ring_gold = saturate(G4_RING_GOLD_LAND * ring_crisp
        + G4_RING_GOLD_CLOSED * max(ring_h.w, complete) + G4_RING_GOLD_RELEASE * flare);
    // Light gathering into the spark as the world goes (cover seconds; done within ~1 s).
    float arrived = 0.0;
    float3 gathered = 0.0;
    if (t < 1.0) {
        gathered = g4_gather(q0, t, arrived);
    }
    float lum = 1.0 + 0.25 * warm + 0.2 * pulse + 0.8 * flare + 0.5 * arrived;
    // Revival 0..1: a share as the vessel forms, then G4_REVIVE_STEP of what is left per landing;
    // the release completes it.
    float revive = 1.0 - pow(1.0 - G4_REVIVE_STEP, max(infusions, 0.0));
    float energy = lerp(0.25 * grow + 0.75 * revive, 1.0, complete);
    float3 glow_col = lerp(GR_GOLD, GR_WARM_GOLD, warm);
    float3 shown_tint = (1.0 - cover) * keep_tint;
    float3 keep = max(shown_tint * (1.0 - desat), banner);
    float3 grey = frame_out(shown_tint * desat * world_grey);
    // Death-timed cover: the "YOU DIED" letters from the frozen frame copy stay on the cover at
    // opacity c6.w until the release's flare burns them away.
    float3 timed_banner = 0.0;
    // The veil's frozen scene already holds them.
    bool veil = c3.x > 0.5;
    if (!veil && c6.w > 0.0 && flare < 1.0 && i.uv.y > G4_BANNER_Y0 && i.uv.y < G4_BANNER_Y1) {
        float3 frame = frame_in(frame_copy.SampleLevel(nearest, i.uv, 0).rgb);
        float red = saturate((frame.r - max(frame.g, frame.b) * 1.6 - 0.04) * 8.0);
        float band = smoothstep(G4_BANNER_Y0, G4_BANNER_Y0 + 0.04, i.uv.y)
            * (1.0 - smoothstep(G4_BANNER_Y1 - 0.04, G4_BANNER_Y1, i.uv.y));
        timed_banner = frame_out(frame * red * band * c6.w * cover * (1.0 - flare));
    }
    // The dark: faint brown smoke and amber strands, strongest near the drop.
    float near = exp(-r / 0.7);
    float3 emitted = cover * near * (G4_DEEP * (0.08 + 0.32 * w.x * w.x) + G4_GLOW * 0.07 * w.y);
    // Distance from the circle's centre, in the circles' own space (`g4_ring_space`): lets the
    // rest of the screen skip the rings and ripples.
    float2 rq = g4_ring_space(q);
    float rlen = length(rq);
    float rband = G4_RING_BAND * g4_ring_squash();
    // The swirl turns on the real clock (the story clock jumps ahead in the catch-up).
    float spin = G4_SWIRL_DRIFT * t;
    if (halo > 0.0 && ring_vis > 0.0 && rlen < G4_RING_R + rband) {
        float3 edge = g4_flame_edge(t, size, warm, lum, glow_col);
        emitted += g4_ring(q, t, w, ring_vis, ring_level, ring_thick, ring_ext, edge,
            ring_toward, 1.0, 1.0, 0.0, ring_crisp, ring_gold, spin) * halo;
        // Replicas: hits 5 and 6 (strands 4 and 5), each growing out of the flame to its radius
        // and turning the other way to the one outside it; the impact's flare gathers them into
        // the main circle.
        [unroll] for (int k = 1; k <= G4_RING_REPLICAS; k++) {
            float rep = max(g4_hit(landed_x, 3.0 + k), complete);
            if (rep > 0.0) {
                float scale = lerp((1.0 - G4_REPLICA_STEP * k) * lerp(0.3, 1.0, rep), 1.0,
                    smoothstep(0.0, 1.0, flare));
                emitted += g4_ring(q, t, w, rep, 1.0 - G4_REPLICA_DIM * k, 1.0, 1.0, edge, 1.0,
                    scale, 1.0 - G4_REPLICA_THIN * k, k, ring_crisp, ring_gold,
                    (k & 1 ? -1.0 : 1.0) * spin) * halo;
            }
        }
        // Ripples: the hits after the replicas, at most G4_RIPPLES_ALIVE still expanding.
        if (rlen < 0.02 + G4_RIPPLE_REACH + 0.03) {
            [unroll] for (int j = 0; j < G4_RIPPLES_ALIVE; j++) {
                float n = latest - j;
                float age = story - g4_strand_land((int)n);
                if (n >= 4.0 + G4_RING_REPLICAS && age >= 0.0 && age < G4_RIPPLE_S) {
                    emitted += g4_landing_ripple(rq, rlen, age, t, w, n) * halo;
                }
            }
        }
    }
    // The wave's rim carries the circle's light out (the flame edge's, turned gold).
    if (any(rim_light > 0.0)) {
        float3 edge = g4_flame_edge(t, size, warm, lum, glow_col);
        float3 gold = GR_WARM_GOLD * dot(edge, luma3) / dot(GR_WARM_GOLD, luma3);
        // Paler than the circle's deepest gold: light, not a drawn outline.
        rim_light *= lerp(edge, gold, 0.5 * ring_gold);
    }
    float bokeh_vis = envelop ? smoothstep(0.5, 1.0, p) : 1.0;
    if (cover > 0.0) {
        emitted += g4_bokeh(q0, t, clk.push, 0.4 + 0.6 * energy) * cover * bokeh_vis;
    }
    emitted += gathered * (envelop || hold ? 1.0 : drop);
    if (strands > 0.0) {
        // The (at most 3) strands alive now: the latest started one and the two before it.
        int newest = (int)min(floor((story - G4_FIRST_LAND_S + G4_STRAND_TRAVEL_S)
            / G4_STRAND_EVERY_S), started_max);
        [unroll] for (int j = 0; j < 3; j++) {
            int kin = newest - j;
            if (kin >= 0) {
                float alpha;
                float head = g4_strand_head(kin, story, alpha);
                emitted += g4_wisp(kin, r, angle, t, head, 1.0, GR_LIGHT, alpha * strands);
            }
        }
    }
    // The final ray, sent at the release: its impact launches the wave.
    if (clk.final_since > -G4_STRAND_TRAVEL_S && clk.final_since < 0.4 && c6.z > 0.0) {
        float alpha;
        float head = g4_ray_head(clk.final_since, alpha);
        int kf = (int)max(started_max, 0.0) + 1;
        emitted += g4_wisp(kf, r, angle, t, head, 1.0, GR_LIGHT, alpha * cover);
    }
    if (trails > 0.0) {
        [unroll] for (int kout = 0; kout < G4_STRANDS; kout++) {
            emitted += g4_wisp(kout, r, angle, t, trail_head, -1.0, GR_WARM_LIGHT,
                trails * G4_TRAIL_GAIN);
        }
    }
    if (drop > 0.0) {
        // Round window that reaches 0 before its edge (no visible draw box).
        if (fr < G4_FLAME_R) {
            float window = 1.0 - smoothstep(G4_FLAME_R * 0.7, G4_FLAME_R, fr);
            emitted += (g4_blade(q, t, energy, lum, G4_FLARE_UP * pulse) * drop
                + gr_dust(q, t) * drop * (1.0 - banner)) * window;
        }
        // Embers kicked up by the landings (their box holds every speck's whole halo).
        if (abs(q.x) < 0.07 && q.y > -0.02 && q.y < 0.2) {
            emitted += g4_landing_embers(q, t, story, latest) * drop * (1.0 - banner);
        }
        // The flame's close glow in the air (drawn everywhere: no box edge).
        emitted += glow_col * drop * min(size * lum, 2.5) * 0.035 * exp(-r / 0.035) * cover;
        // Its wide bloom in the dark, swelling with each landing and the flare.
        emitted += glow_col * drop * min(size * lum, 2.5) * G4_BLOOM_GAIN
            * (1.0 + 1.5 * pulse + 2.0 * flare) * exp(-r / G4_BLOOM_R) * cover;
    }
    if (pool_vis > 0.0) {
        emitted += g4_light_pool(rlen, energy, w) * pool_vis;
    }
    if (motes > 0.0) {
        // Pollen: the motes, warmer and thinned out away from the drop.
        emitted += gr_motes(q, t) * float3(1.0, 0.86, 0.52) * motes * 0.6 * exp(-r / 0.4);
    }
    emitted += rim_light;
    if (shimmer > 0.0) {
        // The sparks follow the character: c5 = its body centre projected this frame, scaled by
        // distance; else the fixed focus (body centre G4_BODY_Y below it).
        float2 qs = q;
        if (c5.w > 0.5) {
            float s = clamp(c5.z, 0.25, 4.0);
            qs = float2((i.uv.x - c5.x) * aspect, c5.y - i.uv.y) / s + float2(0.0, G4_BODY_Y);
        }
        if (abs(qs.x) < 0.22 && abs(qs.y - G4_BODY_Y) < 0.42) {
            emitted += g4_shimmer(qs, t, shimmer, w);
        }
    }
    GraceOut o;
    // The letters, the grey and the veil are already encoded: added after the encode.
    float3 veil_light = 0.0;
    if (veil && cover > 0.0) {
        veil_light = cover * g4_veil(i.uv, length(q0 * float2(0.85, 1.0)), t, clk.push, energy);
    }
    o.light = float4(max(grace_out(emitted) + g4_dither(i.pos.xy, t, 1.5 * cover), 0.0)
        + timed_banner + grey + veil_light, 0.0);
    o.keep = float4(out_pq() ? pq_gain(keep) : keep, 1.0);
    return o;
}

// ---- Light-up (`ps_grace_light`: second pass while the wave runs, dst x (1 + f)) ----
// A warm band just behind the wave's rim, then a faint warmth that settles. Multiplying keeps
// black black and every surface's own texture.
[RootSignature(RS)]
float4 ps_grace_light(VsOut i) : SV_Target {
    G4Clock clk = g4_clock(c0.z, saturate(c0.y), max(c4.w, 0.0));
    if (c0.z < 1.5 || clk.x <= 0.0 || clk.x >= 1.0) {
        return 0.0;
    }
    float t = c0.x;
    float2 q = float2((i.uv.x - c1.x) * c0.w, c1.y - i.uv.y) / clk.push;
    float r = length(q * float2(0.85, 1.0));
    float angle = atan2(q.y, q.x);
    angle += angle < 0.0 ? 6.28318 : 0.0;
    float2 w = gr_wisps(q, t);
    G4Wave wave = g4_wave(q, r, angle, t, w, clk.x);
    float x = clk.x;
    float a = (wave.past - 0.6 * wave.soft) / (0.45 * wave.soft + 0.02);
    float f = G4_LIGHT_PEAK * exp(-a * a) * g4_wave_light(x)
        + G4_LIGHT_REST * smoothstep(0.0, wave.soft, wave.past) * (1.0 - smoothstep(0.25, 0.9, x));
    // The light's own texture (the wisp sheet), only where the world shows.
    f *= (0.85 + 0.3 * w.x) * wave.shown;
    float3 gain = f * G4_LIGHT_TINT;
    // Linear and HDR10 back buffers: the same visible brightening as on the encoded value.
    if (out_pq()) {
        gain = pq_gain(1.0 + gain) - 1.0;
    } else if (c2.z > 0.5) {
        gain = pow(1.0 + gain, 2.2) - 1.0;
    }
    return float4(gain, 0.0);
}
