// Glass (docs/ARCHITECTURE.md section 10; `liquid.rs` works out the numbers). Compiled into the
// .cso files beside it by `cargo run -p deskboxes-render --example liquid_lab -- compile`.
//
// The order of the steps and the shapes of the curves are those of Apple's `glassBackground` filter as
// rebuilt in IPR (ktiays, MIT license, THIRD_PARTY_NOTICES.md); the tone of the face and the light that
// bleeds in were fitted again to 130 colors photographed on iOS 27.
//
// Lengths are DIPs, from the middle of the glass.

cbuffer Glass : register(b0) {
    float4 place;     // a pixel's place: position * xy + zw
    float4 shape;     // half its width and height, corner radius, how far its slope turns toward an ellipse's
    float4 picture;   // a place in the picture of what is behind: p * xy + zw
    float4 texels;    // its texels to a DIP, levels in `soft`, how fine one pixel is (DIPs), corners as on iOS
    float4 bend;      // how far the edge bends (inner), over how much of it; the same for the outer light
    float4 blurs;     // blur in the middle, near the edge, on it and outside
    float4 cloud;     // the wide blur laid over: how wide, then as darken, lighten, normal
    float4 face;      // black becomes, white becomes, color kept, how bright white may be
    float4 wash;      // a color over it, and how much
    float4 bleed;     // light from around: reach, blur, how much, 1: into light places (else dark)
    float4 bleedTone; // black becomes, white becomes, color kept; how much of the outer light
    float4 line_;     // the dark line around it: how much of it at the top and bottom, its darkness, width, blur
    float4 shine;     // the light on the edge: cos of its spread, of the soft one's; how much; how high
    float4 gleam;     // what that makes of a color: brightness kept, color kept, added, box lighting
    float4 ring;      // the shadow inside the edge: width, blur, offset, how much
    float4 shadow;    // the shadow below: blur, offset, how much; how much of all of it shows
    float4 tintR;     // the glass' own color: rows of a color matrix, and how much
    float4 tintG;
    float4 tintB;
    float4 tint;      // x: how much
    float4 cover_;    // a place in `soft` where that says what is covered: p * xy + zw
    float4 veil;      // clear glass: how much of a small blur lies over the sharp picture, in the middle and at the
                      // edge; how much of all that `blurs` and `cloud` replace (1: regular glass); how wide the small blur is
    float4 shade;     // `clean`: how many `shades` there are
    // `clean`: what is drawn over the glass in the picture of it and can be seen through, lowest first: for each the
    // middle and half the size, its color (premultiplied), its corner radius.
    float4 shades[24];
    float4 liveRows[3]; // the compositor's color matrix
    float4 captured;    // previous pane relative to this one: center, half size
};

Texture2D sharp : register(t0); // what is behind
Texture2D soft : register(t1);  // the same, each level half as big and blurred more (level 0 is half)
SamplerState lin : register(s0);

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

float4 vs(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

// ---- What is behind, blurred ----

// Half as big: the kernel 1 3 3 1 both ways, in four reads.
cbuffer Down : register(b1) {
    float4 step_; // 1 / size of the target, 1 / size of the source
};
float4 down(float4 at : SV_Position) : SV_Target {
    float2 uv = at.xy * step_.xy, d = step_.zw * 0.75;
    return 0.25 * (sharp.SampleLevel(lin, uv + d * float2(-1, -1), 0) + sharp.SampleLevel(lin, uv + d * float2(1, -1), 0)
        + sharp.SampleLevel(lin, uv + d * float2(-1, 1), 0) + sharp.SampleLevel(lin, uv + d, 0));
}

// A Gaussian read of one level: four reads each way, of two texels each. `v`: its width squared, in
// that level's texels (0.4 to 2.4: eight texels hold it).
float4 round_read(Texture2D t, float2 uv, float level, float v) {
    float2 size;
    float n;
    t.GetDimensions(uint(level), size.x, size.y, n);
    float2 x = clamp(uv, 0.5 / size, 1 - 0.5 / size) * size - 0.5;
    float2 i = floor(x), f = x - i;
    float2 weight[4], at[4], all = 0;
    [unroll] for (int k = 0; k < 4; k++) {
        float2 a = 2 * k - 3 - f, b = a + 1;
        float2 wa = exp(-a * a / (2 * v)), wb = exp(-b * b / (2 * v));
        weight[k] = wa + wb;
        at[k] = (i + 2 * k - 2.5 + wb / weight[k]) / size;
        all += weight[k];
    }
    float4 c = 0;
    [unroll] for (int y = 0; y < 4; y++) {
        [unroll] for (int q = 0; q < 4; q++) {
            c += t.SampleLevel(lin, float2(at[q].x, at[y].y), level) * (weight[q].x * weight[y].y);
        }
    }
    return c / (all.x * all.y);
}

// What is behind at `p`, blurred by `sigma`: a true Gaussian of that width. (The levels are blurred
// by known amounts already, in level 0's texels, squared: (4^level - 1) / 4. The read adds the rest.)
float4 behind4(float2 p, float sigma) {
    float2 uv = p * picture.xy + picture.zw;
    float s = sigma * texels.x, v = s * s;
    if (v < 0.4) {
        // (Hardly at all: from the picture as it is.)
        return lerp(sharp.SampleLevel(lin, uv, 0), round_read(sharp, uv, 0, 0.4), v * 2.5);
    }
    float level = clamp(floor(0.5 * log2((v + 0.25) / 0.65)), 0, texels.y);
    float rest = clamp((v + 0.25) * exp2(-2 * level) - 0.25, 0.4, 6);
    float4 c;
    if (level < 0.5) c = round_read(sharp, uv, 0, rest);
    else c = round_read(soft, uv, level - 1, rest);
    return c;
}
float3 behind(float2 p, float sigma) {
    return behind4(p, sigma).rgb;
}

// ---- The shape ----

// Corners that begin early and turn slowly, as Apple's do.
static const float EARLY = 1.51639;

float2 length_and_dir(float2 q, out float2 n) {
    float2 o = max(q, 0);
    float l = length(o);
    n = l > 1e-5 ? o / l : (q.x > q.y ? float2(1, 0) : float2(0, 1));
    return float2(l, min(max(q.x, q.y), 0));
}

// How far `p` is outside (inside: below 0), and which way is out there.
float outside(float2 p, out float2 n) {
    float2 s = float2(p.x < 0 ? -1 : 1, p.y < 0 ? -1 : 1), h = shape.xy;
    float r = shape.z;
    p = abs(p);
    // The slope is that of a rounder box, a little that of an ellipse: no creases at the corners.
    float e = min(r * EARLY, min(h.x, h.y));
    float2 round_, slope;
    float2 l = length_and_dir(p - h + e, slope);
    float d;
    [branch] if (texels.w > 0.5 && e > r * 1.02) {
        float2 u = max((p - h + e) / e, 0);
        float hi = max(u.x, u.y), lo = min(u.x, u.y), t = hi > 0 ? lo / hi : 0, m = length(u);
        float q = (((-0.5398552 * t + 1.8142069) * t - 1.9336953) * t + 0.3369532) * t + 0.4460091;
        float early = m + 1 - 1 / (1 - t * t * saturate(m) * q);
        // (Where a side is too short for that, the corner is an arc.)
        float grow = saturate((e / r - 1) / (EARLY - 1));
        float2 v = length_and_dir(p - h + r, round_);
        d = lerp(v.x + v.y - r, l.y + e * (early - 1), grow);
    } else {
        float2 v = length_and_dir(p - h + r, round_);
        d = v.x + v.y - r;
    }
    float2 o = float2(p.x, h.x * p.y / h.y);
    float ol = length(o);
    n = normalize(lerp(slope, ol > 1e-4 ? o / ol : slope, shape.w)) * s;
    return d;
}

// ---- Curves ----

// A quarter of a circle: how far the ray goes aside `depth` below the edge.
float bent(float depth, float far, float over) {
    float u = over > 0 ? saturate(depth / over) : 1;
    return far * (1 - sqrt(max(0, u * (2 - u))));
}

// At the very edge much of the picture is pressed into one pixel: how much there is to blur. (Apple does not, on
// screens where nobody sees single pixels: three to a DIP.)
float pressed_at(float depth, float in_) {
    if (bend.y <= 0 || in_ == 0) return 0;
    return abs(in_ - bent(depth + texels.z, bend.x, bend.y)) * 0.35 * saturate(1.5 * texels.z - 0.5);
}

// From 1 deep inside to 0 far outside a soft edge.
float falloff(float z) {
    z = clamp(z, -2, 2);
    float x = abs(z), t = 1 / (1 + 0.3275911 * x);
    float e = 1 - ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * exp(-x * x);
    return saturate(0.5 - 0.5023498 * (z < 0 ? -e : e));
}

float3 toned(float3 c, float black, float white, float chroma) {
    float l = dot(c, LUMA);
    return black + (white - black) * l + (c - l) * chroma;
}

float3 faced(float3 c) {
    float l = dot(c, LUMA);
    float up = face.x + (face.y - face.x) * l, to = face.x + (face.y - face.x) * l * (1 - (1 - face.w) * l);
    return lerp(toned(c, face.x, face.y, face.z) * (to / max(up, 1e-4)), wash.rgb, wash.a);
}

float blur_at(float d) {
    float deep = min(-min(shape.x, shape.y), -1.001);
    return d <= deep ? blurs.x : d < -1 ? lerp(blurs.x, blurs.y, (d - deep) / (-1 - deep)) : d < 0 ? lerp(blurs.y, blurs.z, d + 1) : blurs.w;
}

// ---- The glass ----

// What is behind, as sharp as Apple shows it: a picture half as fine as an iPhone's screen, spread out again.
// (On a screen as fine as that, texel for texel. Else what that comes to.)
float3 crisp(float2 p, float pressed) {
    float3 c = behind(p, sqrt(0.111 + pressed * pressed));
    [branch] if (abs(texels.x - 3) < 0.01 && pressed < 0.25) {
        float2 size;
        sharp.GetDimensions(size.x, size.y);
        float2 u = (p * picture.xy + picture.zw) * size * 0.5 - 0.5, i = floor(u), f = u - i;
        float2 a = (i * 2 + 1) / size, b = (i * 2 + 3) / size;
        float3 e = lerp(lerp(sharp.SampleLevel(lin, a, 0).rgb, sharp.SampleLevel(lin, float2(b.x, a.y), 0).rgb, f.x),
            lerp(sharp.SampleLevel(lin, float2(a.x, b.y), 0).rgb, sharp.SampleLevel(lin, b, 0).rgb, f.x), f.y);
        c = lerp(e, c, pressed * 4);
    }
    return c;
}

// Clear glass at `q`, `d` outside: the small blur lies over the sharp picture, twice as much in the middle as at the edge.
float3 veiled(float2 q, float d, float pressed) {
    float r = lerp(veil.x, veil.y, saturate(1 + d / max(min(shape.x, shape.y), 0.01)));
    float much = r * (1.16 - 0.24 * r);
    float3 c = crisp(q, pressed);
    return much > 0 ? lerp(c, behind(q, sqrt(veil.w * veil.w + pressed * pressed)), much) : c;
}

float3 glass(float2 p, float d, float2 n) {
    float depth = max(-d, 0);
    float in_ = bent(depth, bend.x, bend.y);
    float pressed = pressed_at(depth, in_);
    float3 c = 0;
    if (veil.z > 0) {
        float sigma = blur_at(d + in_);
        c = behind(p + n * in_, sqrt(sigma * sigma + pressed * pressed));
        if (cloud.x > 0) {
            float3 b = behind(p, cloud.x);
            c = cloud.z * max(c, b) + cloud.y * min(c, b) + (1 - cloud.y - cloud.z) * c;
            c = lerp(c, b, cloud.w);
        }
    }
    if (veil.z < 1) c = lerp(veiled(p + n * in_, d + in_, pressed), c, veil.z);
    if (bleedTone.w > 0 && d > -1) {
        float out_ = bent(depth, bend.z, bend.w);
        c = lerp(c, behind(p + n * out_, blur_at(d + out_)), bleedTone.w * smoothstep(-1, 0, d));
    }
    c = faced(c);
    if (bleed.z > 0) {
        float3 b = toned(behind(p + n * bent(depth, bleed.x, bleed.x), bleed.y), bleedTone.x, bleedTone.y, bleedTone.z);
        float l = saturate(dot(saturate(c), LUMA));
        l = bleed.w > 0.5 ? l : 1 - l;
        c = lerp(c, b, l * l * l * l * bleed.z);
    }
    c = saturate(c);
    if (tint.x > 0) {
        float4 v = float4(c, 1);
        c = lerp(c, saturate(float3(dot(tintR, v), dot(tintG, v), dot(tintB, v))), tint.x);
    }
    return c;
}

// One light on the edge, from `way`: how much of it falls on a place `depth` below.
float lobe(float depth, float high, float spread, float along, bool hard, float bias) {
    float t = saturate(depth / high);
    float r = hard ? 0.25 * (t < 1 ? 1 : 0) + 0.75 * (1 - t) : 1 - t;
    float px = texels.z;
    float v = r * saturate(depth / px + 0.5) * saturate((high - depth) / px + 0.5) * saturate((along - spread) / max(1 - spread, 1e-4));
    return v / max((1 - v) * bias + 1, 1e-4);
}

// (Light from above and from below: Apple's since iOS 27.)
float shining(float d, float2 n) {
    if (shine.z <= 0) return 0;
    float along = abs(n.y);
    return shine.z * (lobe(-d, shine.w, shine.x, along, true, 0) + lobe(-d, shine.w * 8, shine.y, along, false, 11.3333));
}

float3 lit(float3 c, float light) {
    float l = dot(c, LUMA);
    // (On the edge itself the two lights add up to more than one.)
    return saturate(c + (gleam.x * l + (c - l) * gleam.y + gleam.z - c) * light);
}

// A window above the left shoulder and its reflection in the opposite
// bevel. Use the curved normal so the light wraps the corners and fades
// along the sides. The narrow glint and the soft light inside it share
// one silhouette. Premultiplied so the live and wallpaper paths agree.
float4 box_light(float d, float2 n) {
    float depth = max(-d, 0);
    float facing = dot(n, float2(-0.49, -0.8717));
    float lobe = smoothstep(0.13, 0.99, abs(facing));
    float strength = lobe * (facing > 0 ? 0.94 : 0.78);
    // The highlight peaks at the lip, then falls away within the first DIP.
    float glint = saturate((1.0 - depth) / texels.z + 0.5) * (1 - 0.68 * saturate(depth - 0.22));
    float scatter = exp2(-0.53 * depth);
    float white = (0.045 + 0.50 * strength) * glint + (0.012 + 0.105 * strength) * scatter;
    float shade = (0.18 - 0.1 * strength) * scatter;
    return float4(white.xxx, white + shade * (1 - white));
}

// The dark line, just outside the edge and strongest at the sides.
float lined(float d, float2 n, float cover) {
    return line_.y >= 0 ? 0 : saturate((line_.z - d) / texels.z + 0.5) * (1 - cover) * lerp(line_.x, 1, n.x * n.x);
}

// (No steps in a dark, wide gradient.)
float dither(float2 at) {
    return (frac(52.9829189 * frac(dot(floor(at), float2(0.06711056, 0.00583715)))) - 0.5) / 255;
}

// ---- Its edge over a live wallpaper ----
//
// The compositor makes the glass and nothing else can see what is behind it. But what it made can be seen
// (a picture of the desktop's window), and Deskboxes knows what it drew on it: without that, the glass shows
// all it takes to bend its edge.

// Wallpaper newly under the glass gets the same color as the backdrop brush.
float3 live_color(float3 c) {
    float4 b = float4(c, 1);
    float4 v = float4(dot(liveRows[0], b), dot(liveRows[1], b), dot(liveRows[2], b), 1);
    return saturate(lerp(v.rgb, float3(dot(tintR, v), dot(tintG, v), dot(tintB, v)), tint.x));
}

// The shallowest source of an inward ray is the minimum of depth - bent(depth).
// Leave a pixel for bilinear filtering. Otherwise the source of a bright
// reflection disappears behind the reflection itself as a pane grows.
float live_depth(float pixel) {
    float nearest = bend.y + abs(bend.x) - length(bend.xy);
    return clamp(nearest - pixel, 0.5 * bend.y, 0.8 * bend.y);
}

// First: the glass without its edge, what is on it left out (alpha: how much of a place is known). Beside it
// the wallpaper, as this glass would show it.
float4 clean(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy * place.xy + place.zw, n;
    float d = outside(p, n);
    // (Red: something is drawn there. Green: other glass.)
    float2 on_it = soft.SampleLevel(lin, p * cover_.xy + cover_.zw, 0).rg;
    float3 c = sharp.SampleLevel(lin, p * picture.xy + picture.zw, 0).rgb;
    // (Shades over it, as on what is pointed at, are taken off again: they are drawn over the edge too.)
    for (int i = (int)shade.x - 1; i >= 0; i--) {
        float4 at = shades[i * 3], paint = shades[i * 3 + 1];
        float rad = shades[i * 3 + 2].x;
        float2 q = abs(p - at.xy) - at.zw + rad;
        float there = saturate(0.5 - (length(max(q, 0)) + min(max(q.x, q.y), 0) - rad) / shade.y);
        c = saturate((c - paint.rgb * there) / max(1 - paint.a * there, 0.1));
    }
    float known = 1 - on_it.r;
    if (d > -live_depth(shade.y)) {
        known *= d > 1.5 ? 1 - on_it.g : 0;
        c = live_color(c);
    }
    return float4(c * known, known);
}

// Fill small gaps from nearby pixels. Fade to the compositor's glass where
// a label or icon hides the source. Normalizing even a tiny contribution
// from far away used to stretch a dark patch across the whole label.
float4 seen(float2 p, float sigma) {
    // Only bare wallpaper needs the backdrop blur. Blurring the whole
    // capture a second time made a dark band as the search field grew.
    float2 q = abs(p - captured.xy) - captured.zw + shade.y;
    float d = length(max(q, 0)) + min(max(q.x, q.y), 0) - shade.y;
    float raw = smoothstep(-1, 1, d);
    sigma = sqrt(sigma * sigma + raw * shade.x * shade.x);
    float4 c = behind4(p, sigma);
    // Use the neighborhood for coverage so gaps between letters don't sparkle.
    float4 near = behind4(p, max(sigma, bend.y * 0.4));
    c += near * saturate(1 - c.a);
    return c * (smoothstep(0.06, 0.56, near.a) / max(c.a, 1e-5));
}

// Then: the edge, bent. It ends where the bending does.
float4 edge(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy * place.xy + place.zw, n;
    float d = outside(p, n), depth = max(-d, 0);
    float a = saturate(0.5 - d / texels.z) * (1 - smoothstep(0.40 * bend.y, live_depth(texels.z), depth));
    if (a <= 0) return 0;
    float in_ = bent(depth, bend.x, bend.y);
    float pressed = pressed_at(depth, in_);
    float4 c = seen(p + n * in_, sqrt(0.25 + pressed * pressed));
    if (bleedTone.w > 0 && d > -1) {
        c = lerp(c, seen(p + n * bent(depth, bend.z, bend.w), 2), bleedTone.w * smoothstep(-1, 0, d));
    }
    return c * a;
}

// Only its light, its line and its shadows, for over glass that something else draws. (What is behind them
// is not known here: taken as a middle gray.)
static const float MIDDLE = 0.45;
float4 rim(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy * place.xy + place.zw, n, m;
    float d = outside(p, n);
    float cover = saturate(0.5 - d / texels.z);
    float4 o = 0;
    if (cover < 1 && shadow.z > 0) {
        o.a = falloff(outside(p - float2(0, shadow.y), m) / shadow.x) * shadow.z;
    }
    if (cover > 0) {
        float r = outside(p - float2(0, ring.z), m) / ring.y;
        float left = 1 - ring.w * saturate(falloff(r * 0.70710678) - falloff((r + ring.x / ring.y) * 0.70710678));
        float light = shining(d, n);
        // (What it takes away and what it adds. Light alone has no alpha.)
        left *= 1 - saturate((1 - gleam.x) * light);
        float4 reflection = float4((gleam.z + max(gleam.x - 1, 0) * MIDDLE).xxx * light, 1 - left);
        o = lerp(o, gleam.w > 0 ? box_light(d, n) : reflection, cover);
    }
    float dark = lined(d, n, cover);
    if (dark > 0) {
        float k = 1 + line_.y * dark * (3 - 2 * MIDDLE);
        o = float4(o.rgb * k, 1 - (1 - o.a) * k);
    }
    return o * shadow.w;
}

float4 main(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy * place.xy + place.zw, n, m;
    float d = outside(p, n);
    float cover = saturate(0.5 - d / texels.z);
    float4 o = 0;
    // The shadow it throws, only outside.
    if (cover < 1 && shadow.z > 0) {
        o.a = falloff(outside(p - float2(0, shadow.y), m) / shadow.x) * shadow.z;
    }
    if (cover > 0) {
        float3 c = glass(p, d, n);
        if (gleam.w > 0) {
            float4 reflection = box_light(d, n);
            c = reflection.rgb + (1 - reflection.a) * c;
        } else {
            if (ring.w > 0) {
                float r = outside(p - float2(0, ring.z), m) / ring.y;
                c *= 1 - ring.w * saturate(falloff(r * 0.70710678) - falloff((r + ring.x / ring.y) * 0.70710678));
            }
            c = lit(c, shining(d, n));
        }
        o = lerp(o, float4(c + dither(at.xy), 1), cover);
    }
    float dark = lined(d, n, cover);
    if (dark > 0) {
        // It takes light from what is there (read a little blurred, on clear glass a little further in),
        // or from the glass where that would be darker.
        float3 c = behind(p, 0), b = behind(p - n * max(1.2 - 0.9 * line_.w, 0), line_.w);
        c = lerp(c, min(b, saturate(faced(b))), dark) * (1 - o.a) + o.rgb;
        o = float4(c * (1 + line_.y * dark * (3 - 2 * c)), 1);
    }
    return o * shadow.w;
}
