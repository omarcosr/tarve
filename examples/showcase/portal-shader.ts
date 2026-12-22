// The portal card, its stage and the world inside it, drawn by one full-screen fragment shader. The
// card is intersected analytically in its own frame; where a ray meets its window it carries on
// into a ray-traced seascape, so the view through the glass shifts with the card like a real
// window, magnified so that a small tilt looks a long way round.

export const LOOP = 14;

/** Card units: the card is one unit tall. */
export const CARD = { halfWidth: 0.358, halfHeight: 0.5, radius: 0.034, halfThickness: 0.0055, border: 0.024 };
export const WINDOW = { x: 0, y: 0.07, halfWidth: 0.3, halfHeight: 0.315, radius: 0.016 };
/** How much wider the world looks through the window than the glass is, and how far it looks up. */
export const ZOOM = 2;
export const LIFT = 0.13;
export const CAMERA = [0, 0.6, 3] as const;
export const CAMERA_TARGET = [0, -0.07, 0] as const;
/** tan of half the vertical field of view: the card fills about 82% of the height. */
const FIELD = 0.2;
export const FLOOR_Y = -0.54;
/** World metres: the lamp of the lighthouse, and the eye behind the window by day. */
export const LAMP = [9, 21.8, -100] as const;
export const EYE_HEIGHT = 3;
/** How far the night sea rises towards the eye at the climax, in metres. */
export const RISE = 0.25;
/** The beam's slope: it dips enough to sweep across the eye. */
export const BEAM_DIP = -0.1;

/** vec4 slots of frame state ahead of the lettering table. */
export const STATE_SLOTS = 8;

/** The water's way down the night face: a rivulet's head runs RUN_SPEED t + RUN_PULL t² below the window's lip. */
const LIP = WINDOW.y - WINDOW.halfHeight;
const RUN_SPEED = 0.08;
const RUN_PULL = 0.16;
const DROP = LIP + CARD.halfHeight;
const ARRIVE = (-RUN_SPEED + Math.sqrt(RUN_SPEED ** 2 + 4 * RUN_PULL * DROP)) / (2 * RUN_PULL);

const f = (n: number) => (Number.isInteger(n) ? `${n}.0` : `${n}`);
const v2 = (x: number, y: number) => `vec2<f32>(${f(x)}, ${f(y)})`;
const v3 = (v: readonly number[]) => `vec3<f32>(${v.map(f).join(", ")})`;
const unit = (v: readonly number[]) => {
  const l = Math.hypot(...v);
  return v.map(c => +(c / l).toFixed(6));
};

export const shader = /* wgsl */ `
const TAU = 6.2831853;
const LOOP_SECONDS = ${f(LOOP)};
const CARD = ${v2(CARD.halfWidth, CARD.halfHeight)};
const CARD_RADIUS = ${f(CARD.radius)};
const CARD_HALF_THICKNESS = ${f(CARD.halfThickness)};
const BORDER = ${f(CARD.border)};
const WINDOW_CENTER = ${v2(WINDOW.x, WINDOW.y)};
const WINDOW_HALF = ${v2(WINDOW.halfWidth, WINDOW.halfHeight)};
const WINDOW_RADIUS = ${f(WINDOW.radius)};
const ZOOM = ${f(ZOOM)};
const LIFT = ${f(LIFT)};
const CAMERA = ${v3(CAMERA)};
const CAMERA_TARGET = ${v3(CAMERA_TARGET)};
const FLOOR_Y = ${f(FLOOR_Y)};
const LAMP = ${v3(LAMP)};
const EYE_HEIGHT = ${f(EYE_HEIGHT)};
const RISE = ${f(RISE)};
const WORLD_SCALE = 8.0;
const BEAM_DIP = ${f(BEAM_DIP)};
const LETTERS = ${STATE_SLOTS}u;

const SUN = ${v3(unit([-0.065, 0.03, -1]))};
const MOON = ${v3(unit([-0.07, 0.2, -1]))};
const KEY = ${v3(unit([-0.35, 0.85, 0.42]))};
/** A small light by the camera that only the water on the card catches. */
const FRONT = ${v3(unit([0.55, -0.15, 0.82]))};
const GALAXY = ${v3(unit([0.55, 0.35, 0.3]))};
const ROCK_A = vec3<f32>(LAMP.x, -1.0, LAMP.z);
const ROCK_A_SIZE = vec3<f32>(10.0, 6.0, 8.0);
const ROCK_B = vec3<f32>(LAMP.x - 7.5, -1.0, LAMP.z + 5.0);
const ROCK_B_SIZE = vec3<f32>(6.5, 3.2, 5.0);
const ROCK_C = vec3<f32>(LAMP.x + 7.5, -1.0, LAMP.z - 4.0);
const ROCK_C_SIZE = vec3<f32>(6.0, 3.8, 6.0);
const ROCK_D = vec3<f32>(LAMP.x - 13.0, -0.6, LAMP.z + 9.0);
const ROCK_D_SIZE = vec3<f32>(3.0, 1.7, 2.6);
const ROCK_E = vec3<f32>(LAMP.x + 12.5, -0.5, LAMP.z + 4.0);
const ROCK_E_SIZE = vec3<f32>(2.2, 1.3, 2.0);
const FIELD = ${f(FIELD)};
const BIO = vec3<f32>(0.1, 0.95, 0.7);
const BIO_DEEP = vec3<f32>(0.0, 0.14, 0.26);
const LIP = ${f(LIP)};
const RUN_SPEED = ${f(RUN_SPEED)};
const RUN_PULL = ${f(RUN_PULL)};
const ARRIVE = ${f(+ARRIVE.toFixed(4))};
const RIVULETS = 7;
const GRAVITY = 1.3;

fn sat(x: f32) -> f32 {
  return clamp(x, 0.0, 1.0);
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
  let h = sat(0.5 + 0.5 * (b - a) / k);
  return mix(b, a, h) - k * h * (1.0 - h);
}

/** The night sea's own light, from a deep blue-green glow at low levels to bright green-white at its sparks. */
fn bio(level: f32) -> vec3<f32> {
  return mix(BIO_DEEP, BIO, sat(level)) * level + vec3<f32>(0.5, 1.0, 0.9) * max(level - 1.0, 0.0);
}

fn hash21(p: vec2<f32>) -> f32 {
  var q = fract(p * vec2<f32>(123.34, 456.21));
  q += dot(q, q + 45.32);
  return fract(q.x * q.y);
}

fn noise(p: vec2<f32>) -> f32 {
  let i = floor(p);
  let u = fract(p);
  let s = u * u * (3.0 - 2.0 * u);
  let a = hash21(i);
  let b = hash21(i + vec2<f32>(1.0, 0.0));
  let c = hash21(i + vec2<f32>(0.0, 1.0));
  let d = hash21(i + vec2<f32>(1.0, 1.0));
  return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

fn fbm(p: vec2<f32>, octaves: i32) -> f32 {
  var sum = 0.0;
  var amplitude = 0.5;
  var q = p;
  for (var i = 0; i < octaves; i++) {
    sum += amplitude * noise(q);
    q = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * q + vec2<f32>(3.1, 1.7);
    amplitude *= 0.5;
  }
  return sum;
}

fn luminance(c: vec3<f32>) -> f32 {
  return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn round_rect(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
  let q = abs(p) - half + r;
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn round_rect_normal(p: vec2<f32>, half: vec2<f32>, r: f32) -> vec2<f32> {
  let q = abs(p) - half + r;
  var g = vec2<f32>(0.0, 1.0);
  if q.x > 0.0 && q.y > 0.0 {
    g = normalize(q);
  } else if q.x > q.y {
    g = vec2<f32>(1.0, 0.0);
  }
  return g * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
}

fn segment_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
  let pa = p - a;
  let ba = b - a;
  let h = sat(dot(pa, ba) / max(dot(ba, ba), 1e-10));
  return length(pa - ba * h);
}

/** Distance from a ray to a segment, and how far along the ray the closest point is. */
fn ray_segment(ro: vec3<f32>, rd: vec3<f32>, a: vec3<f32>, b: vec3<f32>) -> vec2<f32> {
  let ba = b - a;
  let oa = a - ro;
  let bb = dot(ba, ba);
  let rb = dot(rd, ba);
  let den = max(bb - rb * rb, 1e-9);
  let h = sat((dot(oa, rd) * rb - dot(oa, ba)) / den);
  let point = a + ba * h;
  let s = max(dot(point - ro, rd), 0.0);
  return vec2<f32>(length(ro + rd * s - point), s);
}

/** Distance from a ray to a half-line, the distance along the half-line, and along the ray. */
fn ray_beam(ro: vec3<f32>, rd: vec3<f32>, origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
  let w = ro - origin;
  let b = dot(rd, dir);
  let d = dot(rd, w);
  let e = dot(dir, w);
  let den = max(1.0 - b * b, 1e-6);
  var s = (b * e - d) / den;
  var u = (e - b * d) / den;
  if u < 0.0 {
    u = 0.0;
    s = -d;
  }
  s = max(s, 0.0);
  return vec3<f32>(length(ro + rd * s - origin - dir * u), u, s);
}

fn state(i: u32) -> vec4<f32> {
  return portal[i];
}

// ---------------------------------------------------------------- the world behind the glass

fn spill() -> f32 {
  return state(1u).w;
}

/** Fine sparks on a grid of cells, one at most a cell, each blinking; spread over the footprint so they never speckle. */
fn sparks(q: vec2<f32>, foot: f32, t: f32) -> f32 {
  let cell = floor(q);
  let h = hash21(cell);
  let off = vec2<f32>(hash21(cell + 3.1), hash21(cell + 7.7)) * 0.6 + 0.2;
  let size = max(0.12, foot);
  let e = length(fract(q) - off);
  let blink = 0.5 + 0.5 * sin(TAU * (t / LOOP_SECONDS) * (20.0 + floor(h * 20.0)) + h * 50.0);
  let fade = 1.0 - smoothstep(0.35, 0.7, foot);
  return step(0.55, h) * exp(-e * e / (size * size)) * 0.0144 / (size * size) * blink * blink * fade;
}

/** An integer hash of a lattice point: hash21's neighbours are correlated, which shows as straight creases in clouds. */
fn lattice_hash(p: vec2<f32>) -> f32 {
  var h = (bitcast<u32>(i32(p.x)) * 1597334673u) ^ (bitcast<u32>(i32(p.y)) * 3812015801u);
  h = (h ^ (h >> 16u)) * 0x7feb352du;
  h = (h ^ (h >> 15u)) * 0x846ca68bu;
  h = h ^ (h >> 16u);
  return f32(h) / 4294967295.0;
}

/** Gradient noise, 0 to 1. */
fn gradient_noise(p: vec2<f32>) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
  let ga = lattice_hash(i) * TAU;
  let gb = lattice_hash(i + vec2<f32>(1.0, 0.0)) * TAU;
  let gc = lattice_hash(i + vec2<f32>(0.0, 1.0)) * TAU;
  let gd = lattice_hash(i + vec2<f32>(1.0, 1.0)) * TAU;
  let a = dot(vec2<f32>(cos(ga), sin(ga)), f);
  let b = dot(vec2<f32>(cos(gb), sin(gb)), f - vec2<f32>(1.0, 0.0));
  let c = dot(vec2<f32>(cos(gc), sin(gc)), f - vec2<f32>(0.0, 1.0));
  let d = dot(vec2<f32>(cos(gd), sin(gd)), f - vec2<f32>(1.0, 1.0));
  return 0.5 + 0.9 * mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

/** fbm whose finer octaves settle to their mean where they are finer than the footprint. */
fn filtered_fbm(p: vec2<f32>, foot: f32, octaves: i32) -> f32 {
  var sum = 0.0;
  var amplitude = 0.5;
  var q = p;
  var scale = 1.0;
  for (var i = 0; i < octaves; i++) {
    sum += amplitude * mix(0.5, gradient_noise(q), 1.0 - smoothstep(0.3, 0.8, foot * scale));
    q = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * q + vec2<f32>(3.1, 1.7);
    amplitude *= 0.5;
    scale *= 2.0;
  }
  return sum;
}

/**
 * A layer of cloud 900 m up seen along d: (cover, thickness, light reaching it from the direction
 * light), the light found from how much cloud lies between the point and the sun or moon.
 */
fn cloud_layer(d: vec3<f32>, ro: vec3<f32>, light: vec3<f32>, pix: f32, detail: i32, seed: f32) -> vec3<f32> {
  if d.y < 0.004 {
    return vec3<f32>(0.0);
  }
  let t = state(0u).w;
  let drift = vec2<f32>(cos(TAU * t / LOOP_SECONDS), sin(TAU * t / LOOP_SECONDS)) * 0.08;
  // A dome rather than a plane, so clouds near the horizon flatten a little instead of into streaks.
  let lift = d.y + 0.3;
  let q = d.xz / lift * 2.2 + ro.xz / 1100.0 + drift + seed;
  let foot = pix * 2.2 * 1.6 / (lift * lift);
  let warp = vec2<f32>(gradient_noise(q * 0.6), gradient_noise(q * 0.6 + 5.2)) - 0.5;
  let p = q * 1.6 + warp * 1.4;
  let density = filtered_fbm(p, foot, detail);
  let ahead = filtered_fbm(p + normalize(light.xz) * 0.09, foot, min(detail, 3));
  let cover = smoothstep(0.43, 0.63, density) * smoothstep(0.004, 0.06, d.y);
  let thick = smoothstep(0.55, 0.8, density);
  let lit = exp(-max(ahead - 0.45, 0.0) * 7.0);
  return vec3<f32>(cover, thick, lit);
}

/** The sky along d. Below detail 3 (reflections, haze) it leaves out the discs and stars, which the sea draws as glitter. */
fn sky(d: vec3<f32>, ro: vec3<f32>, night: bool, pix: f32, detail: i32) -> vec3<f32> {
  let h = max(d.y, 0.0);
  let t = state(0u).w;
  let direct = detail >= 3;
  var c: vec3<f32>;
  if !night {
    let horizon = vec3<f32>(0.62, 0.17, 0.035);
    let middle = vec3<f32>(0.2, 0.065, 0.08);
    let zenith = vec3<f32>(0.025, 0.03, 0.1);
    c = mix(horizon, middle, smoothstep(0.0, 0.09, h));
    c = mix(c, zenith, smoothstep(0.05, 0.3, h));
    let sd = max(dot(d, SUN), 0.0);
    c += vec3<f32>(0.9, 0.3, 0.06) * pow(sd, 12.0) * 0.45 + vec3<f32>(1.6, 0.6, 0.15) * pow(sd, 120.0);
    if direct {
      c += vec3<f32>(5.0, 2.4, 0.7) * pow(sd, 1500.0);
      c += vec3<f32>(40.0, 26.0, 12.0) * smoothstep(0.99986 - pix * 0.02, 0.99986 + pix * 0.02, sd);
    }
    let cloud = cloud_layer(d, ro, SUN, pix, detail, 0.0);
    if cloud.x > 0.0 {
      let near_sun = pow(sd, 5.0);
      let low = 1.0 - smoothstep(0.02, 0.22, h);
      let body = mix(vec3<f32>(0.045, 0.03, 0.06), vec3<f32>(0.22, 0.075, 0.06), low);
      let edge = mix(vec3<f32>(0.85, 0.24, 0.24), vec3<f32>(3.0, 1.3, 0.38), near_sun) * (0.35 + 0.65 * low);
      let shade = body * (1.0 - 0.45 * cloud.y) + edge * cloud.z * (1.0 - 0.9 * cloud.y) * (0.3 + 1.7 * near_sun);
      c = mix(c, shade, cloud.x);
    }
  } else {
    c = mix(vec3<f32>(0.012, 0.03, 0.045), vec3<f32>(0.004, 0.006, 0.018), smoothstep(0.0, 0.35, h));
    let md = max(dot(d, MOON), 0.0);
    c += vec3<f32>(0.25, 0.32, 0.45) * (pow(md, 40.0) * 0.08 + pow(md, 900.0) * 0.5);
    // Stars on a grid of cells, one at most per cell, a little off its centre.
    if direct && d.y > 0.0 {
      let sp = vec2<f32>(atan2(d.x, -d.z), d.y) * 110.0;
      let cell = floor(sp);
      let r = hash21(cell);
      let off = vec2<f32>(hash21(cell + 3.1), hash21(cell + 7.7)) * 0.5 + 0.25;
      let across = dot(d, GALAXY) / 0.2;
      let band = exp(-across * across);
      let dist = length(sp - cell - off) / 110.0;
      let size = pix * 0.85;
      let twinkle = 0.75 + 0.25 * sin(TAU * (t / LOOP_SECONDS) * 13.0 + r * 40.0);
      let bright = select(0.0, pow(hash21(cell + 1.3), 8.0) * 6.0 + 0.12, r > 0.88 - band * 0.3);
      c += vec3<f32>(0.85, 0.9, 1.0) * bright * twinkle * exp(-dist * dist / (size * size)) * smoothstep(0.0, 0.06, d.y);
      let milk = band * fbm(vec2<f32>(dot(d, vec3<f32>(0.8, 0.0, 0.6)), d.y) * 9.0, detail);
      c += vec3<f32>(0.03, 0.035, 0.06) * smoothstep(0.35, 0.85, milk) * smoothstep(0.0, 0.2, d.y);
    }
    if direct {
      let disc = smoothstep(0.99989 - pix * 0.014, 0.99989 + pix * 0.014, md);
      let crater = 0.8 + 0.2 * noise((d.xy - MOON.xy) * 1400.0);
      c = mix(c, vec3<f32>(3.2, 3.3, 3.5) * crater, disc);
    }
    let cloud = cloud_layer(d, ro, MOON, pix, detail, 7.0);
    if cloud.x > 0.0 {
      let near_moon = pow(md, 120.0);
      let edge = vec3<f32>(0.2, 0.25, 0.36) * cloud.z * (1.0 - 0.9 * cloud.y) * (0.02 + 3.0 * near_moon);
      c = mix(c, vec3<f32>(0.004, 0.007, 0.016) * (1.0 - 0.5 * cloud.y) + edge, cloud.x * 0.92);
    }
  }
  return c;
}

/**
 * A sharp-crested wave: (height, ∂h/∂x, ∂h/∂z) faded out where it is finer than the footprint,
 * and the variance of the slopes it no longer resolves, which widens the sun's and moon's glitter.
 */
fn wave(p: vec2<f32>, t: f32, angle: f32, wavelength: f32, amplitude: f32, cycles: f32, foot: f32) -> vec4<f32> {
  let dir = vec2<f32>(cos(angle), sin(angle));
  let k = TAU / wavelength;
  let x = dot(p, dir) * k - TAU * cycles * t / LOOP_SECONDS + angle * 7.0;
  let fade = 1.0 - smoothstep(0.5, 2.2, foot * k);
  let e = exp(sin(x) - 1.0) * amplitude;
  let slope = amplitude * k;
  return vec4<f32>(vec3<f32>(e, e * cos(x) * k * dir) * fade, slope * slope * 0.1 * (1.0 - fade));
}

fn sea(p: vec2<f32>, foot: f32, swell: f32) -> vec4<f32> {
  let t = state(0u).w;
  var w = wave(p, t, 1.35, 21.0, 0.9 * swell, 4.0, foot);
  w += wave(p, t, 1.9, 13.0, 0.55 * swell, 5.0, foot);
  w += wave(p, t, 1.1, 7.5, 0.32 * swell, 7.0, foot);
  w += wave(p, t, 2.3, 4.2, 0.18, 9.0, foot);
  w += wave(p, t, 0.7, 2.3, 0.1, 12.0, foot);
  w += wave(p, t, 1.6, 1.3, 0.05, 16.0, foot);
  w += wave(p, t, 2.8, 0.75, 0.03, 21.0, foot);
  return w;
}

struct Thing {
  t: f32,
  n: vec3<f32>,
  id: i32,
}

fn ellipsoid(ro: vec3<f32>, rd: vec3<f32>, c: vec3<f32>, r: vec3<f32>, id: i32, best: Thing) -> Thing {
  let oc = (ro - c) / r;
  let dd = rd / r;
  let a = dot(dd, dd);
  let b = dot(oc, dd);
  let h = b * b - a * (dot(oc, oc) - 1.0);
  if h < 0.0 {
    return best;
  }
  let t = (-b - sqrt(h)) / a;
  if t < 0.0 || t > best.t || ro.y + rd.y * t < -0.5 {
    return best;
  }
  return Thing(t, normalize((ro + rd * t - c) / (r * r)), id);
}

fn cylinder(ro: vec3<f32>, rd: vec3<f32>, c: vec2<f32>, r: f32, low: f32, high: f32, id: i32, best: Thing) -> Thing {
  let oc = ro.xz - c;
  let a = dot(rd.xz, rd.xz);
  let b = dot(oc, rd.xz);
  let h = b * b - a * (dot(oc, oc) - r * r);
  if h < 0.0 {
    return best;
  }
  let t = (-b - sqrt(h)) / a;
  let y = ro.y + rd.y * t;
  if t < 0.0 || t > best.t || y < low || y > high {
    return best;
  }
  let p = ro + rd * t;
  return Thing(t, vec3<f32>((p.x - c.x) / r, 0.0, (p.z - c.y) / r), id);
}

fn things(ro: vec3<f32>, rd: vec3<f32>) -> Thing {
  var best = Thing(1e9, vec3<f32>(0.0, 1.0, 0.0), 0);
  best = ellipsoid(ro, rd, ROCK_A, ROCK_A_SIZE, 1, best);
  best = ellipsoid(ro, rd, ROCK_B, ROCK_B_SIZE, 1, best);
  best = ellipsoid(ro, rd, ROCK_C, ROCK_C_SIZE, 1, best);
  best = ellipsoid(ro, rd, ROCK_D, ROCK_D_SIZE, 1, best);
  best = ellipsoid(ro, rd, ROCK_E, ROCK_E_SIZE, 1, best);
  let base = LAMP.xz;
  best = cylinder(ro, rd, base, 2.05, 3.5, 19.2, 2, best);
  best = cylinder(ro, rd, base, 2.6, 19.2, 19.9, 3, best);
  best = cylinder(ro, rd, base, 1.45, 19.9, 22.6, 4, best);
  best = cylinder(ro, rd, base, 1.65, 22.6, 23.0, 3, best);
  best = ellipsoid(ro, rd, vec3<f32>(base.x, 23.0, base.y), vec3<f32>(1.5, 1.3, 1.5), 5, best);
  return best;
}

/** The lighthouse's one beam, turning once every seven seconds. */
fn beam_direction() -> vec3<f32> {
  let angle = state(3u).w;
  return normalize(vec3<f32>(sin(angle), BEAM_DIP, cos(angle)));
}

fn shade_thing(hit: Thing, ro: vec3<f32>, rd: vec3<f32>, night: bool, foot: f32) -> vec3<f32> {
  let p = ro + rd * hit.t;
  var n = hit.n;
  var albedo = vec3<f32>(0.0);
  var glow = vec3<f32>(0.0);
  var gloss = 0.0;
  if hit.id == 1 {
    let bump = vec3<f32>(noise(p.yz * 0.7), noise(p.xz * 0.7 + 3.0), noise(p.xy * 0.7 + 5.0)) - 0.5;
    let fine = vec3<f32>(noise(p.yz * 2.6), noise(p.xz * 2.6 + 1.0), noise(p.xy * 2.6 + 2.0)) - 0.5;
    n = normalize(n + bump * 0.8 + fine * 0.35 * (1.0 - smoothstep(0.1, 0.4, foot)));
    let grain = fbm(p.xy * 0.4 + p.z * 0.2, 3);
    albedo = mix(vec3<f32>(0.07, 0.06, 0.055), vec3<f32>(0.21, 0.18, 0.15), grain);
    let wet = 1.0 - smoothstep(0.3, 2.2, p.y);
    albedo *= mix(1.0, 0.4, wet);
    gloss = wet * 0.5;
  } else if hit.id == 2 {
    let stripe = fract((p.y - 3.5) / 3.9);
    let fw = foot / 3.9 + 0.004;
    let band = 1.0 - smoothstep(0.25 - fw, 0.25 + fw, abs(stripe - 0.75));
    albedo = mix(vec3<f32>(0.86, 0.83, 0.77), vec3<f32>(0.62, 0.045, 0.035), band);
    let around = atan2(p.z - LAMP.z, p.x - LAMP.x);
    let pane = step(abs(fract(p.y / 5.0) - 0.5), 0.09) * step(abs(around - 1.9), 0.12);
    albedo = mix(albedo, vec3<f32>(0.02), pane);
    glow += select(vec3<f32>(0.0), vec3<f32>(1.6, 1.0, 0.45), night) * pane;
    gloss = 0.15;
  } else if hit.id == 3 || hit.id == 5 {
    albedo = select(vec3<f32>(0.06, 0.05, 0.05), vec3<f32>(0.25, 0.03, 0.025), hit.id == 5);
    gloss = 0.4;
  } else {
    albedo = vec3<f32>(0.0);
    let toward = pow(max(dot(beam_direction(), -rd), 0.0), 4.0);
    glow = select(vec3<f32>(3.0, 2.2, 1.2), vec3<f32>(9.0, 7.0, 4.0), night) * (0.6 + toward * 2.0);
  }
  // Both the sun and the moon are behind the lighthouse, a little to its left: a warm (or cold) rim on
  // that side, and the front lit only by the cool sky behind the viewer and the sea below.
  let ndv = max(dot(n, -rd), 0.0);
  let edge = pow(1.0 - ndv, 2.0) * sat(0.25 - n.x * 1.2);
  let mirror = max(dot(reflect(rd, n), select(SUN, MOON, night)), 0.0);
  var light: vec3<f32>;
  var sheen: vec3<f32>;
  if !night {
    let sun = max(dot(n, SUN), 0.0);
    let fill = vec3<f32>(0.1, 0.12, 0.22) * (0.55 + 0.45 * n.y) * (0.2 + 0.8 * sat(n.z * 0.8 - n.x * 0.3));
    let bounce = vec3<f32>(0.1, 0.04, 0.012) * sat(0.4 - n.y * 0.6);
    light = vec3<f32>(4.5, 1.9, 0.55) * sun + vec3<f32>(2.0, 0.85, 0.26) * edge + fill + bounce;
    sheen = vec3<f32>(1.8, 0.8, 0.25) * gloss * pow(mirror, 24.0);
  } else {
    let moon = max(dot(n, MOON), 0.0);
    let fill = vec3<f32>(0.006, 0.01, 0.02) * (0.55 + 0.45 * n.y);
    let sea_glow = bio(0.5) * (0.04 + 0.5 * spill()) * exp(-max(p.y, 0.0) * 0.45) * sat(0.5 - n.y * 0.5);
    let lamp = vec3<f32>(1.2, 0.9, 0.5) * exp(-max(LAMP.y - p.y, 0.0) * 0.6) * max(dot(n, normalize(LAMP - p)) + 0.6, 0.0);
    light = vec3<f32>(0.3, 0.37, 0.55) * moon + vec3<f32>(0.12, 0.15, 0.24) * edge + fill + sea_glow + lamp;
    sheen = vec3<f32>(0.4, 0.48, 0.65) * gloss * pow(mirror, 24.0);
  }
  return albedo * light + glow + sheen;
}

fn beam_glow(ro: vec3<f32>, rd: vec3<f32>, far: f32, night: bool) -> vec3<f32> {
  let dir = beam_direction();
  let b = ray_beam(ro, rd, LAMP, dir);
  let width = 0.4 + b.y * 0.045;
  let behind = select(0.0, 1.0, b.z < far);
  let along = exp(-b.y * 0.006);
  let shaft = exp(-pow(b.x / width, 2.0)) * along * behind;
  let to_eye = normalize(ro - LAMP);
  let flash = pow(max(dot(dir, to_eye), 0.0), 16.0);
  let q = 1.0 - max(dot(rd, -to_eye), 0.0);
  let lit = select(0.15, 0.5, night);
  let halo = flash * (6.0 * exp(-q * 30000.0) + 0.7 * exp(-q * 900.0) + 0.04 * exp(-q * 60.0)) + lit * (exp(-q * 6000.0) + 0.12 * exp(-q * 400.0));
  let strength = select(0.22, 1.0, night);
  return vec3<f32>(1.0, 0.86, 0.62) * (shaft * strength * select(0.5, 0.9, night) + halo * strength * 1.5);
}

fn birds(ro: vec3<f32>, rd: vec3<f32>, far: f32, pix: f32) -> f32 {
  let t = state(0u).w;
  var cover = 0.0;
  for (var i = 0; i < 6; i++) {
    let fi = f32(i);
    let turn = TAU * t / LOOP_SECONDS * select(2.0, -2.0, i % 3 == 0) + fi * 1.7;
    let radius = 5.0 + fi * 1.6;
    let p = vec3<f32>(5.5 + cos(turn) * radius, 8.0 + fi * 0.7 + sin(turn * 2.0 + fi) * 0.6, -46.0 + sin(turn) * radius * 0.7);
    let v = p - ro;
    let dist = length(v);
    let dir = v / dist;
    if dot(rd, dir) < 0.9995 || dist > far {
      continue;
    }
    let e1 = normalize(cross(dir, vec3<f32>(0.0, 1.0, 0.0)));
    let e2 = cross(e1, dir);
    let span = 0.75;
    let q = vec2<f32>(dot(rd, e1), dot(rd, e2)) * dist / span;
    let flap = sin(TAU * t * 30.0 / LOOP_SECONDS + fi * 2.3);
    let x = abs(q.x);
    let elbow = vec2<f32>(0.45, 0.18 + flap * 0.12);
    let tip = vec2<f32>(1.0, elbow.y - 0.08 + flap * 0.32);
    let d = min(segment_distance(vec2<f32>(x, q.y), vec2<f32>(0.0), elbow), segment_distance(vec2<f32>(x, q.y), elbow, tip));
    let thickness = mix(0.09, 0.03, sat(x));
    let size = pix * dist / span;
    cover = max(cover, sat(0.5 - (d - thickness) / size));
  }
  return cover;
}

/** How far xz lies outside the rocks where they meet the sea, in metres. */
fn ellipse_gap(xz: vec2<f32>, c: vec3<f32>, r: vec3<f32>) -> f32 {
  let k = sqrt(max(1.0 - (c.y / r.y) * (c.y / r.y), 0.0));
  let rr = r.xz * k;
  return (length((xz - c.xz) / rr) - 1.0) * min(rr.x, rr.y);
}

fn rock_gap(xz: vec2<f32>) -> f32 {
  var gap = ellipse_gap(xz, ROCK_A, ROCK_A_SIZE);
  gap = min(gap, ellipse_gap(xz, ROCK_B, ROCK_B_SIZE));
  gap = min(gap, ellipse_gap(xz, ROCK_C, ROCK_C_SIZE));
  gap = min(gap, ellipse_gap(xz, ROCK_D, ROCK_D_SIZE));
  return min(gap, ellipse_gap(xz, ROCK_E, ROCK_E_SIZE));
}

/** Foam where the swells break on the rocks, 0 to 1. */
fn surf(p: vec3<f32>, w: vec4<f32>, foot: f32) -> f32 {
  let gap = rock_gap(p.xz);
  if gap > 12.0 {
    return 0.0;
  }
  let t = state(0u).w;
  let wash = exp(-max(gap, 0.0) * 0.45);
  let lace = mix(0.44, fbm(p.xz * 0.9 + vec2<f32>(w.x * 1.5, t * 0.2), 3), 1.0 - smoothstep(0.3, 0.9, foot * 2.0));
  return smoothstep(0.45, 0.7, lace + wash * 0.55 + sat(w.x * 0.6) * 0.2 - 0.3) * wash;
}

fn foam_color(night: bool) -> vec3<f32> {
  if night {
    return vec3<f32>(0.02, 0.03, 0.045) + bio(0.3 + 0.8 * spill()) * 0.45;
  }
  return vec3<f32>(0.68, 0.43, 0.38);
}

fn shade_sea(p: vec3<f32>, rd: vec3<f32>, dist: f32, foot: f32, w: vec4<f32>, swell: f32, night: bool, pix: f32, foamy: f32) -> vec3<f32> {
  let n = normalize(vec3<f32>(-w.y, 1.0, -w.z));
  let cosine = max(dot(n, -rd), 0.0);
  let fresnel = 0.02 + 0.98 * pow(1.0 - cosine, 5.0);
  var r = reflect(rd, n);
  r.y = abs(r.y);
  let reflected = sky(r, p, night, pix * 4.0, 2);
  // The glitter of the sun or moon, as wide as the slopes too fine to draw.
  let rough = 0.0005 + w.w;
  let foam = surf(p, w, foot) * foamy;
  let t = state(0u).w;
  var color: vec3<f32>;
  if !night {
    let body = vec3<f32>(0.004, 0.011, 0.024) + vec3<f32>(0.07, 0.06, 0.03) * sat(w.x * 0.7) * pow(max(dot(rd, SUN), 0.0), 4.0);
    color = mix(body, reflected, fresnel);
    // The glitter gathers into a path under the sun.
    let path = pow(max(dot(normalize(rd.xz), normalize(SUN.xz)), 0.0), 60.0);
    let glitter = exp((dot(r, SUN) - 1.0) / rough) * 0.012 / rough;
    color += vec3<f32>(1.0, 0.5, 0.17) * glitter * fresnel * (0.25 + 0.75 * path);
  } else {
    let body = vec3<f32>(0.0008, 0.003, 0.007);
    color = mix(body, reflected, fresnel);
    let moonlit = rough + 0.0008;
    let road = exp((dot(r, MOON) - 1.0) / moonlit) * 0.004 / moonlit;
    color += vec3<f32>(0.5, 0.6, 0.8) * road * fresnel * pow(max(dot(normalize(rd.xz), normalize(MOON.xz)), 0.0), 200.0);
    // Dark swells, faintly lit from inside, whose crests glow where they break.
    let s = spill();
    let crest = smoothstep(1.0, 1.8, w.x / (0.6 + 0.4 * swell));
    let streak = mix(0.5, gradient_noise(p.xz * vec2<f32>(0.9, 2.2) + vec2<f32>(0.0, t * 0.25)), 1.0 - smoothstep(0.2, 0.6, foot * 2.2));
    let breaking = smoothstep(0.4, 0.85, mix(0.5, gradient_noise(p.xz * vec2<f32>(1.1, 1.7) + vec2<f32>(t * 0.1, 0.0)), 1.0 - smoothstep(0.2, 0.6, foot * 1.7)));
    let glow = crest * breaking * (0.25 + 0.75 * streak) * (0.3 + 0.6 * s) + sat(w.x * 0.5) * 0.05 * (0.3 + s);
    let sp = sparks(p.xz * 2.0, foot * 2.0, t) * crest;
    color += bio((glow + sp * 2.0) * exp(-dist * 0.012));
  }
  return mix(color, foam_color(night), foam);
}

/** The night sea seen from under its surface, when it has risen over the eye. */
fn underwater(ro: vec3<f32>, rd: vec3<f32>, depth: f32, swell: f32, pix: f32, spread: f32) -> vec3<f32> {
  let t = state(0u).w;
  var c = BIO_DEEP * (0.08 + 0.2 * sat(rd.y * 1.5 + 0.6)) * exp(-depth * 0.4);
  // The surface from below: its crests glowing, the sky through the window straight up.
  if rd.y > 0.02 {
    let dist = depth / rd.y;
    let w = sea(ro.xz + rd.xz * dist, dist * pix + spread, swell);
    let n = normalize(vec3<f32>(-w.y, 1.0, -w.z));
    let crest = smoothstep(0.5, 1.4, w.x / (0.6 + 0.4 * swell));
    let through = smoothstep(0.6, 0.75, dot(rd, n));
    let surface = bio(0.3 + crest * 1.2) + vec3<f32>(0.02, 0.035, 0.05) * through;
    c = mix(c, surface, exp(-dist * 0.3));
  }
  // Sparks drifting up through the water at three distances.
  for (var i = 0; i < 3; i++) {
    let along = (0.6 + f32(i) * 0.9) / max(-rd.z, 0.2);
    let p = ro + rd * along;
    let scale = 7.0;
    let q = p.xy * scale + vec2<f32>(f32(i) * 3.7, -t * 0.35);
    c += bio(1.6) * sparks(q, (along * pix + spread) * scale, t + f32(i)) * 0.35 * exp(-along * 0.4);
  }
  // The underside of the surface right at the glass: a bright wavering line.
  c += bio(1.0) * exp(-depth * 12.0) * 0.6;
  return c * (0.35 + 0.65 * spill());
}

/** What the eye behind the glass sees: ro and rd in world metres, night or day; spread is how far ro moves a pixel. */
fn world(ro: vec3<f32>, rd: vec3<f32>, night: bool, pix: f32, spread: f32) -> vec3<f32> {
  let s = select(0.0, spill(), night);
  let swell = 1.0 + 0.7 * s;
  if s > 0.01 {
    let depth = sea(ro.xz, 0.05, swell).x - 1.0 - ro.y;
    if depth > 0.0 {
      return underwater(ro, rd, depth, swell, pix, spread);
    }
  }
  let time = state(0u).w;
  let hit = things(ro, rd);
  var far = hit.t;
  var color: vec3<f32>;
  var haze = vec3<f32>(0.0);
  var seaT = 1e9;
  if rd.y < 0.0 {
    seaT = -ro.y / rd.y;
  }
  if seaT < far || hit.id > 0 {
    haze = sky(normalize(vec3<f32>(rd.x, 0.0, rd.z)), ro, night, pix, 1);
  }
  let density = select(0.0012, 0.0016, night);
  if seaT < far {
    far = seaT;
    let p = ro + rd * seaT;
    // Between the footprint's width and its length along the view: grazing views filter more.
    let foot = seaT * pix / pow(max(-rd.y, 0.01), 0.75) + spread;
    color = shade_sea(p, rd, seaT, foot, sea(p.xz, foot, swell), swell, night, pix, 1.0);
    color = mix(color, haze, 1.0 - exp(-seaT * density));
  } else if hit.id > 0 {
    let p = ro + rd * hit.t;
    let foot = hit.t * pix + spread;
    color = shade_thing(hit, ro, rd, night, foot);
    if hit.id == 1 {
      // The swells climbing the rock and falling back, foam above them.
      let w = sea(p.xz, foot, swell);
      let line = w.x * 0.85 - 0.2 + 0.3 * noise(p.xz * 1.7 + vec2<f32>(0.0, time * 0.6));
      if p.y < line {
        color = shade_sea(vec3<f32>(p.x, line, p.z), rd, hit.t, foot, w, swell, night, pix, 0.3);
      } else {
        let spray = 1.0 - smoothstep(0.0, 0.5 + 0.7 * noise(p.xz * 2.3 + p.y), p.y - line);
        let tufts = smoothstep(0.3, 0.7, noise(vec2<f32>(p.x + p.z, p.y) * 2.5 + vec2<f32>(time * 0.8, 0.0)));
        color = mix(color, foam_color(night), spray * tufts * 0.9);
      }
    }
    color = mix(color, haze, 1.0 - exp(-hit.t * density * 0.5));
  } else {
    color = sky(rd, ro, night, pix, 4);
  }
  if !night {
    color = mix(color, vec3<f32>(0.04, 0.025, 0.03), birds(ro, rd, far, pix));
  }
  return color + beam_glow(ro, rd, far, night);
}

// ---------------------------------------------------------------- the card and its stage

fn spill_tint(night: bool) -> vec3<f32> {
  if night {
    return BIO * (0.02 + spill() * 0.08);
  }
  return vec3<f32>(1.0, 0.48, 0.16) * 0.16;
}

/** The studio around the card, seen in its foil and glass. */
fn studio(d: vec3<f32>, tint: vec3<f32>) -> vec3<f32> {
  var c = vec3<f32>(0.014, 0.014, 0.017) + vec3<f32>(0.035, 0.034, 0.04) * max(d.y, 0.0);
  c += vec3<f32>(0.3, 0.27, 0.23) * smoothstep(0.2, 1.0, d.z) * smoothstep(-0.4, 0.3, d.y);
  c += vec3<f32>(3.2, 3.0, 2.7) * smoothstep(0.93, 0.975, dot(d, KEY));
  let around = atan2(d.x, d.z);
  c += vec3<f32>(1.5, 1.55, 1.7) * smoothstep(0.07, 0.03, abs(around - 0.95)) * smoothstep(0.7, 0.45, abs(d.y - 0.1));
  c += vec3<f32>(0.7, 0.7, 0.8) * smoothstep(0.05, 0.02, abs(around + 1.2)) * smoothstep(0.6, 0.4, abs(d.y - 0.2));
  c += tint * 1.5 * smoothstep(0.0, -0.6, d.y);
  return c;
}

/** The lettering table: distance from uv to the nearest stroke of a face's lettering, in card units. */
fn lettering(uv: vec2<f32>, night: bool) -> f32 {
  let band = state(LETTERS + 1u);
  if uv.y > band.x && uv.y < band.y {
    return 1.0;
  }
  let header = state(LETTERS);
  let start = select(0u, u32(header.y), night);
  let end = select(u32(header.y), u32(header.x), night);
  var best = 1.0;
  for (var i = start; i < end; i++) {
    let box = state(LETTERS + 2u + 2u * i);
    if uv.x < box.x || uv.y < box.y || uv.x > box.z || uv.y > box.w {
      continue;
    }
    let info = state(LETTERS + 3u + 2u * i);
    let first = LETTERS + u32(info.x);
    let n = u32(info.y);
    for (var s = 0u; s < n; s++) {
      let segment = state(first + s);
      best = min(best, segment_distance(uv, segment.xy, segment.zw) - info.z);
    }
  }
  return best;
}

/** Polished metal lit to l: deep and saturated in shadow and middle tones, pale in its highlights. */
fn metal(l: f32, night: bool) -> vec3<f32> {
  let middle = select(vec3<f32>(1.0, 0.58, 0.17), vec3<f32>(0.62, 0.68, 0.8), night);
  let high = select(vec3<f32>(1.0, 0.9, 0.66), vec3<f32>(0.95, 0.97, 1.0), night);
  return l * mix(middle, high, sat((l - 0.5) * 0.6));
}

fn foil(uv: vec2<f32>, refl: vec3<f32>, cosine: f32, night: bool, tint: vec3<f32>, flash: f32) -> vec3<f32> {
  let seen = studio(refl, tint);
  let t = state(0u).w;
  // A band of light that runs over the foil as the card turns, and drifts slowly even at rest.
  let sweep = dot(uv, vec2<f32>(0.75, 0.66)) * 1.3 + dot(refl.xy, vec2<f32>(1.6, 1.1)) + 0.4 * sin(TAU * t / LOOP_SECONDS);
  let band = exp(-sweep * sweep / 0.012) * 2.4 + exp(-sweep * sweep / 0.15) * 0.35;
  let l = luminance(seen) * 1.3 + band + 0.03;
  var c = metal(l, night);
  // A thin-film sheen whose colour runs across the card with the angle it is seen at.
  let film = cosine * 1.8 + dot(uv, vec2<f32>(1.2, -0.8)) + 0.12 * sin(uv.y * 38.0 + uv.x * 21.0);
  let rainbow = 0.5 + 0.5 * cos(TAU * (film + vec3<f32>(0.0, 0.33, 0.67)));
  c += rainbow * max(luminance(seen) + band - 0.25, 0.0) * select(0.25, 0.9, night);
  c += rainbow * select(0.01, 0.08, night);
  let cell = floor(uv * 280.0);
  let jitter = vec3<f32>(hash21(cell + 7.1), hash21(cell + 3.7), hash21(cell + 1.9)) - 0.5;
  let flake = step(0.82, hash21(cell)) * max(luminance(studio(normalize(refl + jitter * 0.7), tint)) - 0.4, 0.0);
  c += (rainbow * 1.5 + 0.5) * flake * 0.9;
  c += metal(1.0, night) * flash * 0.6;
  return c;
}

fn hairline(d: f32, half: f32, foot: f32) -> f32 {
  return sat(0.5 - (abs(d) - half) / foot);
}

fn shade_face(uv: vec2<f32>, night: bool, rdF: vec3<f32>, rdS: vec3<f32>, nS: vec3<f32>, foot: f32, pixA: f32) -> vec3<f32> {
  let dOuter = round_rect(uv, CARD, CARD_RADIUS);
  let dWindow = round_rect(uv - WINDOW_CENTER, WINDOW_HALF, WINDOW_RADIUS);
  let refl = reflect(rdS, nS);
  let cosine = max(dot(-rdS, nS), 0.0);
  let fresnel = 0.04 + 0.96 * pow(1.0 - cosine, 5.0);
  let tint = spill_tint(night);
  let flash = state(6u).w;
  let seen = studio(refl, tint);
  let lacquer = select(vec3<f32>(0.012, 0.011, 0.012), vec3<f32>(0.006, 0.008, 0.016), night);
  var color = lacquer + seen * (0.02 + fresnel * 0.5);
  var mask = sat(0.5 + (dOuter + BORDER) / foot);
  mask = max(mask, hairline(dOuter + BORDER + 0.008, 0.0011, foot));
  mask = max(mask, hairline(dWindow - 0.0075, 0.0011, foot));
  mask = max(mask, hairline(length(vec2<f32>(max(abs(uv.x) - 0.1, 0.0), uv.y + 0.348)), 0.0007, foot));
  if dWindow > 0.0 {
    mask = max(mask, sat(0.5 - lettering(uv, night) / foot));
  }
  color = mix(color, foil(uv, refl, cosine, night, tint, flash), mask);

  let open = sat(0.5 - dWindow / foot);
  if open > 0.0 {
    let ro = vec3<f32>((uv - WINDOW_CENTER) * WORLD_SCALE, 0.0) + vec3<f32>(0.0, EYE_HEIGHT - select(0.0, RISE * spill(), night), 0.0);
    let rd = normalize(vec3<f32>(rdF.x * ZOOM, rdF.y * ZOOM - rdF.z * LIFT, rdF.z));
    var inside = world(ro, rd, night, pixA * ZOOM, foot * WORLD_SCALE);
    // The frame's depth: its inner edge shades the world just inside it.
    let inset = -dWindow;
    inside *= mix(0.25, 1.0, smoothstep(0.0, 0.03, inset)) * mix(0.85, 1.0, smoothstep(0.0, 0.08, inset));
    // The glass mirrors the studio softly: its strip lights would read as seams in the picture.
    let mirrored = vec3<f32>(0.02, 0.02, 0.025) + vec3<f32>(0.2, 0.19, 0.18) * smoothstep(-0.2, 0.9, refl.y) + tint * 0.5;
    let glass = inside * (1.0 - fresnel) + mirrored * fresnel + vec3<f32>(1.0, 0.95, 0.85) * pow(max(dot(refl, KEY), 0.0), 600.0) * 2.0;
    color = mix(color, glass, open);
  }
  return color;
}

/** Rivulet i on the night face: (x at the lip, x at the card's foot, seconds it waits, half width). */
fn rivulet_x(i: i32) -> f32 {
  let fi = f32(i);
  return ((fi + 0.5) / f32(RIVULETS) * 2.0 - 1.0) * (WINDOW_HALF.x - 0.04) + (hash21(vec2<f32>(fi, 4.1)) - 0.5) * 0.035;
}

fn rivulet(i: i32) -> vec4<f32> {
  let x = rivulet_x(i);
  var end = x;
  // Neighbours 1 and 2, and 4 and 5, run together on the way down.
  if i == 1 || i == 4 {
    end = 0.5 * (x + rivulet_x(i + 1));
  } else if i == 2 || i == 5 {
    end = 0.5 * (x + rivulet_x(i - 1));
  }
  let fi = f32(i);
  return vec4<f32>(x, end, 0.3 + 0.8 * hash21(vec2<f32>(fi, 8.3)), 0.0042 + 0.0035 * hash21(vec2<f32>(fi, 2.9)));
}

/** A drop's cycle at the card's foot, seconds since its rivulet arrived: (period, seconds into it, seconds it hangs). */
fn drop_cycle(i: i32, since: f32) -> vec3<f32> {
  let period = 0.75 + 0.45 * hash21(vec2<f32>(f32(i), 5.5));
  return vec3<f32>(period, since - floor(since / period) * period, period * 0.4);
}

/**
 * The water on the night face, in card units: (signed distance, glow). A sheet swells over the
 * window's lip and rivulets run from it with swollen heads, merging, and hang as beads at the foot.
 */
fn water(uv: vec2<f32>) -> vec2<f32> {
  let s = spill();
  let pour = state(2u).w;
  let t = state(0u).w;
  let fill = smoothstep(0.15, 0.6, s);
  let sag = (0.01 + 0.006 * sin(uv.x * 29.0 + t * 2.1) + 0.004 * sin(uv.x * 61.0 - t * 3.3)) * fill;
  let brim = (0.006 + 0.006 * sin(uv.x * 17.0 + t * 2.0)) * fill;
  var d = max(abs(uv.x) - WINDOW_HALF.x - 0.004, max(LIP - sag - uv.y, uv.y - LIP - brim));
  let along_lip = 1.0 - smoothstep(WINDOW_HALF.x - 0.02, WINDOW_HALF.x + 0.004, abs(uv.x));
  let lumps = 0.25 + 0.75 * noise(vec2<f32>(uv.x * 40.0, t * 1.3));
  var glow = exp(-pow((uv.y - LIP) / 0.008, 2.0)) * fill * along_lip * lumps * 0.4;
  let thin = smoothstep(0.05, 0.4, s);
  for (var i = 0; i < RIVULETS; i++) {
    let r = rivulet(i);
    let age = pour - r.z;
    if age <= 0.0 {
      continue;
    }
    // Once down it runs on past the card's foot, where drops() hangs its beads.
    let run = min(RUN_SPEED * age + RUN_PULL * age * age, LIP + CARD.y + 0.03);
    let head = LIP - run;
    let y = clamp(uv.y, head, LIP);
    let fi = f32(i);
    let x = mix(r.x, r.y, smoothstep(0.0, 1.0, (LIP - y) / 0.17)) + 0.006 * sin(y * 31.0 + fi * 2.3) + 0.0025 * sin(y * 83.0 + fi * 5.1);
    let arrived = age - ARRIVE;
    var swell = 0.7;
    if arrived > 0.0 {
      let cycle = drop_cycle(i, arrived);
      swell = 0.3 + 0.9 * sat(cycle.y / cycle.z);
    }
    let bulb = exp(-pow((y - head) / 0.014, 2.0));
    let width = r.w * thin * (0.8 + 0.3 * sin(y * 23.0 + fi * 4.0) + swell * bulb) * sat(age * 4.0);
    let q = vec2<f32>(uv.x - x, uv.y - y);
    d = smin(d, length(q) - width, 0.01);
    glow = max(glow, exp(-dot(q, q) / 0.0002) * select(1.0, 0.5, arrived > 0.0) * thin * bulb);
  }
  return vec2<f32>(d, glow);
}

fn water_depth(d: f32) -> f32 {
  return sqrt(max(-d, 0.0) * 0.008);
}

struct CardHit {
  t: f32,
  cover: f32,
  kind: i32,
  p: vec3<f32>,
}

/**
 * The card in its own frame: a slab, thin in z, cut by a rounded rectangle. kind 1: the day
 * face, 2: the night face, 3: the edge. A near miss still reports the closest point, partly
 * covered, so the outline is antialiased at any angle.
 */
fn card_hit(ro: vec3<f32>, rd: vec3<f32>, pixA: f32) -> CardHit {
  var hit = CardHit(1e9, 0.0, 0, vec3<f32>(0.0));
  let margin = vec3<f32>(CARD + 0.03, CARD_HALF_THICKNESS);
  let inv = 1.0 / select(rd, vec3<f32>(1e-7), abs(rd) < vec3<f32>(1e-7));
  let ta = (-margin - ro) * inv;
  let tb = (margin - ro) * inv;
  let t_near = min(ta, tb);
  let t_far = max(ta, tb);
  let enter = max(max(t_near.x, t_near.y), max(t_near.z, 0.0));
  let leave = min(min(t_far.x, t_far.y), t_far.z);
  if enter > leave {
    return hit;
  }
  let across = max(length(rd.xy), 1e-6);
  var t = enter;
  var closest = 1e9;
  var at = ro + rd * enter;
  for (var i = 0; i < 28; i++) {
    let p = ro + rd * t;
    let d = round_rect(p.xy, CARD, CARD_RADIUS);
    let pixels = d / (t * pixA);
    if pixels < closest {
      closest = pixels;
      at = p;
    }
    if d < 1e-5 {
      hit.t = t;
      hit.p = p;
      hit.cover = 1.0;
      if abs(abs(p.z) - CARD_HALF_THICKNESS) < 1e-4 && i == 0 {
        hit.kind = select(2, 1, p.z > 0.0);
        hit.cover = sat(0.5 - pixels);
      } else {
        hit.kind = 3;
      }
      return hit;
    }
    t += d / across;
    if t > leave {
      break;
    }
  }
  hit.cover = sat(0.5 - closest);
  if hit.cover > 0.0 {
    hit.t = dot(at - ro, rd);
    hit.kind = select(2, 1, rd.z < 0.0);
    hit.p = vec3<f32>(at.xy, select(-CARD_HALF_THICKNESS, CARD_HALF_THICKNESS, rd.z < 0.0));
  }
  return hit;
}

fn card_matrix() -> mat3x3<f32> {
  return mat3x3<f32>(state(1u).xyz, state(2u).xyz, state(3u).xyz);
}

fn shade_card(hit: CardHit, rdL: vec3<f32>, rdS: vec3<f32>, frame: mat3x3<f32>, pixA: f32) -> vec3<f32> {
  if hit.kind == 3 {
    let n2 = round_rect_normal(hit.p.xy, CARD, CARD_RADIUS);
    let nS = normalize(frame * vec3<f32>(n2, hit.p.z / CARD_HALF_THICKNESS * 0.7));
    let refl = reflect(rdS, nS);
    return metal(luminance(studio(refl, spill_tint(true) * 0.5)) * 1.3 + 0.03, false);
  }
  let night = hit.kind == 2;
  let side = select(1.0, -1.0, night);
  let uv = vec2<f32>(hit.p.x * side, hit.p.y);
  let rdF = vec3<f32>(rdL.x * side, rdL.y, rdL.z * side);
  let nS = normalize(frame * vec3<f32>(0.0, 0.0, side));
  let foot = hit.t * pixA / sqrt(max(abs(rdL.z), 0.04));
  if !night || spill() < 0.01 {
    return shade_face(uv, night, rdF, rdS, nS, foot, pixA);
  }
  let here = water(uv);
  let cover = sat(0.5 - here.x / foot) * sat(0.5 - round_rect(uv, CARD, CARD_RADIUS) / foot);
  if cover <= 0.0 {
    return shade_face(uv, night, rdF, rdS, nS, foot, pixA);
  }
  // The water's surface, from its depth: it bends the plate and the title seen through it.
  let e = 0.0015;
  let depth = water_depth(here.x);
  let slope = vec2<f32>(water_depth(water(uv + vec2<f32>(e, 0.0)).x) - depth, water_depth(water(uv + vec2<f32>(0.0, e)).x) - depth) / e;
  let under = shade_face(uv - slope * 0.007 * cover, night, rdF, rdS, nS, foot, pixA);
  let nW = normalize(frame * vec3<f32>(-slope.x * side, -slope.y, side));
  let refl = reflect(rdS, nW);
  let fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(-rdS, nW), 0.0), 5.0);
  let highlight = (vec3<f32>(1.0, 0.97, 0.9) * pow(max(dot(refl, KEY), 0.0), 200.0) * 4.0 + vec3<f32>(0.8, 0.9, 1.0) * pow(max(dot(refl, FRONT), 0.0), 60.0) * 1.2) * (0.4 + fresnel);
  let t = state(0u).w;
  let sp = sparks(vec2<f32>(uv.x, uv.y + t * 0.15) * 170.0, foot * 170.0, t);
  let level = (depth * 24.0 + here.y * 1.6 + sp * 1.5) * (0.4 + 0.6 * spill());
  let wet = under * exp(-depth * vec3<f32>(90.0, 30.0, 40.0)) * (1.0 - fresnel) + studio(refl, spill_tint(true) * 0.5) * fresnel + highlight + bio(level);
  return mix(under, wet, cover);
}

/** A rough likeness of the card for its reflection in the floor. */
fn card_glimpse(hit: CardHit) -> vec3<f32> {
  let night = hit.kind == 2;
  let gold = select(vec3<f32>(0.32, 0.17, 0.05), vec3<f32>(0.17, 0.18, 0.21), night);
  if hit.kind == 3 {
    return gold;
  }
  let uv = vec2<f32>(hit.p.x * select(1.0, -1.0, night), hit.p.y);
  if round_rect(uv - WINDOW_CENTER, WINDOW_HALF, WINDOW_RADIUS) < 0.0 {
    let v = (uv.y - WINDOW_CENTER.y) / WINDOW_HALF.y;
    if night {
      return mix(BIO * (0.04 + 0.5 * spill()), vec3<f32>(0.006, 0.01, 0.025), smoothstep(-0.6, 0.2, v));
    }
    let sun = vec3<f32>(0.5, 0.2, 0.05) * exp(-(uv.x + 0.04) * (uv.x + 0.04) * 60.0);
    return select(mix(vec3<f32>(1.3, 0.42, 0.1), vec3<f32>(0.12, 0.05, 0.1), smoothstep(-0.3, 0.8, v)), vec3<f32>(0.08, 0.04, 0.03) + sun, v < -0.35);
  }
  return select(vec3<f32>(0.01) + gold * 0.15, gold, round_rect(uv, CARD, CARD_RADIUS) + BORDER > 0.0);
}

fn stage(ro: vec3<f32>, rd: vec3<f32>, frame: mat3x3<f32>, center: vec3<f32>, pixA: f32) -> vec3<f32> {
  let toward = normalize(center - ro);
  let halo = exp(-(1.0 - dot(rd, toward)) * 14.0);
  let day_facing = sat(dot(frame[2], normalize(ro - center)) * 4.0 + 0.5);
  let tint = mix(spill_tint(true), spill_tint(false), day_facing);
  var c = vec3<f32>(0.002, 0.002, 0.0025) + vec3<f32>(0.004, 0.004, 0.005) * sat(rd.y * 2.0 + 0.6);
  c += (vec3<f32>(0.01, 0.0095, 0.011) + tint * 0.05) * halo;
  if rd.y < 0.0 {
    let t = (FLOOR_Y - ro.y) / rd.y;
    let p = ro + rd * t;
    let rel = p.xz - center.xz;
    let spot = exp(-dot(p.xz - vec2<f32>(0.0, 0.15), p.xz - vec2<f32>(0.0, 0.15)) * 1.8);
    var floor_color = vec3<f32>(0.0015) + vec3<f32>(0.022, 0.021, 0.02) * spot;
    // The card's soft shadow, as wide as it stands across the floor.
    let spread = vec2<f32>(abs(frame[0].x) * CARD.x + abs(frame[1].x) * CARD.y, abs(frame[0].z) * CARD.x + abs(frame[1].z) * CARD.y) + 0.05;
    let lift = center.y - CARD.y - FLOOR_Y;
    let blur = spread + 0.06 + lift * 0.5;
    floor_color *= 1.0 - 0.85 * exp(-dot(rel / blur, rel / blur) * 1.6);
    // World light spilling out of each face onto the floor in front of it.
    let n = frame[2];
    for (var k = 0; k < 2; k++) {
      let side = select(1.0, -1.0, k == 1);
      let source = center.xz + n.xz * side * 0.4;
      let q = p.xz - source;
      let facing = sat(dot(normalize(vec2<f32>(rel.x, rel.y) + 1e-5), n.xz * side) + 0.3);
      let shown = select(day_facing, 1.0 - day_facing, k == 1);
      floor_color += spill_tint(k == 1) * exp(-dot(q, q) * 5.0) * facing * (0.15 + 0.7 * shown);
    }
    // The pool the night sea leaves under the card: a mirror, with rings where the drops land.
    var normal = vec3<f32>(0.0, 1.0, 0.0);
    var wet = 0.0;
    let s = spill();
    if s > 0.01 {
      let pour = state(2u).w;
      let out = -n;
      var d = 1.0;
      var tilt = vec2<f32>(0.0);
      var impact = 0.0;
      for (var i = 0; i < RIVULETS; i++) {
        let r = rivulet(i);
        let since = pour - r.z - ARRIVE;
        if since < 0.0 {
          continue;
        }
        let edge = center + frame * vec3<f32>(-r.y, -CARD.y, -CARD_HALF_THICKNESS);
        let fall = sqrt(2.0 * max(edge.y - 0.006 - FLOOR_Y, 0.0) / GRAVITY);
        let cycle = drop_cycle(i, since);
        let first = cycle.z + fall;
        if since < first {
          continue;
        }
        let q = p.xz - edge.xz - out.xz * 0.03 * fall;
        let r0 = length(q);
        d = smin(d, r0 - 0.015 - 0.08 * sat((since - first) / 2.5), 0.06);
        var age = cycle.y - first;
        if age < 0.0 {
          age += cycle.x;
        }
        let front = r0 - 0.22 * age;
        let ring = exp(-front * front / 0.0004) * exp(-age * 2.5);
        tilt += q / max(r0, 1e-4) * cos(front * 90.0) * ring * 0.35;
        impact += exp(-r0 * r0 / 0.0002) * exp(-age * 10.0) + ring * 0.3;
      }
      let shrink = smoothstep(0.05, 0.4, s);
      wet = sat(0.5 - (d + 0.08 * (1.0 - shrink)) / (t * pixA * 1.5)) * shrink;
      normal = normalize(vec3<f32>(-tilt.x * wet, 1.0, -tilt.y * wet));
      floor_color = mix(floor_color, floor_color * 0.35 + bio(0.2 + impact * 1.5) * (0.2 + 0.5 * s), wet);
      // The water's rounded edge catches the light.
      floor_color += bio(0.4) * exp(-pow(d / 0.004, 2.0)) * wet * 0.5;
    }
    // The card mirrored in the lacquered floor, and sharper in the pool.
    let mirrored = reflect(rd, normal);
    let local = transpose(frame) * (p - center);
    let glimpse = card_hit(local, transpose(frame) * mirrored, pixA * 3.0);
    if glimpse.cover > 0.0 {
      let height = glimpse.t * mirrored.y;
      floor_color += card_glimpse(glimpse) * glimpse.cover * mix(0.16, 0.7, wet) * exp(-height * 3.0);
    }
    floor_color += studio(mirrored, tint) * wet * 0.08;
    let fade = 1.0 - smoothstep(4.0, 9.0, t);
    c = mix(c, floor_color, fade);
  }
  return c;
}

/** Drops swelling at the foot of each rivulet, stretching as they let go and falling to the floor. */
fn drops(ro: vec3<f32>, rd: vec3<f32>, frame: mat3x3<f32>, center: vec3<f32>, card: CardHit, pixA: f32) -> vec3<f32> {
  let s = spill();
  if s < 0.01 {
    return vec3<f32>(0.0);
  }
  let pour = state(2u).w;
  let out = -frame[2];
  let strength = smoothstep(0.1, 0.5, s);
  var c = vec3<f32>(0.0);
  for (var i = 0; i < RIVULETS; i++) {
    let r = rivulet(i);
    let since = pour - r.z - ARRIVE;
    if since < 0.0 {
      continue;
    }
    let cycle = drop_cycle(i, since);
    let edge = center + frame * vec3<f32>(-r.y, -CARD.y, -CARD_HALF_THICKNESS);
    var top = edge;
    var bottom: vec3<f32>;
    var radius: f32;
    if cycle.y < cycle.z {
      radius = 0.0035 + 0.0035 * cycle.y / cycle.z;
      bottom = edge - vec3<f32>(0.0, radius * 1.1, 0.0);
    } else {
      let f = cycle.y - cycle.z;
      bottom = edge + out * 0.03 * f - vec3<f32>(0.0, 0.5 * GRAVITY * f * f + 0.006, 0.0);
      if bottom.y < FLOOR_Y {
        continue;
      }
      if f > 0.05 {
        top = bottom + vec3<f32>(0.0, min(0.004 + GRAVITY * f * 0.02, 0.016), 0.0);
      }
      radius = 0.0062;
    }
    let b = ray_segment(ro, rd, top, bottom);
    // Round below, drawn out to a thin tail above.
    let up = sat((ro.y + rd.y * b.y - bottom.y) / max(top.y - bottom.y, 1e-4));
    let size = max(radius * (1.0 - 0.7 * up), b.y * pixA * 0.7);
    let x = b.x / size;
    if x > 1.5 {
      continue;
    }
    let body = sat(1.0 - x * x);
    let hidden = select(1.0, 1.0 - card.cover, b.y > card.t);
    c += (bio(0.35 + 0.4 * body) * sqrt(body) * 0.7 + vec3<f32>(0.9, 1.0, 1.0) * pow(body, 24.0) * 0.7) * (radius * radius) / (size * size) * hidden;
  }
  return c * strength;
}

/** The lighthouse's beam out of the window into the room. */
fn beam_out(ro: vec3<f32>, rd: vec3<f32>) -> vec3<f32> {
  let origin = state(5u);
  let dir = state(6u).xyz;
  let strength = state(4u).w;
  if strength < 0.005 {
    return vec3<f32>(0.0);
  }
  let b = ray_beam(ro, rd, origin.xyz, dir);
  let width = 0.012 + b.y * 0.075;
  // Seen end on, the shaft would cover the whole view in haze; the flash stands in for it then.
  let end_on = smoothstep(0.6, 0.95, dot(dir, normalize(ro - origin.xyz)));
  let shaft = exp(-pow(b.x / width, 2.0)) * exp(-b.y * 0.3) * smoothstep(0.0, 0.08, b.y) * (1.0 - end_on);
  let core = exp(-pow(b.x / 0.01, 2.0)) * exp(-b.y * 6.0);
  return vec3<f32>(1.0, 0.9, 0.7) * (shaft * 0.38 + core * 1.5) * strength;
}

fn aces(x: vec3<f32>) -> vec3<f32> {
  return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
  return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
  return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

/** The plane, whatever the camera, covers the whole scene. */
fn full_screen(corner: Vertex) -> VertexOutput {
  var out = standard_vertex(corner);
  out.position = vec4<f32>(out.uv.x * 2.0 - 1.0, 1.0 - out.uv.y * 2.0, 0.5, 1.0);
  return out;
}

fn fragment(in: VertexOutput) -> vec4<f32> {
  let screen = state(0u);
  let size = screen.xy * screen.z;
  let tan_half = FIELD * max(1.0, 0.95 * size.y / size.x);
  let pixA = 2.0 * tan_half / size.y;
  let s = vec2<f32>(in.position.x - size.x * 0.5, size.y * 0.5 - in.position.y) * pixA;
  let forward = normalize(CAMERA_TARGET - CAMERA);
  let right = normalize(cross(forward, vec3<f32>(0.0, 1.0, 0.0)));
  let up = cross(right, forward);
  let rd = normalize(forward + right * s.x + up * s.y);

  let frame = card_matrix();
  let center = state(4u).xyz;
  let back = transpose(frame);
  let roL = back * (CAMERA - center);
  let rdL = back * rd;
  let card = card_hit(roL, rdL, pixA);
  var color = stage(CAMERA, rd, frame, center, pixA);
  if card.cover > 0.0 {
    color = mix(color, shade_card(card, rdL, rd, frame, pixA), card.cover);
  }
  color += drops(CAMERA, rd, frame, center, card, pixA);
  color += beam_out(CAMERA, rd);
  color += vec3<f32>(1.0, 0.88, 0.7) * state(6u).w * 0.015;

  let radial = length(s) / tan_half;
  color *= 1.0 - 0.25 * smoothstep(0.6, 1.6, radial);
  var display = to_srgb(aces(color * 1.1));
  display += (hash21(in.position.xy + fract(screen.w * 7.0) * 113.0) - 0.5) / 255.0;
  return vec4<f32>(to_linear(clamp(display, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}
`;
