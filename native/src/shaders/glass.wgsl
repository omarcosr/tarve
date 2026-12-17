// Liquid glass on the GPU renderer (renderer/glass_gpu.rs): the backdrop blurred into each
// surface's slot of an atlas (two separable gaussian passes), then shaded as
// glass/mod.rs `shade` (and shaders/ui.hlsl `glassShade`) does. A frame captured more than
// once runs the passes per backdrop, each over its own surfaces' slots.
struct Globals {
    // Backdrop region origin (device px), backdrop pixels per device pixel, surface count.
    region: vec4<f32>,
    // Backdrop width, height; atlas width, height.
    sizes: vec4<f32>,
    // The surfaces shaded from this backdrop: first, end.
    stage: vec4<f32>,
}
struct Surface {
    // Texels of the slot: x0, y0, x1, y1.
    slot: vec4<f32>,
    // Device origin of the slot; merged (0/1); shape count.
    reach: vec4<f32>,
    // Blur sigma (device px), saturation, refraction, highlight.
    params: vec4<f32>,
    // Magnify, blend.
    more: vec4<f32>,
    tint: vec4<f32>,
    // Per shape: centre x, y, half width, half height | radius, relative opacity.
    shapes: array<vec4<f32>, 16>,
}
@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<storage, read> surfaces: array<Surface>;
@group(0) @binding(2) var src: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var dst: texture_storage_2d<rgba8unorm, write>;
// backdrop-filter colour functions, read by the filtered passes only (`blur_h_filtered`,
// `shade_filtered`): per surface its first stage row, its stages before the blur and after it,
// and the share of the filtered backdrop shown; then the stages, rows R, G, B each (weights of
// R, G, B and a constant; paint.rs `BackdropStages`).
@group(0) @binding(5) var<storage, read> filters: array<vec4<f32>>;

// `c` through `count` stages from row `first`, each clamped.
fn stages(c: vec3<f32>, first: i32, count: i32) -> vec3<f32> {
    var out = c;
    for (var j = 0; j < count; j++) {
        let r = filters[first + j * 3];
        let g = filters[first + j * 3 + 1];
        let b = filters[first + j * 3 + 2];
        out = clamp(vec3<f32>(dot(r.xyz, out) + r.w, dot(g.xyz, out) + g.w, dot(b.xyz, out) + b.w), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    return out;
}

fn find(t: vec2<f32>) -> i32 {
    let n = i32(globals.region.w);
    for (var i = 0; i < n; i++) {
        let s = surfaces[i].slot;
        if (t.x >= s.x && t.y >= s.y && t.x < s.z && t.y < s.w) {
            return i;
        }
    }
    return -1;
}

// Whether surface `i` is shaded from another backdrop: its texels are left as they are.
fn elsewhere(i: i32) -> bool {
    return f32(i) < globals.stage.x || f32(i) >= globals.stage.y;
}

fn blur(p: vec2<f32>, dir: vec2<f32>, sigma: f32, dims: vec2<f32>, lim: vec4<f32>) -> vec3<f32> {
    let r = i32(min(ceil(sigma * 3.0), 64.0));
    let falloff = -1.0 / (2.0 * sigma * sigma);
    var sum = textureSampleLevel(src, samp, clamp(p, lim.xy, lim.zw) / dims, 0.0).rgb;
    var wsum = 1.0;
    for (var j = 1; j <= r; j += 2) {
        let fj = f32(j);
        let w0 = exp(fj * fj * falloff);
        var w1 = 0.0;
        if (j + 1 <= r) {
            w1 = exp((fj + 1.0) * (fj + 1.0) * falloff);
        }
        let w = w0 + w1;
        let offset = fj + w1 / w;
        let a = textureSampleLevel(src, samp, clamp(p + dir * offset, lim.xy, lim.zw) / dims, 0.0).rgb;
        let b = textureSampleLevel(src, samp, clamp(p - dir * offset, lim.xy, lim.zw) / dims, 0.0).rgb;
        sum += (a + b) * w;
        wsum += 2.0 * w;
    }
    return sum / wsum;
}

// A bilinear read at `q` (backdrop pixels) whose four texels each go through the `pre` stages
// (first row, count) first, as the CPU filters the backdrop before blurring it: a fetch already
// blends texels, and the stages clamp. Texels stay inside `lim`.
fn staged_sample(q: vec2<f32>, lim: vec4<f32>, pre: vec2<i32>) -> vec3<f32> {
    let t = q - 0.5;
    let f = t - floor(t);
    let lo = vec2<i32>(lim.xy - 0.5);
    let hi = vec2<i32>(lim.zw - 0.5);
    let b0 = clamp(vec2<i32>(floor(t)), lo, hi);
    let b1 = clamp(vec2<i32>(floor(t)) + 1, lo, hi);
    let c00 = stages(textureLoad(src, b0, 0).rgb, pre.x, pre.y);
    let c10 = stages(textureLoad(src, vec2<i32>(b1.x, b0.y), 0).rgb, pre.x, pre.y);
    let c01 = stages(textureLoad(src, vec2<i32>(b0.x, b1.y), 0).rgb, pre.x, pre.y);
    let c11 = stages(textureLoad(src, b1, 0).rgb, pre.x, pre.y);
    return mix(mix(c00, c10, f.x), mix(c01, c11, f.x), f.y);
}

// `blur` with each texel through the `pre` stages before the blur first (filtered glass only).
fn blur_staged(p: vec2<f32>, dir: vec2<f32>, sigma: f32, lim: vec4<f32>, pre: vec2<i32>) -> vec3<f32> {
    let r = i32(min(ceil(sigma * 3.0), 64.0));
    let falloff = -1.0 / (2.0 * sigma * sigma);
    var sum = staged_sample(clamp(p, lim.xy, lim.zw), lim, pre);
    var wsum = 1.0;
    for (var j = 1; j <= r; j += 2) {
        let fj = f32(j);
        let w0 = exp(fj * fj * falloff);
        var w1 = 0.0;
        if (j + 1 <= r) {
            w1 = exp((fj + 1.0) * (fj + 1.0) * falloff);
        }
        let w = w0 + w1;
        let offset = fj + w1 / w;
        let a = staged_sample(clamp(p + dir * offset, lim.xy, lim.zw), lim, pre);
        let b = staged_sample(clamp(p - dir * offset, lim.xy, lim.zw), lim, pre);
        sum += (a + b) * w;
        wsum += 2.0 * w;
    }
    return sum / wsum;
}

fn slot_limits(s: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(s.xy + 0.5, s.zw - 0.5);
}

// The horizontal pass; `filtered`: each backdrop pixel through its surface's stages before the
// blur first.
fn blur_h_texel(id: vec3<u32>, filtered: bool) {
    if (f32(id.x) >= globals.sizes.z || f32(id.y) >= globals.sizes.w) {
        return;
    }
    let t = vec2<f32>(id.xy);
    let i = find(t);
    if (i < 0) {
        textureStore(dst, id.xy, vec4<f32>(0.0));
        return;
    }
    if (elsewhere(i)) {
        return;
    }
    let k = globals.region.z;
    let s = surfaces[i];
    let p = t + 0.5 - s.slot.xy + (s.reach.xy - globals.region.xy) * k;
    let dims = globals.sizes.xy;
    let sigma = max(s.params.x * k, 0.01);
    let lim = vec4<f32>(0.5, 0.5, dims - 0.5);
    var c: vec3<f32>;
    if (filtered) {
        c = blur_staged(p, vec2<f32>(1.0, 0.0), sigma, lim, vec2<i32>(i32(filters[i].x), i32(filters[i].y)));
    } else {
        c = blur(p, vec2<f32>(1.0, 0.0), sigma, dims, lim);
    }
    textureStore(dst, id.xy, vec4<f32>(c, 1.0));
}

@compute @workgroup_size(8, 8)
fn blur_h(@builtin(global_invocation_id) id: vec3<u32>) {
    blur_h_texel(id, false);
}

@compute @workgroup_size(8, 8)
fn blur_h_filtered(@builtin(global_invocation_id) id: vec3<u32>) {
    blur_h_texel(id, true);
}

@compute @workgroup_size(8, 8)
fn blur_v(@builtin(global_invocation_id) id: vec3<u32>) {
    if (f32(id.x) >= globals.sizes.z || f32(id.y) >= globals.sizes.w) {
        return;
    }
    let t = vec2<f32>(id.xy);
    let i = find(t);
    if (i < 0) {
        textureStore(dst, id.xy, vec4<f32>(0.0));
        return;
    }
    if (elsewhere(i)) {
        return;
    }
    let s = surfaces[i];
    let c = blur(t + 0.5, vec2<f32>(0.0, 1.0), max(s.params.x * globals.region.z, 0.01), globals.sizes.zw, slot_limits(s.slot));
    textureStore(dst, id.xy, vec4<f32>(c, 1.0));
}

fn sd_round_rect(p: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
    let r = max(min(radius, min(half.x, half.y)), 0.0);
    let d = abs(p) - half + r;
    return min(max(d.x, d.y), 0.0) + length(max(d, vec2<f32>(0.0))) - r;
}

fn sd_glass(i: i32, p: vec2<f32>) -> f32 {
    let a0 = surfaces[i].shapes[0];
    let b0 = surfaces[i].shapes[1];
    var d = sd_round_rect(p, a0.zw, b0.x);
    let n = i32(surfaces[i].reach.w);
    let k = max(surfaces[i].more.y, 1e-3);
    for (var j = 1; j < n; j++) {
        let a = surfaces[i].shapes[j * 2];
        let b = surfaces[i].shapes[j * 2 + 1];
        let ds = sd_round_rect(p - (a.xy - a0.xy), a.zw, b.x) + (1.0 - b.y) * (max(a.z, a.w) + k) * 1.05;
        let h = max(k - abs(d - ds), 0.0) / k;
        d = min(d, ds) - h * h * k * 0.25;
    }
    return d;
}

fn backdrop(s: Surface, q: vec2<f32>) -> vec3<f32> {
    let p = s.slot.xy + (q - s.reach.xy) * globals.region.z;
    let lim = slot_limits(s.slot);
    return textureSampleLevel(src, samp, clamp(p, lim.xy, lim.zw) / globals.sizes.zw, 0.0).rgb;
}

// The glass at an atlas texel; `filtered`: its blurred backdrop through its surface's stages
// after the blur, a share of it shown (`opacity()`).
fn shade_texel(id: vec3<u32>, filtered: bool) {
    if (f32(id.x) >= globals.sizes.z || f32(id.y) >= globals.sizes.w) {
        return;
    }
    let t = vec2<f32>(id.xy);
    let i = find(t);
    if (i < 0) {
        textureStore(dst, id.xy, vec4<f32>(0.0));
        return;
    }
    if (elsewhere(i)) {
        return;
    }
    let s = surfaces[i];
    let k = globals.region.z;
    let a0 = s.shapes[0];
    let b0 = s.shapes[1];
    let device = s.reach.xy + (t + 0.5 - s.slot.xy) / k;
    let uv = device - a0.xy;
    let sd = sd_glass(i, uv);
    var n = vec2<f32>(
        sd_glass(i, uv + vec2<f32>(1.0, 0.0)) - sd_glass(i, uv - vec2<f32>(1.0, 0.0)),
        sd_glass(i, uv + vec2<f32>(0.0, 1.0)) - sd_glass(i, uv - vec2<f32>(0.0, 1.0)),
    );
    n = n / max(length(n), 1e-4);
    let band = max(min(max(b0.x, 10.0), min(a0.z, a0.w)), 1.0);
    let tt = clamp(1.0 + sd / band, 0.0, 1.0);
    let curve = 1.0 - sqrt(max(0.0, 1.0 - tt * tt));
    let q = a0.xy + uv * (1.0 - s.more.x);
    // The sloped rim refracts toward the thick middle, as a real lens edge does: it shows the
    // inside of the box squeezed outward, never what lies past its edge (a neighbouring control).
    let bend = -n * min(s.params.z, band * 0.8) * curve;
    var c = vec3<f32>(
        backdrop(s, q + bend * (1.0 + 0.05 * curve)).r,
        backdrop(s, q + bend).g,
        backdrop(s, q + bend * (1.0 - 0.05 * curve)).b,
    );
    let luma = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    c = mix(vec3<f32>(luma), c, s.params.y);
    var cover = 1.0;
    if (filtered) {
        let f = filters[i];
        c = stages(c, i32(f.x) + i32(f.y) * 3, i32(f.z));
        // The tint over the backdrop, which shows `shown` of its filtered self over the frame.
        cover = 1.0 - (1.0 - s.tint.a) * (1.0 - f.w);
        c = (s.tint.rgb * s.tint.a + c * (1.0 - s.tint.a) * f.w) / max(cover, 1e-4);
    } else {
        c = mix(c, s.tint.rgb, s.tint.a);
    }
    let hl = s.params.w;
    // The light comes from the top left; its reflection off the far side lights the bottom right.
    let facing = clamp(dot(n, vec2<f32>(-0.55, -0.83)), 0.0, 1.0);
    let back = clamp(dot(n, vec2<f32>(0.55, 0.83)), 0.0, 1.0);
    let spec = max(facing, back * 0.6);
    let fresnel = pow(curve, 2.5);
    let reflect = hl * fresnel * (0.04 + 0.30 * spec * spec);
    let rim = clamp(1.0 - abs(sd + 0.8) / 1.1, 0.0, 1.0) * hl * (0.55 + 0.45 * spec);
    let u = uv / a0.zw - vec2<f32>(-0.35, -0.75);
    let sheen = clamp(1.0 - length(u) / 1.1, 0.0, 1.0);
    let light = reflect + rim + hl * 0.08 * sheen * sheen;
    var edge = 1.5;
    if (s.reach.z > 0.5) {
        edge = 0.5;
    }
    let alpha = clamp(edge - sd * k, 0.0, 1.0) * cover;
    textureStore(dst, id.xy, vec4<f32>(clamp(c + light, vec3<f32>(0.0), vec3<f32>(1.0)), alpha));
}

@compute @workgroup_size(8, 8)
fn shade(@builtin(global_invocation_id) id: vec3<u32>) {
    shade_texel(id, false);
}

@compute @workgroup_size(8, 8)
fn shade_filtered(@builtin(global_invocation_id) id: vec3<u32>) {
    shade_texel(id, true);
}
