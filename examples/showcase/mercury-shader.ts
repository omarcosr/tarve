// The WGSL that draws Mercury: a studio set and, on it, the liquid as polished metal. The liquid is
// the smooth union of a few rounded boxes and capsules (the drops the springs move); its depth
// inside the outline gives it a height with a rounded meniscus, and that height a normal, which
// reflects a designed studio: an overhead softbox, two strip lights, a warm and a cool accent and a
// dark horizon. Where a drop carries content its flat top turns into a dark, calm screen.

/** Parts of the liquid the shader joins, ripples it runs over them, and vec4 rows of header. */
export const PARTS = 8;
export const RIPPLES = 4;
const HEADER = 4;
export const FIRST_RIPPLE = HEADER * 4;
export const FIRST_PART = (HEADER + RIPPLES) * 4;
export const BUFFER_FLOATS = (HEADER + RIPPLES + PARTS * 2) * 4;
/** Ripples run this fast, in design px per second, and die out after this many seconds. */
export const RIPPLE_SPEED = 380;
export const RIPPLE_LIFE = 2.5;

const f = (v: number) => (Number.isInteger(v) ? `${v}.0` : `${v}`);

export function liquidShader(blend: number, floor: number): string {
  return `
const PARTS: u32 = ${PARTS}u;
const RIPPLES: u32 = ${RIPPLES}u;
const FIRST_RIPPLE: u32 = ${HEADER}u;
const FIRST_PART: u32 = ${HEADER + RIPPLES}u;
const BLEND: f32 = ${f(blend)};
/** The floor line, in stage px of the 1280×720 frame. */
const FLOOR: f32 = ${f(floor)};

fn dot2(v: vec2<f32>) -> f32 { return dot(v, v); }

fn sd_box(p: vec2<f32>, half: vec2<f32>, radius: f32) -> f32 {
  let r = min(radius, min(half.x, half.y));
  let q = abs(p) - half + r;
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_capsule(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, radius: f32) -> f32 {
  let pa = p - a;
  let ba = b - a;
  let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-4), 0.0, 1.0);
  return length(pa - ba * h) - radius;
}

/**
 * Part i at p: its distance, the radius of its meniscus, how far it bridges to the others, and the
 * depth its screen starts at.
 */
fn part(i: u32, p: vec2<f32>) -> vec4<f32> {
  let a = liquid[FIRST_PART + i * 2u];
  let b = liquid[FIRST_PART + i * 2u + 1u];
  if (b.y <= 0.01) { return vec4<f32>(1e5, 1.0, 1.0, 1e5); }
  var d: f32;
  var reach: f32;
  var dome: f32;
  var inset: f32;
  if (b.w > 0.5) {
    d = sd_capsule(p, a.xy, a.zw, b.x);
    reach = b.x;
    dome = b.x;
    inset = 1e5;
  } else {
    let small = min(a.z, a.w);
    // A fading box rounds into a disc as it shrinks, so it never thins into a spike.
    d = sd_box(p - a.xy, mix(vec2<f32>(small), a.zw, b.y), b.x);
    reach = small;
    let rim = min(18.0, small * 0.32);
    // Short of the full half-width, so the top flattens before the outline's ridge and shows no crease.
    dome = mix(small * 0.9, rim, b.z);
    inset = mix(small + 14.0, rim * 0.85, b.z);
  }
  // A fading part shrinks into the surface it joins, and bridges less, so it pulls no cone after it.
  d += (1.0 - b.y) * (reach + BLEND) * 1.05;
  return vec4<f32>(d, dome, max(BLEND * b.y, 0.001), inset);
}

/** Polynomial smooth minimum: parts within k of each other bridge with a round neck. */
fn smin(a: f32, b: f32, k: f32) -> f32 {
  let h = max(k - abs(a - b), 0.0) / k;
  return min(a, b) - h * h * k * 0.25;
}

fn field(p: vec2<f32>) -> f32 {
  var d = 1e5;
  for (var i = 0u; i < PARTS; i++) {
    let q = part(i, p);
    d = smin(d, q.x, q.z);
  }
  return d;
}

struct Surface { d: f32, h: f32, screen: f32 }

/** The liquid at p: distance to its outline, height of its surface, and how much of it is screen. */
fn surface(p: vec2<f32>, now: f32) -> Surface {
  var parts: array<vec4<f32>, ${PARTS}>;
  var d = 1e5;
  var nearest = 1e5;
  for (var i = 0u; i < PARTS; i++) {
    let q = part(i, p);
    parts[i] = q;
    d = smin(d, q.x, q.z);
    nearest = min(nearest, q.x);
  }
  // The meniscus blends between parts by nearness, so a neck between two shapes stays smooth. A
  // screen is each part's own, so a drop joining a body does not eat into the body's screen.
  var weight = 0.0;
  var dome = 0.0;
  var screen = 0.0;
  for (var i = 0u; i < PARTS; i++) {
    let q = parts[i];
    let w = exp(-(q.x - nearest) / 14.0);
    weight += w;
    dome += w * q.y;
    // As face rises the inset moves out from the middle: the screen spreads like ink, it does not fade in.
    screen = max(screen, smoothstep(q.w, q.w + 4.0, -q.x));
  }
  dome = max(dome / weight, 1.0);
  let s = -d;
  let u = clamp(1.0 - s / dome, 0.0, 0.999);
  var h = dome * sqrt(1.0 - u * u);
  var wave = 0.0;
  for (var k = 0u; k < RIPPLES; k++) {
    let r = liquid[FIRST_RIPPLE + k];
    if (r.w <= 0.0 || r.z < 0.0 || r.z > ${f(RIPPLE_LIFE)}) { continue; }
    let dist = length(p - r.xy);
    let off = dist - r.z * ${f(RIPPLE_SPEED)};
    // It dies out with distance too, so it stays on the drop it started in rather than leaping gaps.
    wave += r.w * exp(-r.z * 1.6 - dist * dist / 52000.0) * exp(-off * off / 1100.0) * sin(off * 0.24);
  }
  h += wave * clamp(s / 8.0, 0.0, 1.0) * (1.0 - 0.85 * screen);
  return Surface(d, h, screen);
}

fn box_light(v: vec2<f32>, centre: vec2<f32>, size: vec2<f32>, soft: f32) -> f32 {
  let q = abs(v - centre) - size;
  let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
  return 1.0 - smoothstep(-soft, soft, d);
}

/** The studio the metal mirrors, seen along dir (y up, z toward the viewer). light: music, ring, voice, beat. */
fn studio(dir: vec3<f32>, light: vec4<f32>) -> vec3<f32> {
  let y = dir.y;
  // The lights and a pale studio wall are on the camera's side; behind the liquid is only the dim set.
  let front = smoothstep(-0.4, 0.05, dir.z);
  let horizon = -0.5;
  let wall = mix(vec3<f32>(0.22, 0.225, 0.25), vec3<f32>(0.55, 0.56, 0.6), smoothstep(horizon, 0.7, y));
  let dim = mix(vec3<f32>(0.02, 0.02, 0.03), vec3<f32>(0.06, 0.055, 0.075), smoothstep(-0.2, 0.6, y));
  var c = mix(dim, wall, front);
  // The floor: dark, warmer and lighter toward the horizon where the set's light lies on it.
  var ground = vec3<f32>(0.018, 0.017, 0.022) + vec3<f32>(0.2, 0.12, 0.07) * exp((y - horizon) * 9.0);
  // The floor mirrors the accents too: warm pooled on one side, cool on the other.
  ground += vec3<f32>(0.25, 0.09, 0.03) * exp(-pow((dir.x + 0.55) / 0.25, 2.0)) * exp((y - horizon) * 6.0) * (0.6 + light.x * light.w);
  ground += vec3<f32>(0.03, 0.09, 0.25) * exp(-pow((dir.x - 0.55) / 0.25, 2.0)) * exp((y - horizon) * 6.0) * (0.6 + light.y);
  c = mix(ground, c, smoothstep(horizon - 0.008, horizon + 0.008, y));
  c += vec3<f32>(1.0, 0.86, 0.72) * exp(-abs(y - horizon) * 140.0) * 1.6;
  let beat = 1.0 + 0.45 * light.x * light.w;
  c += vec3<f32>(5.0, 4.9, 4.7) * box_light(dir.xy, vec2<f32>(0.0, 0.64), vec2<f32>(0.46, 0.12), 0.02) * front * beat;
  c += vec3<f32>(2.8, 2.8, 3.0) * box_light(dir.xy, vec2<f32>(-0.88, 0.2), vec2<f32>(0.05, 0.42), 0.015) * front;
  c += vec3<f32>(2.8, 2.8, 3.0) * box_light(dir.xy, vec2<f32>(0.88, 0.2), vec2<f32>(0.05, 0.42), 0.015) * front;
  let warm = vec3<f32>(2.4, 0.95, 0.32) * (0.8 + 1.6 * light.x * light.w);
  let cool = vec3<f32>(0.3, 0.9, 2.6) * (0.8 + 2.2 * light.y);
  c += warm * exp(-dot2(dir.xy - vec2<f32>(-0.6, -0.04)) / 0.012) * front;
  c += cool * exp(-dot2(dir.xy - vec2<f32>(0.62, 0.04)) / 0.012) * front;
  c += vec3<f32>(0.3, 1.5, 1.6) * light.z * exp(-dot2(dir.xy - vec2<f32>(0.0, 0.3)) / 0.04) * front;
  return c;
}

fn turn(v: vec3<f32>, angle: f32) -> vec3<f32> {
  let c = cos(angle);
  let s = sin(angle);
  return vec3<f32>(c * v.x + s * v.z, v.y, -s * v.x + c * v.z);
}

/** The set: a deep graded cyclorama with a pool of light, curving into a dark glossy floor. */
fn backdrop(sp: vec2<f32>, light: vec4<f32>) -> vec3<f32> {
  let uv = (sp - vec2<f32>(640.0, 360.0)) / 360.0;
  let floor_y = (FLOOR - 360.0) / 360.0;
  let pool = vec3<f32>(0.05, 0.036, 0.04)
    + vec3<f32>(0.12, 0.05, 0.022) * light.x * (0.55 + 0.45 * light.w)
    + vec3<f32>(0.015, 0.06, 0.13) * light.y
    + vec3<f32>(0.008, 0.04, 0.055) * light.z;
  let depth = max(uv.y - floor_y, 0.0);
  // Above the floor line the wall; below it the glossy floor shows the wall mirrored, darker.
  let wall_y = uv.y - 2.0 * depth;
  var c = mix(vec3<f32>(0.002, 0.002, 0.004), vec3<f32>(0.016, 0.016, 0.026), smoothstep(-1.1, floor_y, wall_y));
  let e = (vec2<f32>(uv.x, wall_y) - vec2<f32>(0.0, 0.1)) / vec2<f32>(1.0, 0.72);
  c += pool * exp(-dot(e, e) * 1.8);
  // The spot's beam, faint in the air above the set.
  let spread = 0.2 + 0.45 * clamp((wall_y + 1.0) * 0.5, 0.0, 1.0);
  c += pool * 0.22 * (1.0 - smoothstep(0.0, 1.0, abs(uv.x) / spread)) * smoothstep(-1.0, 0.2, wall_y);
  let on_floor = smoothstep(0.0, 0.04, depth);
  c *= mix(1.0, 0.32 * exp(-depth * 2.5), on_floor);
  c += pool * 0.8 * exp(-pow(uv.x / 0.7, 2.0) - pow((depth - 0.08) / 0.07, 2.0)) * on_floor;
  // The warm and cool accents the metal mirrors, washing the far sides of the set.
  let accent = smoothstep(-0.9, 0.5, wall_y) * (1.0 - 0.6 * on_floor);
  c += vec3<f32>(0.07, 0.03, 0.012) * (0.7 + 0.8 * light.x * light.w) * exp(-pow((uv.x + 1.55) / 0.75, 2.0)) * accent;
  c += vec3<f32>(0.012, 0.03, 0.075) * (0.7 + 1.2 * light.y) * exp(-pow((uv.x - 1.55) / 0.75, 2.0)) * accent;
  // Where the cyclorama curves into the floor it catches a little more light.
  c += pool * 0.25 * exp(-pow((uv.y - floor_y) / 0.06, 2.0));
  c *= 1.0 - 0.6 * smoothstep(0.5, 1.8, length(uv * vec2<f32>(0.62, 0.9)));
  return c;
}

fn hash(p: vec2<f32>) -> f32 {
  return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
}

/** The plane, whatever the camera, covers the whole scene. */
fn full_screen(corner: Vertex) -> VertexOutput {
  var out = standard_vertex(corner);
  out.position = vec4<f32>(out.uv.x * 2.0 - 1.0, 1.0 - out.uv.y * 2.0, 0.5, 1.0);
  return out;
}

/** A soft shoulder for the highlights. */
fn shoulder(c: vec3<f32>) -> vec3<f32> {
  return select(c, 0.8 + 0.2 * (1.0 - exp(-(c - 0.8) / 0.2)), c > vec3<f32>(0.8));
}

/** The metal or the screen at p, where the surface is s0, lit by the studio. */
fn liquid_light(p: vec2<f32>, s0: Surface, now: f32, light: vec4<f32>, lean: f32, px: f32) -> vec3<f32> {
  let e = max(px, 0.5);
  let hx = surface(p + vec2<f32>(e, 0.0), now).h;
  let hy = surface(p + vec2<f32>(0.0, e), now).h;
  let n = normalize(vec3<f32>(-(hx - s0.h) / e, (hy - s0.h) / e, 1.0));
  let view = normalize(vec3<f32>(0.0, -0.3, -1.0));
  let r = turn(reflect(view, n), lean);
  let mirror = studio(r, light);
  let cosv = max(dot(n, -view), 0.0);
  let f0 = vec3<f32>(0.78, 0.79, 0.82);
  var metal = mirror * (f0 + (1.0 - f0) * pow(1.0 - cosv, 5.0));
  let key = normalize(vec3<f32>(0.3, 0.78, 0.55));
  metal += vec3<f32>(16.0) * pow(max(dot(r, key), 1e-4), 1600.0);
  // A thin film's colours, faint, where the edge turns away.
  let edge = 1.0 - n.z;
  let film = 0.5 + 0.5 * cos(6.2831 * (vec3<f32>(0.0, 0.33, 0.67) + edge * 1.8 + now * 0.07));
  metal *= mix(vec3<f32>(1.0), 0.55 + 0.9 * film, smoothstep(0.4, 0.9, edge) * 0.38);
  // The screen: black glass that mirrors the studio dimly, with a slow sheen across it.
  let sheen = exp(-pow((p.x * 0.35 + p.y - 260.0 - 40.0 * sin(now * 0.45)) / 70.0, 2.0));
  let screen = vec3<f32>(0.004, 0.0045, 0.007) + mirror * 0.028 + vec3<f32>(0.01, 0.011, 0.016) * sheen;
  return shoulder(mix(metal, screen, s0.screen));
}

fn fragment(in: VertexOutput) -> vec4<f32> {
  let map = liquid[0];
  let stage = liquid[1];
  let light = liquid[2];
  let look = liquid[3];
  if (map.z <= 0.0) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
  let now = stage.w;
  let logical = in.position.xy / map.w;
  // Design px of the liquid, and stage px of the 1280×720 frame for the set.
  let p = (logical - map.xy) / map.z;
  let sp = (logical - stage.xy * 0.5) / stage.z + vec2<f32>(640.0, 360.0);
  let px = 1.0 / (map.z * map.w);

  var back = backdrop(sp, light);
  let floor_depth = (sp.y - FLOOR) / 360.0;
  if (floor_depth > 0.0) {
    // The floor mirrors the liquid, faint and soft.
    let mirrored = vec2<f32>(sp.x, 2.0 * FLOOR - sp.y);
    let q = ((mirrored - vec2<f32>(640.0, 360.0)) * stage.z + stage.xy * 0.5 - map.xy) / map.z;
    let dm = field(q);
    back += vec3<f32>(0.3, 0.31, 0.35) * (1.0 - smoothstep(-6.0, 30.0, dm)) * exp(-floor_depth * 9.0) * 0.12;
  }
  let shadow_d = field(p - vec2<f32>(0.0, 18.0));
  back *= 1.0 - 0.6 * (1.0 - smoothstep(-8.0, 46.0, shadow_d));

  let s0 = surface(p, now);
  // Light the metal throws back onto the set around it: warm on its left, cool on its right.
  let side = clamp((p.x - 640.0) / 300.0, -1.0, 1.0);
  let bounce = exp(-max(s0.d, 0.0) / 24.0) * smoothstep(-2.0, 6.0, s0.d);
  back += mix(vec3<f32>(0.07, 0.04, 0.025), vec3<f32>(0.025, 0.045, 0.08), side * 0.5 + 0.5) * bounce;

  var color = shoulder(back);
  if (s0.d < 2.0 * px) {
    // The rounded edge squeezes the whole studio into a few pixels: four samples keep its lines unbroken.
    let behind = color;
    var offsets = array<vec2<f32>, 4>(vec2<f32>(-0.125, -0.375), vec2<f32>(0.375, -0.125), vec2<f32>(0.125, 0.375), vec2<f32>(-0.375, 0.125));
    color = vec3<f32>(0.0);
    for (var i = 0; i < 4; i++) {
      let q = p + offsets[i] * px;
      let s = surface(q, now);
      let cover = clamp(0.5 - s.d / px, 0.0, 1.0);
      color += 0.25 * mix(behind, liquid_light(q, s, now, light, look.z, px), cover);
    }
  }
  // A little grain against banding in the dark.
  color += (hash(in.position.xy + fract(now) * 17.0) - 0.5) * 0.0025;
  return vec4<f32>(max(color, vec3<f32>(0.0)), 1.0);
}
`;
}
