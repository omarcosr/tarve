// WGSL for Tidal. Lengths are Schwarzschild radii (the horizon is r = 1), the hole sits at the origin and its disk
// in the plane y = 0, turning about +y.

/** Texels per side of the stream plane's texture. */
export const STREAM_TEXELS = 1024;

/** One workgroup per debris segment rasterises it into the accumulation buffer, three `u32`s per texel: the filament's
 * core and glow (atomic max, 16-bit fixed point) and the nearest segment (atomic min of its distance in filament
 * widths, then where along the stream it is and on which side). */
export const splatStream = /* wgsl */ `
const TEXELS: u32 = ${STREAM_TEXELS}u;

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
  let i = group.x;
  let count = u32(uniforms.count);
  if (uniforms.streaming < 0.5 || i + 1u >= count) { return; }
  let a = debris[i];
  let b = debris[i + 1u];
  let light = min(a.w, b.w);
  if (light <= 0.0) { return; }
  let width = a.z;
  let reach = width * 7.0;
  let texel = 2.0 * uniforms.extent / f32(TEXELS);
  let low = vec2<i32>(floor((min(a.xy, b.xy) - reach + uniforms.extent) / texel));
  let high = vec2<i32>(floor((max(a.xy, b.xy) + reach + uniforms.extent) / texel));
  let first = clamp(low, vec2<i32>(0), vec2<i32>(i32(TEXELS) - 1));
  let last = clamp(high, vec2<i32>(0), vec2<i32>(i32(TEXELS) - 1));
  let span = vec2<u32>(last - first + 1);
  let ab = b.xy - a.xy;
  let length2 = max(dot(ab, ab), 1e-8);
  for (var k = lane; k < span.x * span.y; k += 64u) {
    let at = vec2<u32>(first) + vec2<u32>(k % span.x, k / span.x);
    let q = (vec2<f32>(at) + 0.5) * texel - uniforms.extent;
    let t = clamp(dot(q - a.xy, ab) / length2, 0.0, 1.0);
    let offset = q - (a.xy + ab * t);
    let d2 = dot(offset, offset);
    if (d2 > reach * reach) { continue; }
    let index = (at.y * TEXELS + at.x) * 3u;
    atomicMax(&accum[index], u32(light * exp(-d2 / (width * width)) * 65535.0));
    atomicMax(&accum[index + 1u], u32(light * exp(-d2 / (9.0 * width * width)) * 65535.0));
    let gap = u32(min(sqrt(d2) / width, 7.99) * 512.0);
    let along = u32(clamp((f32(i) + t) / f32(count - 1u), 0.0, 1.0) * 65535.0);
    let side = select(0u, 1u, ab.x * offset.y - ab.y * offset.x > 0.0);
    atomicMin(&accum[index + 2u], (gap << 20u) | (along << 4u) | side);
  }
}
`;

/** Turns the accumulation buffer into the stream texture (core, glow, along, signed distance in widths) and clears
 * it for the next frame. Without a stream it does nothing: the black hole's shader then does not read the texture. */
export const resolveStream = /* wgsl */ `
const TEXELS: u32 = ${STREAM_TEXELS}u;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if (uniforms.streaming < 0.5 || id.x >= TEXELS || id.y >= TEXELS) { return; }
  let index = (id.y * TEXELS + id.x) * 3u;
  let core = f32(atomicLoad(&accum[index])) / 65535.0;
  let glow = f32(atomicLoad(&accum[index + 1u])) / 65535.0;
  let nearest = atomicLoad(&accum[index + 2u]);
  atomicStore(&accum[index], 0u);
  atomicStore(&accum[index + 1u], 0u);
  atomicStore(&accum[index + 2u], 0xffffffffu);
  let gap = f32(nearest >> 20u) / 512.0;
  let along = f32((nearest >> 4u) & 0xffffu) / 65535.0;
  let side = select(-1.0, 1.0, (nearest & 1u) == 1u);
  textureStore(stream, vec2<i32>(id.xy), vec4<f32>(core, glow, along, gap * side));
}
`;

/** Ray-traces the hole from the camera through the scene's back-facing sky sphere. */
export const blackHole = /* wgsl */ `
const MASS: f32 = 0.5;
const DISK_IN: f32 = 3.0;
const DISK_OUT: f32 = 11.0;
const STEPS: i32 = 280;

fn pcg3(seed: vec3<u32>) -> vec3<u32> {
  var v = seed * 1664525u + 1013904223u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  v ^= v >> vec3<u32>(16u);
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  return v;
}

fn random3(cell: vec3<f32>) -> vec3<f32> {
  return vec3<f32>(pcg3(bitcast<vec3<u32>>(vec3<i32>(cell)))) * (1.0 / 4294967295.0);
}

/** Perlin's gradient for a lattice point: one of twelve cube edges, from a cheap integer hash. */
fn slope(cell: vec3<f32>, f: vec3<f32>) -> f32 {
  let c = bitcast<vec3<u32>>(vec3<i32>(cell));
  var h = (c.x * 73856093u) ^ (c.y * 19349663u) ^ (c.z * 83492791u);
  h = (h ^ (h >> 15u)) * 0x2c1b3c6du;
  h = (h ^ (h >> 12u)) >> 28u;
  let u = select(f.y, f.x, h < 8u);
  let v = select(select(f.z, f.x, h == 12u || h == 14u), f.y, h < 4u);
  return select(-u, u, (h & 1u) == 0u) + select(-v, v, (h & 2u) == 0u);
}

/** Gradient noise, about −1 … 1. */
fn noise(p: vec3<f32>) -> f32 {
  let i = floor(p);
  let f = p - i;
  let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
  let e = vec2<f32>(1.0, 0.0);
  return mix(
    mix(mix(slope(i, f), slope(i + e.xyy, f - e.xyy), u.x), mix(slope(i + e.yxy, f - e.yxy), slope(i + e.xxy, f - e.xxy), u.x), u.y),
    mix(mix(slope(i + e.yyx, f - e.yyx), slope(i + e.xyx, f - e.xyx), u.x), mix(slope(i + e.yxx, f - e.yxx), slope(i + e.xxx, f - e.xxx), u.x), u.y),
    u.z);
}

fn planck(micrometres: f32, kelvin: f32) -> f32 {
  return 1.0 / (pow(micrometres, 5.0) * (exp(14388.0 / (micrometres * kelvin)) - 1.0));
}

/** The colour of a black body, brightest channel 1, 6500 K white. */
fn blackbody(kelvin: f32) -> vec3<f32> {
  let t = clamp(kelvin, 900.0, 40000.0);
  let white = vec3<f32>(0.3229164, 0.3615343, 0.3972822);
  let rgb = vec3<f32>(planck(0.61, t), planck(0.55, t), planck(0.465, t)) / white;
  return rgb / max(max(rgb.r, rgb.g), rgb.b);
}

/** Glowing matter by heat, 0 → ~1.4: ember red, deep orange, gold, white-hot, then blue-white. */
fn incandescent(heat: f32) -> vec3<f32> {
  let t = max(heat, 0.0);
  var c = mix(vec3<f32>(0.05, 0.003, 0.0), vec3<f32>(0.62, 0.07, 0.01), smoothstep(0.0, 0.3, t));
  c = mix(c, vec3<f32>(1.0, 0.3, 0.04), smoothstep(0.25, 0.5, t));
  c = mix(c, vec3<f32>(1.0, 0.62, 0.2), smoothstep(0.45, 0.7, t));
  c = mix(c, vec3<f32>(1.0, 0.88, 0.66), smoothstep(0.65, 0.9, t));
  c = mix(c, vec3<f32>(1.0, 0.97, 0.93), smoothstep(0.85, 1.05, t));
  return mix(c, vec3<f32>(0.86, 0.92, 1.0), smoothstep(1.15, 1.5, t));
}

fn erf_approx(x: f32) -> f32 {
  return tanh(1.1283792 * x + 0.1009 * x * x * x);
}

/** The integral along the segment a → b of a unit-peak Gaussian of width sigma around the origin, in units of the
 * full integral through its centre: chained segments of a line sum exactly. */
fn line_glow(a: vec3<f32>, b: vec3<f32>, sigma: f32) -> f32 {
  let d = b - a;
  let len = length(d);
  if (len < 1e-6) { return 0.0; }
  let u = d / len;
  let t0 = -dot(a, u);
  let miss = max(dot(a, a) - t0 * t0, 0.0);
  if (miss > 25.0 * sigma * sigma) { return 0.0; }
  return exp(-miss / (sigma * sigma)) * 0.5 * (erf_approx((len - t0) / sigma) - erf_approx(-t0 / sigma));
}

/** Angular velocity of circular orbits in the Paczyński–Wiita potential the debris moves in. */
fn omega(r: f32) -> f32 {
  return sqrt(MASS * r) / ((r - 1.0) * r);
}

/** The disk's gas density at (r, phi): thin bright filaments with dark lanes between them, over broader clumps,
 * turning with the gas. Two copies a half cycle apart fade in and out in turn, so the pattern never winds up however
 * long it turns. Filaments finer than a pixel on the slanted disk, finer still in its second image, count as their mean. */
fn disk_gas(r: f32, phi: f32, order: i32) -> f32 {
  var total = 0.0;
  var norm = 0.0;
  let octaves = select(3, 2, order > 0);
  let unseen = select(0.04, 0.12, order > 0);
  for (var k = 0; k < 2; k++) {
    let phase = uniforms.clock / uniforms.flow + f32(k) * 0.5;
    let cycle = floor(phase);
    let weight = 1.0 - abs(2.0 * (phase - cycle) - 1.0);
    let seed = (cycle % uniforms.cycles) * 41.0 + f32(k) * 97.0;
    // The gas turns about +y, toward decreasing phi = atan2(z, x).
    let a = phi + omega(r) * uniforms.spin * (phase - cycle) * uniforms.flow;
    let ring = vec2<f32>(cos(a), sin(a));
    let lr = log(r);
    var filaments = unseen;
    var amp = 0.6;
    var p = vec3<f32>(ring * 2.6, lr * 26.0) + seed;
    for (var o = 0; o < octaves; o++) {
      let ridge = 1.0 - abs(noise(p));
      filaments += amp * ridge * ridge * ridge;
      p = p * vec3<f32>(2.05, 2.05, 1.95) + vec3<f32>(5.3, 1.7, 9.1);
      amp *= 0.55;
    }
    let clumps = smoothstep(-0.5, 0.55, noise(vec3<f32>(ring * 1.4, lr * 5.0) + seed + 13.0));
    total += weight * filaments * (0.3 + 1.1 * clumps);
    norm += weight * weight;
  }
  return total / sqrt(max(norm, 0.25)) * 1.6;
}

/** Light and opacity of the disk where the ray crosses it: \`back\` is the ray's direction, away from the camera. */
fn disk(hit: vec3<f32>, back: vec3<f32>, order: i32) -> vec4<f32> {
  let r = length(hit.xz);
  if (r < 1.6 || r > DISK_OUT * 1.2) { return vec4<f32>(0.0); }
  let phi = atan2(hit.z, hit.x);
  // Novikov–Thorne flux, 1 at its peak (r ≈ 4.08): zero at the innermost stable orbit.
  let flux = pow(DISK_IN / r, 3.0) * max(1.0 - sqrt(DISK_IN / r), 0.0) / 0.0566;
  let edge = smoothstep(2.6, 3.4, r) * (1.0 - smoothstep(DISK_OUT * 0.4, DISK_OUT * 1.2, r));
  // Images past the second come from rays that circled the hole, within a pixel or two of the shadow: neighbouring
  // pixels land far apart on the disk, so its detail would only sparkle there. They see its mean instead.
  var gas = 0.5;
  if (order < 2) { gas = disk_gas(r, phi, order); }

  // The swallowed star lights the gas plunging inside the innermost stable orbit, and a shock runs out along the
  // disk: a thin hot front, and behind it the filaments it passed still glowing, cooling toward the hole.
  let flare = uniforms.accretion.x;
  let plunge = flare * smoothstep(1.7, 2.5, r) * (1.0 - smoothstep(3.0, 5.0, r));
  let shockRadius = uniforms.accretion.y;
  let shock = uniforms.accretion.z;
  let behind = r - shockRadius;
  let shockSide = behind / (0.06 + 0.022 * shockRadius);
  let front = shock * exp(-shockSide * shockSide);
  let wake = shock * select(0.0, exp(behind / (0.5 + 0.18 * shockRadius)), behind < 0.0);

  // Doppler beaming and gravitational redshift: the side turning toward the camera is brighter and bluer.
  let beta = min(sqrt(MASS / max(r - 1.0, 0.6)), 0.75);
  let along = vec3<f32>(hit.z, 0.0, -hit.x) / r;
  let gamma = 1.0 / sqrt(1.0 - beta * beta);
  let g = sqrt(max(1.0 - 1.0 / r, 0.05)) / (gamma * (1.0 - beta * dot(along, -back)));

  // Colour and brightness both follow the observed temperature, so dim gas glows red and only the hottest is white:
  // T ∝ F^¼ seen through the Doppler and gravitational shift g, its light ∝ T⁴.
  let inner = exp(-(r - 3.0) / 2.5);
  let heat = uniforms.disk.x * pow(flux, 0.35) * g + 0.02 * min(flare, 3.0) * inner + 0.1 * wake;
  let power = uniforms.disk.y * pow(heat, 4.0) * (1.0 + 0.3 * flare * inner) * (1.0 + 1.2 * wake);
  let filaments = pow(gas, 1.4) * edge;
  var light = incandescent(heat) * power * filaments;
  light += incandescent(0.62 + 0.3 * front) * front * 9.0 * pow(gas, 1.6) * edge * g;
  light += incandescent(1.1) * plunge * gas * 3.0;
  // Seen at a slant the ray crosses more gas, so the near side hides more of what is behind it.
  let thin = (1.0 - exp(-gas * 1.8)) * max(edge, min(plunge, 1.0));
  let alpha = 1.0 - pow(1.0 - thin, min(1.0 / max(abs(back.y), 0.01), 2.2));
  return vec4<f32>(light, alpha);
}

/** The stream where the ray crosses its orbital plane. */
fn stream_light(hit: vec3<f32>, back: vec3<f32>) -> vec4<f32> {
  let extent = uniforms.streamU.w;
  let q = vec2<f32>(dot(hit, uniforms.streamU.xyz), dot(hit, uniforms.streamV.xyz));
  if (any(abs(q) > vec2<f32>(extent))) { return vec4<f32>(0.0); }
  let s = textureSampleLevel(stream, bilinear, q / (2.0 * extent) + 0.5, 0.0);
  if (s.y < 0.002) { return vec4<f32>(0.0); }
  let r = length(q);
  // Fibres and knots run along the debris order; while the stream is still short they would crowd into grain.
  let grown = smoothstep(0.3, 1.2, uniforms.accretion.w);
  let fibres = 1.0 - grown * 0.38 * (1.0 - sin(s.w * 3.4 + noise(vec3<f32>(s.z * 70.0, s.w * 0.8, uniforms.clock * 0.7)) * 4.0));
  let knots = 1.0 + grown * 0.6 * noise(vec3<f32>(s.z * 34.0, 3.1, 0.0));
  let normal = cross(uniforms.streamU.xyz, uniforms.streamV.xyz);
  let slant = 1.0 / max(abs(dot(back, normal)), 0.3);
  let gravity = sqrt(max(1.0 - 1.0 / r, 0.0));
  let core = s.x * fibres * knots;
  // Hot to cool: the gas heats as it falls in, and its leading end (the most bound, swallowed first) runs hottest;
  // the core of the filament is hotter than its edges.
  let heat = clamp(0.3 + 0.45 * pow(3.6 / r, 0.8) + 0.2 * (1.0 - s.z), 0.2, 1.25);
  var light = incandescent(heat * (0.75 + 0.35 * s.x)) * core * 4.5 * heat + incandescent(heat * 0.55) * s.y * 0.9;
  // Sparks: sparse hot motes flung off around the filament, flickering.
  let cell = vec2<f32>(s.z * 420.0 - uniforms.clock * 3.0, s.w * 0.8);
  let mote = random3(vec3<f32>(floor(cell), 7.0));
  let offset = fract(cell) - (0.3 + 0.4 * mote.yz);
  let flicker = 0.5 + 0.5 * sin(uniforms.clock * (9.0 + 14.0 * mote.y) + mote.z * 6.28);
  let spark = step(0.94, mote.x) * exp(-dot(offset, offset) * 90.0) * flicker * grown * smoothstep(0.02, 0.15, s.y);
  light += incandescent(1.0) * spark * 6.0;
  return vec4<f32>(light * slant * gravity * uniforms.streamV.w, clamp(core * 0.55, 0.0, 0.8));
}

/** The lensed sky: three layers of point stars over a faint dust lane. \`dx\` and \`dy\` are how the arriving direction
 * changes from one pixel to the next: through them each star is drawn as a round dot on screen however the lens
 * stretches the sky there, brightened by the lens's magnification as a point source is. */
fn sky(dir: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>) -> vec3<f32> {
  var light = vec3<f32>(0.0);
  let xx = dot(dx, dx);
  let xy = dot(dx, dy);
  let yy = dot(dy, dy);
  let det = xx * yy - xy * xy;
  let gain = clamp(uniforms.pixel * uniforms.pixel / max(sqrt(max(det, 0.0)), 1e-12), 0.0, 6.0);
  // The faint layers thin out on small screens, where the same sky falls on fewer pixels.
  let faint = clamp(0.00065 / uniforms.pixel, 0.3, 1.0);
  if (det > 1e-20) {
    for (var layer = 0; layer < 3; layer++) {
      let scale = 60.0 * pow(2.2, f32(layer));
      let p = dir * scale;
      let cell = floor(p);
      let h = random3(cell + f32(layer) * 1031.0);
      if (h.x < 0.92) { continue; }
      // Kept to the middle of its cell, so the cell's edge never cuts a star.
      let gap = normalize(cell + 0.3 + 0.4 * h.zyx) - dir;
      let gx = dot(dx, gap);
      let gy = dot(dy, gap);
      let px = (yy * gx - xy * gy) / det;
      let py = (xx * gy - xy * gx) / det;
      let size = pow((h.x - 0.92) / 0.08, 8.0) * 2.4 + 0.035;
      let colour = mix(vec3<f32>(1.0, 0.72, 0.48), vec3<f32>(0.75, 0.85, 1.0), h.y);
      light += colour * size * gain * exp(-(px * px + py * py) * 1.6) * select(faint, 1.0, layer == 0) / (1.0 + f32(layer) * 0.7);
    }
  }
  let band = 1.0 - abs(dot(dir, normalize(vec3<f32>(0.35, 0.82, -0.45))));
  let dust = clamp(0.5 + noise(dir * 3.0) * 0.7 + noise(dir * 7.0) * 0.35, 0.0, 1.0);
  light += vec3<f32>(0.010, 0.012, 0.022) * pow(band, 8.0) * dust;
  return light;
}

/** Where the segment a → b (relative to the star's centre) first meets its surface, 0 … 1, or 2 if it does not. The
 * star is a sphere stretched along \`axis\`, more on the half toward the hole: a teardrop pointing at it. */
fn star_entry(a: vec3<f32>, b: vec3<f32>, axis: vec3<f32>, far: f32, near: f32, radius: f32) -> f32 {
  var best = 2.0;
  for (var side = 0; side < 2; side++) {
    let squash = 1.0 / select(far, near, side == 1) - 1.0;
    let sa = a + axis * dot(a, axis) * squash;
    let d = b + axis * dot(b, axis) * squash - sa;
    let qa = dot(d, d);
    let qb = dot(sa, d);
    let disc = qb * qb - qa * (dot(sa, sa) - radius * radius);
    if (disc > 0.0) {
      let t = (-qb - sqrt(disc)) / qa;
      if (t >= 0.0 && t <= 1.0 && (dot(mix(a, b, t), axis) < 0.0) == (side == 1)) { best = min(best, t); }
    }
  }
  return best;
}

/** The star's corona and prominences, seen where the ray passes closest to it (one segment per ray holds that
 * point): a thin hot base, faint streamers and fine loops of flame rising from the limb. */
fn corona(sa: vec3<f32>, sb: vec3<f32>, radius: f32) -> vec3<f32> {
  let d = sb - sa;
  let t = -dot(sa, d) / max(dot(d, d), 1e-9);
  if (t <= 0.0 || t > 1.0) { return vec3<f32>(0.0); }
  let c = sa + d * t;
  let b = length(c);
  let height = (b - radius) / radius;
  if (height < 0.0 || height > 3.0) { return vec3<f32>(0.0); }
  let dir = c / b;
  let clock = uniforms.clock;
  // A ragged fringe of flame: tongues of uneven height licking up from the limb, a few rising much higher.
  let tongues = 0.5 + 0.5 * noise(dir * 9.0 + vec3<f32>(0.0, clock * 0.4, 0.0));
  let tall = smoothstep(0.25, 0.75, noise(dir * 3.0 - vec3<f32>(clock * 0.1, 0.0, 0.0)));
  let reach = 0.03 + 0.12 * tongues * tongues + 0.45 * tall * tongues;
  let flame = clamp(1.0 - height / reach, 0.0, 1.0);
  let lace = 0.55 + 0.45 * abs(noise(dir * 22.0 + vec3<f32>(height * 6.0, 0.0, clock * 0.6)));
  let base = exp(-height * 9.0);
  return incandescent(0.72 - 0.25 * min(height * 2.0, 1.0)) * base * 1.1 + incandescent(0.55 + 0.25 * flame) * flame * flame * lace * 1.8;
}

/** The jets along the spin axis (y) crossed by the segment a → b: the integral of a Gaussian across the axis, in
 * closed form, so long steps miss nothing; the width and fade along the axis are taken where the ray passes closest. */
fn jet_light(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
  let d = b - a;
  let across2 = dot(d.xz, d.xz);
  if (across2 < 1e-8) { return vec3<f32>(0.0); }
  let t0 = -dot(a.xz, d.xz) / across2;
  let miss2 = max(dot(a.xz, a.xz) - t0 * t0 * across2, 0.0);
  let height = abs(mix(a.y, b.y, clamp(t0, 0.0, 1.0)));
  let width = 0.05 + 0.025 * height;
  if (miss2 > 16.0 * width * width) { return vec3<f32>(0.0); }
  let across = sqrt(across2);
  let span = 0.5 * (erf_approx((1.0 - t0) * across / width) - erf_approx(-t0 * across / width)) * length(d) / across;
  let reach = uniforms.jet.y;
  let along = smoothstep(2.4, 4.4, height) * (1.0 - smoothstep(reach * 0.4, reach, height)) * exp(-height / 7.0);
  let knots = 0.6 + 0.4 * noise(vec3<f32>(0.0, height * 0.7 - uniforms.clock * 14.0, 0.0));
  // A white-hot core in a blue sheath of synchrotron light.
  let profile = vec3<f32>(0.12, 0.3, 1.0) * exp(-miss2 / (width * width)) * 0.7
    + vec3<f32>(0.7, 0.85, 1.0) * exp(-miss2 / (0.05 * width * width)) * 0.6;
  return profile * span * along * knots * uniforms.jet.x * smoothstep(0.03, 0.25, uniforms.jet.x) * 45.0;
}

fn bend(p: vec3<f32>, h2: f32) -> vec3<f32> {
  let r2 = dot(p, p);
  return -1.5 * h2 * p / (r2 * r2 * sqrt(r2));
}

fn fragment(in: VertexOutput) -> vec4<f32> {
  let eye = camera_position();
  var pos = eye;
  var vel = normalize(in.world_position.xyz - eye);
  let spin = cross(pos, vel);
  let h2 = dot(spin, spin);
  // The photon ring: rays whose impact parameter is just above the critical 3√3/2 circle the hole before escaping.
  // Drawn from the impact parameter, about a pixel wide whatever the resolution.
  let impact = sqrt(h2);
  let ringWidth = max(fwidth(impact) * 0.7, 0.008);
  let ringSide = (impact - 2.604) / ringWidth;
  let ringTurn = 1.0 + 0.45 * dot(normalize(spin), vec3<f32>(0.0, -1.0, 0.0));
  var light = vec3<f32>(0.0);
  var through = 1.0;
  var escaped = false;
  var crossings = 0;

  let starOn = uniforms.star.w > 0.0;
  let starAxis = uniforms.starAxis.xyz;
  let stretch = uniforms.starAxis.w;
  let stretchFar = 1.0 + 0.45 * (stretch - 1.0);
  let stretchNear = 1.0 + 1.6 * (stretch - 1.0);
  let squash = 1.0 / stretch - 1.0;
  let streamNormal = cross(uniforms.streamU.xyz, uniforms.streamV.xyz);
  let streamOn = uniforms.streamV.w > 0.0;
  let jetOn = uniforms.jet.x > 0.0;

  for (var i = 0; i < STEPS; i++) {
    let r = length(pos);
    let h = min(0.045 * r * r, 0.3 * r);
    // Fourth-order Runge–Kutta on the Schwarzschild photon orbit equation.
    let a1 = bend(pos, h2);
    let a2 = bend(pos + vel * (0.5 * h), h2);
    let a3 = bend(pos + (vel + a1 * (0.5 * h)) * (0.5 * h), h2);
    let a4 = bend(pos + (vel + a2 * (0.5 * h)) * h, h2);
    let prev = pos;
    pos = pos + h * (vel + h * (a1 + a2 + a3) / 6.0);
    vel = vel + h * (a1 + 2.0 * a2 + 2.0 * a3 + a4) / 6.0;
    let seg = pos - prev;
    let back = normalize(seg);

    if (starOn) {
      // The star, drawn out along the line to the hole. Its glow and corona are measured in coordinates squashed by
      // its mean stretch, so they stretch with it.
      let a = prev - uniforms.star.xyz;
      let b = pos - uniforms.star.xyz;
      let radius = uniforms.star.w;
      let sa = a + starAxis * dot(a, starAxis) * squash;
      let sb = b + starAxis * dot(b, starAxis) * squash;
      // How near this segment comes to the star, in its radii squared: past eight its glow is nothing, and its
      // surface, at most 1.6 times its mean stretch, is within two.
      let sd = sb - sa;
      let nearest = sa + sd * clamp(-dot(sa, sd) / max(dot(sd, sd), 1e-9), 0.0, 1.0);
      let near2 = dot(nearest, nearest) / (radius * radius);
      var entry = 2.0;
      if (near2 < 4.0) { entry = star_entry(a, b, starAxis, stretchFar, stretchNear, radius); }
      if (near2 < 64.0) {
        let end = mix(sa, sb, min(entry, 1.0));
        light += through * uniforms.starGlow.rgb * (line_glow(sa, end, radius * 1.25) + line_glow(sa, end, radius * 2.6) * 0.12);
      }
      if (entry <= 1.0) {
        let hit = mix(a, b, entry);
        let k = select(stretchFar, stretchNear, dot(hit, starAxis) < 0.0);
        let n = normalize(hit + starAxis * dot(hit, starAxis) * (1.0 / k - 1.0));
        let mu = clamp(dot(n, -back), 0.0, 1.0);
        // Granulation: bright convection cells parted by dark lanes where the noise crosses zero.
        let clock = uniforms.clock;
        let cells = smoothstep(0.02, 0.22, abs(noise(n * 6.0 + vec3<f32>(clock * 0.35, 0.0, 0.0))));
        let fine = smoothstep(0.02, 0.25, abs(noise(n * 14.0 - vec3<f32>(0.0, clock * 0.6, 0.0))));
        let granulation = (0.5 + 0.5 * cells) * (0.78 + 0.22 * fine);
        let limb = pow(mu, 0.55);
        let heat = (0.48 + 0.4 * limb) * (0.9 + 0.12 * granulation) + 0.08 * (k - 1.0);
        light += through * incandescent(heat) * uniforms.starGlow.w * (0.12 + 0.88 * limb) * granulation;
        through = 0.0;
        break;
      }
      if (near2 < 16.0) { light += through * corona(sa, sb, radius) * uniforms.starGlow.w * 0.5; }
    }

    if (jetOn) { light += through * jet_light(prev, pos); }

    if (prev.y * pos.y < 0.0) {
      let hit = mix(prev, pos, prev.y / (prev.y - pos.y));
      let d = disk(hit, back, crossings);
      crossings++;
      light += through * d.rgb;
      through *= 1.0 - d.a;
    }

    if (streamOn) {
      let sp = dot(prev, streamNormal);
      let sn = dot(pos, streamNormal);
      if (sp * sn < 0.0) {
        let s = stream_light(mix(prev, pos, sp / (sp - sn)), back);
        light += through * s.rgb;
        through *= 1.0 - s.a;
      }
    }

    let rn = length(pos);
    if (rn < 1.0 || through < 0.004) { break; }
    if (rn > 45.0 && dot(pos, vel) > 0.0) { escaped = true; break; }
  }
  var arriving = normalize(vel);
  if (escaped) {
    // Past everything there is to see, what bending is left on the way out is weak enough for its closed form: the
    // integral of the orbit equation along a straight line from here. Without it the sky would show seams.
    let along = dot(pos, arriving);
    let aside = pos - arriving * along;
    let miss = max(length(aside), 1e-4);
    let s = along / length(pos);
    arriving = normalize(arriving - aside / miss * (1.5 / miss) * (2.0 / 3.0 - s + s * s * s / 3.0));
  }
  let dx = dpdx(arriving);
  let dy = dpdy(arriving);
  if (escaped) { light += through * sky(arriving, dx, dy); }
  // At the swallow the ring flares far brighter than the disk around it.
  let flare = uniforms.accretion.x;
  let ring = exp(-ringSide * ringSide) * ringTurn * uniforms.ring * (1.0 + 7.0 * flare);
  light += through * incandescent(0.95 + 0.12 * min(flare, 3.0)) * ring;
  return vec4<f32>(light, 1.0);
}
`;
