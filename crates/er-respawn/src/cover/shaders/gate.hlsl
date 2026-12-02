// The fog-gate fogs (`gold_fog`, `grey_fog`), after the game's fog wall: two grayscale sheets
// multiplied (fine veins over soft billows, soft clouds with dark creases), scrolled at different
// speeds, fading in and out on a 3 s loop, tinted and layered over a dark core. Both fogs are the
// same wall; only the palette differs.
//
// `ps_gate_bake` draws both sheets once into t1 (tiling: r veins, g clouds). `ps_gate` draws the
// wall each frame, alpha-blended over the frame. Coming in, the smoke closes on the character
// from the edges; clearing, it opens from the character outward.
//
// c0 = (time s, phase progress, phase, aspect); c1.xy = focus (uv), c1.w = seed;
// c2.z = the back buffer's encoding (`common.hlsl`); c3.z = palette (1 gold, 0 grey).

// ---- The sheets (`ps_gate_bake`, once) ----

// Gradient of lattice point `i` of a noise that repeats every `period` cells.
float2 gate_grad(float2 i, float period, float salt) {
    i -= period * floor(i / period);
    float a = 6.2831853 * hash13(float3(i, salt));
    return float2(cos(a), sin(a));
}

// Periodic gradient noise, about -0.7..0.7.
float gate_perlin(float2 p, float period, float salt) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    float a = dot(gate_grad(i, period, salt), f);
    float b = dot(gate_grad(i + float2(1.0, 0.0), period, salt), f - float2(1.0, 0.0));
    float c = dot(gate_grad(i + float2(0.0, 1.0), period, salt), f - float2(0.0, 1.0));
    float d = dot(gate_grad(i + float2(1.0, 1.0), period, salt), f - float2(1.0, 1.0));
    return lerp(lerp(a, b, u.x), lerp(c, d, u.x), u.y);
}

[RootSignature(RS)]
float4 ps_gate_bake(VsOut i) : SV_Target {
    float2 uv = i.uv;
    // A slow curl through both sheets (periodic in uv, so the sheets still tile).
    float2 curl = float2(gate_perlin(uv * 3.0, 3.0, 1.0), gate_perlin(uv * 3.0 + 7.0, 3.0, 2.0));

    // Veins: inverted turbulence, thin bright lines at every scale, over a faint billow.
    float2 p = uv * 4.0 + curl * 0.8;
    float period = 4.0;
    float turb = 0.0;
    float amp = 0.5;
    float norm = 0.0;
    // Six octaves: the finest is 8 texels wide (finer ones alias where the curl squeezes them).
    [unroll] for (int k = 0; k < 6; k++) {
        turb += amp * abs(gate_perlin(p, period, 10.0 + k));
        norm += amp;
        p *= 2.0;
        period *= 2.0;
        amp *= 0.58;
    }
    float t = saturate(turb / norm * 2.6);
    float lines = 1.0 - t;
    lines *= lines;
    lines *= lines;
    float cells = 0.5 + gate_perlin(uv * 4.0 + curl * 0.6, 4.0, 20.0);

    // Clouds: soft fbm billows split by dark creases.
    float2 c = uv * 3.0 + curl * 0.5;
    float fbm = 0.0;
    amp = 0.6;
    period = 3.0;
    [unroll] for (int m = 0; m < 5; m++) {
        fbm += amp * gate_perlin(c, period, 30.0 + m);
        c *= 2.0;
        period *= 2.0;
        amp *= 0.5;
    }
    float crease = smoothstep(0.0, 0.12, abs(gate_perlin(uv * 6.0 + curl * 0.4, 6.0, 40.0)));
    float clouds = smoothstep(0.15, 0.85, 0.5 + fbm) * (0.45 + 0.55 * crease);

    float veins = saturate(0.85 * lines * (0.5 + 0.7 * cells) + 0.22 * saturate(cells));
    return float4(veins, clouds, 0.0, 1.0);
}

// ---- The wall (`ps_gate`, each frame) ----

// Gold palette (sRGB): the wall's tint (its brightest veins), darkest smoke, olive-gold body.
static const float3 GATE_TINT = float3(0.773, 0.710, 0.486);
static const float3 GATE_DARK = float3(0.110, 0.088, 0.045);
static const float3 GATE_SMOKE = float3(0.600, 0.470, 0.190);

// Grey palette: a pale, slightly cool mist with near-white veins over a mid-grey core.
static const float3 GREY_TINT = float3(0.930, 0.940, 0.960);
static const float3 GREY_DARK = float3(0.240, 0.250, 0.265);
static const float3 GREY_SMOKE = float3(0.600, 0.615, 0.640);

float2 gate_rot(float2 v, float a) {
    float s = sin(a);
    float c = cos(a);
    return float2(c * v.x - s * v.y, s * v.x + c * v.y);
}

[RootSignature(RS)]
float4 ps_gate(VsOut i) : SV_Target {
    float time = c0.x;
    float p = saturate(c0.y);
    float phase = c0.z;
    float aspect = c0.w;
    float seed = c1.w;
    bool envelop = phase < 0.5;
    bool hold = phase >= 0.5 && phase < 1.5;
    float eased = p * p * (3.0 - 2.0 * p);
    bool gold = c3.z > 0.5;
    float3 tint = gold ? GATE_TINT : GREY_TINT;
    float3 dark = gold ? GATE_DARK : GREY_DARK;
    float3 smoke = gold ? GATE_SMOKE : GREY_SMOKE;

    // Distance from the character, in screen heights.
    float2 d = (i.uv - c1.xy) * float2(aspect, 1.0);
    float r = length(d);
    float2 dir = d / max(r, 1e-3);

    // Coming in, the smoke is drawn inward and turns a little; clearing, it drifts out and up.
    float inflow = envelop ? 1.0 - eased : 0.0;
    float opened = (!envelop && !hold) ? 1.0 - (1.0 - p) * (1.0 - p) : 0.0;
    float edge = smoothstep(0.0, 0.4, r);
    float2 q = gate_rot(d, 0.35 * inflow * edge);
    q += dir * edge * (0.45 * inflow - 0.35 * opened);
    q.y += 0.30 * opened;

    // The wall's distortion: a slow wobble.
    float2 wob = gate_sheets.Sample(wrap, q * 0.31 + float2(0.013, 0.021) * time + seed * 0.01).gg;
    q += (wob - 0.5) * float2(0.05, 0.035);
    // Large-scale shade: denser and lighter regions of the wall, rolling slowly.
    float big = gate_sheets.Sample(wrap, q * 0.17 + float2(-0.006, 0.011) * time + 0.37).g;

    // Four sheet layers taking turns over 3 s; each is re-placed while invisible, stretched
    // upright and scrolled at its own speed (the veins faster than the clouds).
    float dens = 0.0;
    [unroll] for (int k = 0; k < 4; k++) {
        float cycle = (time + 0.75 * k) / 3.0;
        float n = floor(cycle);
        float w = sin(3.14159 * frac(cycle));
        w *= w;
        float3 o = float3(hash13(float3(n, k, seed)), hash13(float3(k, n, seed + 1.0)),
                          hash13(float3(n, seed, k + 2.0)));
        float scale = 0.75 + 0.12 * k;
        float2 base = gate_rot(q, (o.z - 0.5) * 0.5) * float2(1.25, 0.72) * scale + o.xy * 9.0;
        float speed = 1.0 + 0.25 * k;
        float veins = gate_sheets.Sample(wrap, base + float2(0.012, 0.030) * speed * time).r;
        float clouds = gate_sheets.Sample(wrap, base * 0.63 + float2(-0.007, 0.016) * speed * time + 0.5).g;
        dens += w * veins * clouds;
    }
    dens *= 0.55 + 0.9 * big;

    // Body in the smoke colour (olive gold or grey), the densest veins toward the pale tint.
    float hot = saturate(dens * 1.6 - 0.45);
    float3 wall = dark * (0.75 + 0.5 * big) + smoke * dens * 1.3 + tint * hot * hot * 0.55;
    wall *= 1.0 + 0.15 * (c1.y - i.uv.y);

    // Coverage of the smoke (`mass`) and of lit veins ahead of it or left behind (`loose`).
    float ragged = (big - 0.5) * 0.7 + (dens - 0.3) * 0.35;
    float mass;
    float loose;
    if (envelop) {
        // Fast at first (the edges cloud over at once), then closing on the character.
        float closing = 1.0 - (1.0 - p) * (1.0 - p);
        float front = lerp(1.25, -0.35, closing);
        float x = r + ragged + max(i.uv.y - c1.y, 0.0) * 0.3;
        mass = smoothstep(front - 0.2, front + 0.25, x);
        loose = smoothstep(front - 0.6, front - 0.05, x) * saturate(0.4 + 2.0 * p);
        mass = max(mass, closing * 0.3 * big);
        mass = lerp(mass, 1.0, smoothstep(0.75, 1.0, p));
    } else if (hold) {
        mass = 1.0;
        loose = 0.0;
    } else {
        // Opaque at p = 0; the character is clear by p ~= 0.25, the screen's edges by p ~= 0.7;
        // a thinning haze is left behind and fades by p = 1.
        float hole = lerp(-0.45, 1.6, opened);
        mass = smoothstep(hole - 0.3, hole + 0.3, r - ragged);
        // The haze is faint and short: it must not tint the revealed world.
        float fade = 1.0 - smoothstep(0.0, 0.8, p);
        float haze = 0.22 * fade * fade * fade * saturate(dens * 1.5) * smoothstep(0.05, 0.35, r);
        mass = max(mass * (1.0 - smoothstep(0.55, 1.0, p)), haze);
        loose = fade * fade * smoothstep(0.08, 0.3, r);
    }
    // Loose veins: only the bright parts of the wall, glowing over the world.
    float lit = saturate(dens * 2.0 - 0.35);
    float loose_a = lit * loose;
    float alpha = saturate(mass + (1.0 - mass) * loose_a);
    float3 glow = tint * lit * 0.8;
    float3 colour = (wall * mass + glow * (1.0 - mass) * loose_a) / max(alpha, 1e-3);
    colour = min(colour, 1.0);
    if (out_pq()) {
        colour = pq_from_srgb(colour);
    } else if (c2.z > 0.5) {
        colour = pow(colour, 2.2);
    }
    float dither = (hash13(float3(i.pos.xy, time * 60.0)) - 0.5) / 255.0;
    return float4(max(colour + dither, 0.0), alpha);
}
