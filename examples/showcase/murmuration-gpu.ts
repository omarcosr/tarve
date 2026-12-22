// The murmuration's GPU side, in the app's own WGSL. Each frame a compute pass flies every bird
// towards where the story wants it and rasterises it, as a tiny flapping silhouette, into a coverage
// buffer the size of the picture, and the hawk is drawn into it too; a full-screen surface lays the
// birds on the dusk landscape, which a pass paints once into a texture.
import { BIRDS, LOOP, RIM, SHEET, SHOULDER, SPAN, SPIN } from "./murmuration-shapes";

/** The camera's distance from the picture plane (z = 0), which is 16 x 9 world units at 16:9. */
const EYE = 20;
/** A bird's half wingspan, in world units. */
const HALF_SPAN = 0.037;
/** Coverage is summed per pixel in 16 bits at this many steps per bird-pixel. */
const STEPS = 64;

/** The story, in loop seconds: when each pour starts, how long the first bird to the last waits, how long one takes. */
const STORY = {
  toBird: 3.6, toBirdSpread: 1.3,
  toWord: 7.9, toWordSpread: 1.4,
  release: 11.9, releaseSpread: 1.1,
  move: 1.05,
};
/** The giant bird's lean and place. */
const BIRD_TILT = -0.16;
const BIRD_AT = [0.3, 0.45] as const;

const f = (value: number) => (Number.isInteger(value) ? `${value}.0` : `${value}`);

const common = `
const BIRDS: u32 = ${BIRDS}u;
const TAU: f32 = 6.2831853;
const W0: f32 = TAU / ${f(LOOP)};
const EYE: f32 = ${f(EYE)};

fn hash(n: u32) -> u32 {
  let s = n * 747796405u + 2891336453u;
  let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
  return (w >> 22u) ^ w;
}
`;

/** Zeroes the coverage buffer before the birds are drawn into it. */
export const clearInk = `
@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if id.x < arrayLength(&ink) { atomicStore(&ink[id.x], 0u); }
}`;

export const simulate = common + `
const RIM: f32 = ${f(RIM)};
const SHEET = vec2<f32>(${f(SHEET[0])}, ${f(SHEET[1])});
const SHOULDER: f32 = ${f(SHOULDER)};
const HALF_SPAN: f32 = ${f(HALF_SPAN)};
const STEPS: f32 = ${f(STEPS)};
/** Seconds flown, before the first frame, from where the story had each bird then. */
const LEAD_IN: f32 = 1.8;

fn random(i: u32, k: u32) -> f32 { return f32(hash(i * 16u + k) >> 8u) / 16777216.0; }

struct Bird {
  index: u32,
  theta: f32,
  radius: f32,
  stray: bool,
  bird: vec2<f32>,
  word: vec2<f32>,
  bird_order: f32,
  word_order: f32,
  depth: f32,
}

fn place(packed: u32) -> vec2<f32> {
  return (vec2<f32>(f32(packed & 0xffffu), f32(packed >> 16u)) / 65535.0 - 0.5) * ${f(SPAN)};
}

fn load(i: u32) -> Bird {
  var b: Bird;
  let home = birds[i * 4u];
  b.index = i;
  b.theta = f32(home & 0xffffu) / 65535.0 * TAU;
  b.radius = f32(home >> 16u) / 65535.0;
  b.stray = b.radius > RIM;
  b.bird = place(birds[i * 4u + 1u]);
  b.word = place(birds[i * 4u + 2u]);
  let orders = birds[i * 4u + 3u];
  b.bird_order = f32(orders & 0xffffu) / 65535.0;
  b.word_order = f32(orders >> 16u) / 65535.0;
  b.depth = (random(i, 0u) + random(i, 1u) + random(i, 2u) - 1.5) * 2.0;
  return b;
}

fn turn_x(p: vec3<f32>, a: f32) -> vec3<f32> { return vec3<f32>(p.x, p.y * cos(a) - p.z * sin(a), p.y * sin(a) + p.z * cos(a)); }
fn turn_y(p: vec3<f32>, a: f32) -> vec3<f32> { return vec3<f32>(p.x * cos(a) + p.z * sin(a), p.y, -p.x * sin(a) + p.z * cos(a)); }
fn turn_z(p: vec3<f32>, a: f32) -> vec3<f32> { return vec3<f32>(p.x * cos(a) - p.y * sin(a), p.x * sin(a) + p.y * cos(a), p.z); }

/** A slow wander of its own, so no two neighbours keep the same distance. Whole cycles per loop. */
fn wander(b: Bird, t: f32) -> vec3<f32> {
  let i = b.index;
  return 0.11 * vec3<f32>(
    sin(W0 * floor(3.0 + random(i, 3u) * 7.0) * t + random(i, 4u) * TAU),
    sin(W0 * floor(3.0 + random(i, 5u) * 7.0) * t + random(i, 6u) * TAU),
    sin(W0 * floor(3.0 + random(i, 7u) * 7.0) * t + random(i, 8u) * TAU));
}

/**
 * The wild flock: a thin sheet the birds circulate in, twisting about its length (broad and pale
 * where it faces the eye, a dark neck where it turns edge-on), bending, folding over itself and
 * rolling with waves of compression. Everything turns whole cycles per loop, so the flock at the
 * end is the flock at the start.
 */
fn wild(b: Bird, t: f32) -> vec3<f32> {
  let spin = b.theta + ${f(SPIN)} * W0 * t;
  let rim = 1.0 + 0.16 * sin(2.0 * spin + 3.0 * W0 * t + 1.0) + 0.1 * sin(3.0 * spin - 2.0 * W0 * t + 2.0);
  let r = b.radius * rim;
  var p = vec3<f32>(cos(spin) * r * SHEET.x, sin(spin) * r * SHEET.y, b.depth * 0.14);
  p.x += 0.22 * sin(1.2 * p.x - 8.0 * W0 * t);
  let twist = 0.85 * sin(0.42 * p.x + 2.0 * W0 * t + 0.5) + 0.55 * sin(0.23 * p.x - W0 * t + 2.0);
  p = turn_x(p, twist + 0.35);
  p.y += 0.85 * sin(0.36 * p.x - 2.0 * W0 * t + 1.0);
  p.z += 1.6 * sin(0.3 * p.x + 3.0 * W0 * t + 1.3);
  let fold = 0.5 + 0.5 * sin(W0 * t + 1.9);
  p.y += fold * 0.6 * sin(1.0 * p.y + 0.4 * p.x - 3.0 * W0 * t);
  p = turn_y(p, 0.4 * sin(2.0 * W0 * t + 2.0));
  p = turn_z(p, 0.25 * sin(W0 * t + 4.0));
  let centre = vec3<f32>(
    1.1 * sin(W0 * t + 0.3) + 0.4 * sin(2.0 * W0 * t + 1.1),
    0.95 + 0.4 * sin(2.0 * W0 * t + 2.0),
    -1.2 + 1.5 * sin(W0 * t + 2.5));
  return centre + p + wander(b, t);
}

/** A bird holding its place in a figure still flies: a small loop of its own, a wide one for a stray. */
fn hover(b: Bird, t: f32) -> vec3<f32> {
  let i = b.index;
  let a = W0 * floor(16.0 + random(i, 9u) * 16.0) * t + random(i, 10u) * TAU;
  let lean = random(i, 11u) * TAU;
  let across = vec3<f32>(cos(lean), 0.0, sin(lean));
  let up = vec3<f32>(-sin(lean) * 0.8, 0.6, cos(lean) * 0.8);
  let reach = select(0.045, 0.3, b.stray) * (0.6 + 0.8 * random(i, 12u));
  return reach * (across * cos(a) + up * sin(a));
}

/** The giant bird: its wings beat about its body, the tips swinging towards the eye. */
fn giant(b: Bird, t: f32) -> vec3<f32> {
  let beat = sin(13.0 * W0 * t - 0.6);
  var q = b.bird;
  var z = b.depth * 0.16;
  let out = abs(q.x) - SHOULDER;
  if out > 0.0 && !b.stray {
    let angle = beat * (0.2 + 0.055 * out);
    q.x = sign(q.x) * (SHOULDER + out * cos(angle));
    z += out * sin(angle) * 1.4;
    q.y += out * 0.2 * sin(angle);
  }
  q.y -= 0.14 * beat;
  let c = cos(${f(BIRD_TILT)});
  let s = sin(${f(BIRD_TILT)});
  q = vec2<f32>(q.x * c - q.y * s, q.x * s + q.y * c) + vec2<f32>(${f(BIRD_AT[0])}, ${f(BIRD_AT[1])});
  return vec3<f32>(q, z - 0.6);
}

/** The word, swaying a little in depth as if it were a banner the flock holds up. */
fn word(b: Bird, t: f32) -> vec3<f32> {
  let sway = 0.16 * sin(2.0 * W0 * t + 0.8);
  let q = b.word;
  return vec3<f32>(q.x * cos(sway), q.y + 0.08 * sin(3.0 * W0 * t + q.x * 0.5), -q.x * sin(sway) + b.depth * 0.1);
}

fn ease(x: f32) -> f32 {
  let c = clamp(x, 0.0, 1.0);
  return c * c * c * (c * (c * 6.0 - 15.0) + 10.0);
}

/** From one place to another along a stream that bows out sideways and swoops towards the eye. */
fn swoop(b: Bird, start: vec3<f32>, end: vec3<f32>, m: f32) -> vec3<f32> {
  let d = end - start;
  let side = vec3<f32>(-d.y, d.x, 0.0) * (0.26 + 0.14 * (random(b.index, 13u) - 0.5));
  let near = vec3<f32>(0.0, 0.0, 1.6 + 1.6 * random(b.index, 14u));
  return mix(start, end, m) + (side + near) * sin(3.14159265 * m);
}

/** Where the story wants the bird at loop time t: wild, pouring into the bird, the word, wild again. */
fn goal(b: Bird, t: f32) -> vec3<f32> {
  let free = wild(b, t);
  let to_bird = ease((t - ${f(STORY.toBird)} - b.bird_order * ${f(STORY.toBirdSpread)}) / ${f(STORY.move)});
  let back = ease((t - ${f(STORY.release)} - b.word_order * ${f(STORY.releaseSpread)}) / ${f(STORY.move)});
  if to_bird <= 0.0 || back >= 1.0 { return free; }
  let to_word = ease((t - ${f(STORY.toWord)} - b.word_order * ${f(STORY.toWordSpread)}) / ${f(STORY.move)});
  let alive = hover(b, t);
  var p = swoop(b, free, giant(b, t) + alive, to_bird);
  if to_word > 0.0 { p = swoop(b, p, word(b, t) + alive, to_word); }
  if back > 0.0 { p = swoop(b, p, free, back); }
  return p;
}

struct Flight { p: vec3<f32>, v: vec3<f32> }

/** One step of h seconds towards the goal at s, as a spring that also matches the goal's speed. */
fn fly(b: Bird, f: Flight, s: f32, h: f32, scare: vec3<f32>) -> Flight {
  let here = goal(b, s);
  let lead = (here - goal(b, s - h)) / h;
  var next = f;
  next.v += (34.0 * (here + scare - f.p) + 9.5 * (lead - f.v)) * h;
  next.p += next.v * h;
  next.p.z = min(next.p.z, EYE - 5.0);
  return next;
}

/** Where a wave of banking runs through the flock (1 on its crest). */
fn crest(p: vec3<f32>, t: f32) -> f32 {
  return pow(max(sin(1.1 * p.x + 0.35 * p.y - 8.0 * W0 * t), 0.0), 2.0);
}

/** How much the bird is holding a figure rather than flying wild. */
fn held(b: Bird, t: f32) -> f32 {
  return ease((t - ${f(STORY.toBird)} - b.bird_order * ${f(STORY.toBirdSpread)}) / ${f(STORY.move)})
    * (1.0 - ease((t - ${f(STORY.release)} - b.word_order * ${f(STORY.releaseSpread)}) / ${f(STORY.move)}));
}

/** How a bird banks: a little of its own, more where a wave crest runs through, hard when the hawk is near. */
fn bank(b: Bird, p: vec3<f32>, t: f32, fear: vec3<f32>) -> f32 {
  return (random(b.index, 15u) - 0.5) * 0.7 + crest(p, t) * 1.25 * (1.0 - held(b, t)) + min(length(fear) * 1.2, 1.3);
}

fn to_pixel(q: vec3<f32>) -> vec2<f32> {
  let k = EYE / (EYE - q.z);
  return uniforms.view.xy * 0.5 + vec2<f32>(q.x, -q.y) * uniforms.view.z * k;
}

/** Signed distance to the line a-b, positive on the side c is. */
fn edge(a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> vec3<f32> {
  let e = b - a;
  var n = vec2<f32>(-e.y, e.x) / max(length(e), 1e-4);
  if dot(n, c - a) < 0.0 { n = -n; }
  return vec3<f32>(n, -dot(n, a));
}

struct Wing { e0: vec3<f32>, e1: vec3<f32>, e2: vec3<f32>, thin: f32 }

fn wing(a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> Wing {
  let area = abs((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x));
  let longest = max(length(b - a), max(length(c - b), length(a - c)));
  // A wing seen edge-on is a sliver narrower than a pixel: it covers that much of one.
  return Wing(edge(a, b, c), edge(b, c, a), edge(c, a, b), clamp(area / max(longest, 1e-4), 0.0, 1.0));
}

fn cover(w: Wing, p: vec2<f32>) -> f32 {
  let d = min(dot(w.e0.xy, p) + w.e0.z, min(dot(w.e1.xy, p) + w.e1.z, dot(w.e2.xy, p) + w.e2.z));
  return clamp(d + 0.5, 0.0, 1.0) * w.thin;
}

fn ink_at(x: i32, y: i32, coverage: f32, haze: f32) {
  let width = i32(uniforms.view.x);
  if x < 0 || y < 0 || x >= width || y >= i32(uniforms.view.y) || coverage <= 0.0 { return; }
  let amount = u32(coverage * STEPS + 0.5);
  if amount == 0u { return; }
  atomicAdd(&ink[u32(y * width + x)], amount | (u32(coverage * haze * STEPS + 0.5) << 16u));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if i >= BIRDS { return; }
  let b = load(i);
  let t = uniforms.clock.x;
  let dt = uniforms.clock.y;
  var flight = Flight(state[i * 3u].xyz, state[i * 3u + 1u].xyz);
  var roll = state[i * 3u + 1u].w;
  var fear = state[i * 3u + 2u].xyz;

  if state[i * 3u + 2u].w != uniforms.clock.z {
    // A new flight: start from where the story had the bird a moment ago and fly to now, so the
    // first frame is the last frame of the loop.
    let h = 1.0 / 60.0;
    var s = t - LEAD_IN;
    flight = Flight(goal(b, s), (goal(b, s) - goal(b, s - h)) / h);
    fear = vec3<f32>(0.0);
    for (var k = 0; k < i32(LEAD_IN * 60.0); k++) {
      s += h;
      flight = fly(b, flight, s, h, fear);
    }
    roll = bank(b, flight.p, t, fear);
  } else if dt > 0.0 {
    // The hawk: birds near it on the picture bank away and leave a hole that heals as their fear fades.
    let k = EYE / (EYE - flight.p.z);
    let away = flight.p.xy * k - uniforms.hawk.xy;
    let gap = length(away);
    let diving = uniforms.hawk.z;
    // Each bird has its own nerve: how near it lets the hawk come, how hard it breaks, which way it veers.
    let nerve = 0.7 + 0.6 * random(i, 22u);
    // The panic spreads unevenly: the hole bulges in some directions and pinches in others.
    let around = atan2(away.y, away.x);
    let lobes = 1.0 + 0.3 * sin(3.0 * around + t * 1.7) + 0.15 * sin(5.0 * around - t * 2.3);
    let reach = mix(1.35, 2.4, diving) * nerve * lobes;
    if gap < reach {
      let push = (1.0 - gap / reach) * (1.0 - gap / reach);
      let veer = (random(i, 23u) - 0.5) * 1.2;
      let straight = select(vec2<f32>(1.0, 0.0), away / gap, gap > 1e-4);
      let direction = vec2<f32>(straight.x * cos(veer) - straight.y * sin(veer), straight.x * sin(veer) + straight.y * cos(veer));
      let scatter = vec3<f32>(direction / k, (random(i, 16u) - 0.4) * 1.4 * diving);
      fear += scatter * push * mix(11.0, 24.0, diving) * (1.6 - nerve) * dt;
      flight.v += scatter * push * uniforms.hawk.w * 70.0 * dt;
    }
    fear *= exp(-dt * 1.4);
    let steps = clamp(u32(ceil(dt * 120.0)), 1u, 6u);
    let h = dt / f32(steps);
    for (var n = 1u; n <= steps; n++) {
      flight = fly(b, flight, t - dt + h * f32(n), h, fear);
    }
    roll = mix(bank(b, flight.p, t, fear), roll, exp(-dt * 9.0));
  }
  state[i * 3u] = vec4<f32>(flight.p, 0.0);
  state[i * 3u + 1u] = vec4<f32>(flight.v, roll);
  state[i * 3u + 2u] = vec4<f32>(fear, uniforms.clock.z);

  // The silhouette: a body and two swept wings, beating (and now and then gliding) about its heading.
  let p = flight.p;
  let speed = length(flight.v);
  let ahead = select(vec3<f32>(1.0, 0.0, 0.0), flight.v / speed, speed > 1e-4);
  var side = cross(ahead, vec3<f32>(0.0, 1.0, 0.0));
  side = select(vec3<f32>(0.0, 0.0, 1.0), normalize(side), length(side) > 1e-3);
  let lift = cross(side, ahead);
  let right = side * cos(roll) + lift * sin(roll);
  let up = cross(right, ahead);
  let glide = smoothstep(-0.2, 0.4, sin(W0 * floor(3.0 + random(i, 17u) * 5.0) * t + random(i, 18u) * TAU));
  let stroke = (0.15 + 0.85 * glide) * 0.9 * sin(W0 * floor(56.0 + random(i, 19u) * 40.0) * t + random(i, 20u) * TAU) + 0.12;
  // A wave crest shows more wing: a dark band through the wild flock. A figure is dense enough to be
  // solid, so there the wave shows the other way, birds turning their wings away: a pale shimmer.
  let figure = held(b, t);
  let wave = crest(p, t);
  let span = HALF_SPAN * (0.8 + 0.4 * random(i, 21u)) * (1.0 + 0.3 * wave * (1.0 - figure) - 0.55 * wave * figure);
  let sweep = -ahead * span * 0.4;
  let tip_r = to_pixel(p + (right * cos(stroke) + up * sin(stroke)) * span + sweep);
  let tip_l = to_pixel(p + (-right * cos(stroke) + up * sin(stroke)) * span + sweep);
  let root_f = to_pixel(p + ahead * span * 0.2);
  let root_b = to_pixel(p - ahead * span * 0.22);
  let head = to_pixel(p + ahead * span * 0.55);
  let tail = to_pixel(p - ahead * span * 0.62);
  let centre = to_pixel(p);
  let k = EYE / (EYE - p.z);
  let body = span * 0.12 * uniforms.view.z * k;
  let haze = clamp((1.0 - p.z) / 8.0, 0.0, 1.0);

  let low = min(min(min(tip_r, tip_l), min(head, tail)), min(root_f, root_b)) - vec2<f32>(body + 1.0);
  let high = max(max(max(tip_r, tip_l), max(head, tail)), max(root_f, root_b)) + vec2<f32>(body + 1.0);
  if high.x < 0.0 || high.y < 0.0 || low.x > uniforms.view.x || low.y > uniforms.view.y { return; }
  let r = wing(root_f, tip_r, root_b);
  let l = wing(root_f, tip_l, root_b);
  let extent = max(high.x - low.x, high.y - low.y) - 2.0 * (body + 1.0);
  if extent < 2.0 {
    // Too small to draw its shape: its area, spread over the four pixels around it.
    let area = 0.5 * (r.thin * length(tip_r - root_f) + l.thin * length(tip_l - root_f)) + 2.0 * body * length(head - tail);
    let amount = min(area, 1.0);
    let at = centre - 0.5;
    let cell = vec2<i32>(floor(at));
    let w = at - floor(at);
    ink_at(cell.x, cell.y, amount * (1.0 - w.x) * (1.0 - w.y), haze);
    ink_at(cell.x + 1, cell.y, amount * w.x * (1.0 - w.y), haze);
    ink_at(cell.x, cell.y + 1, amount * (1.0 - w.x) * w.y, haze);
    ink_at(cell.x + 1, cell.y + 1, amount * w.x * w.y, haze);
    return;
  }
  let first = vec2<i32>(max(floor(low), vec2<f32>(0.0)));
  let last = vec2<i32>(min(ceil(high), min(uniforms.view.xy - 1.0, floor(low) + 64.0)));
  let along = tail - head;
  let length2 = max(dot(along, along), 1e-4);
  let solid = clamp(body * 2.0, 0.0, 1.0);
  for (var y = first.y; y <= last.y; y++) {
    for (var x = first.x; x <= last.x; x++) {
      let c = vec2<f32>(f32(x) + 0.5, f32(y) + 0.5);
      let h = clamp(dot(c - head, along) / length2, 0.0, 1.0);
      let trunk = clamp(body + 0.5 - length(c - head - along * h), 0.0, 1.0) * solid;
      ink_at(x, y, max(trunk, max(cover(r, c), cover(l, c))), haze);
    }
  }
}`;

/**
 * The hawk, seen from below at the pointer: long broad wings, a fanned tail, heading the way the
 * pointer moves. It beats and glides, and folds its wings into a stoop while pressed. One thread
 * per pixel of a square tile around it (uniforms.tile pixels wide).
 */
export const drawHawk = `
/** A falcon's wing: broad at the wrist, swept back to a narrow point. */
fn wing_cover(q: vec2<f32>, reach: f32, aa: f32) -> f32 {
  let x = abs(q.x);
  let along = min(x / max(reach, 1e-3), 1.0);
  let front = 0.08 + 0.08 * sin(2.5 * along) - 0.2 * along * along;
  let back = -0.18 + 0.1 * along;
  return clamp(min(min(front - q.y, q.y - back), reach - x) / aa + 0.5, 0.0, 1.0);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let tile = i32(uniforms.tile);
  if i32(id.x) >= tile || i32(id.y) >= tile { return; }
  let centre = uniforms.at.xy;
  let pixel = vec2<i32>(floor(centre)) + vec2<i32>(id.xy) - vec2<i32>(tile / 2);
  let width = i32(uniforms.picture.x);
  if pixel.x < 0 || pixel.y < 0 || pixel.x >= width || pixel.y >= i32(uniforms.picture.y) { return; }
  let span = uniforms.pose.y;
  let ahead = vec2<f32>(cos(uniforms.pose.x), sin(uniforms.pose.x));
  let across = vec2<f32>(-ahead.y, ahead.x);
  let d = (vec2<f32>(pixel) + 0.5 - centre) / span;
  let q = vec2<f32>(dot(d, across), dot(d, ahead));
  let aa = 1.0 / span;
  let stoop = uniforms.pose.z;
  let t = uniforms.pose.w;
  let beat = sin(t * 9.0) * smoothstep(-0.3, 0.3, sin(t * 1.3));
  let reach = mix(0.86 + 0.14 * beat, 0.42, stoop);
  let wings = wing_cover(vec2<f32>(q.x, q.y + 0.04 * beat), reach, aa);
  let along = clamp(q.y, -0.3, 0.26);
  let body = clamp((0.065 - length(vec2<f32>(q.x, q.y - along))) / aa + 0.5, 0.0, 1.0);
  let fan = mix(0.05, 0.1 - 0.03 * stoop, clamp((-0.28 - q.y) / 0.32, 0.0, 1.0));
  let tail = clamp(min(fan - abs(q.x), min(-0.26 - q.y, q.y + 0.6)) / aa + 0.5, 0.0, 1.0);
  let head = clamp((0.06 - length(q - vec2<f32>(0.0, 0.3))) / aa + 0.5, 0.0, 1.0);
  let coverage = max(max(wings, body), max(tail, head));
  if coverage > 0.004 {
    atomicAdd(&ink[u32(pixel.y * width + pixel.x)], u32(coverage * ${f(STEPS * 2)} + 0.5));
  }
}`;

/** The full-screen surface's vertex stage: the plane's corners straight to the screen's. */
const coverScreen = `
fn cover_screen(vertex: Vertex) -> VertexOutput {
  var out: VertexOutput;
  let corner = vec2<f32>(vertex.position.x, vertex.position.z);
  out.position = vec4<f32>(corner, 0.5, 1.0);
  out.world_position = vec4<f32>(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5, 0.0, 1.0);
  out.world_normal = vec3<f32>(0.0, 0.0, 1.0);
  return out;
}
`;

/**
 * The landscape: a graded dusk sky with a low sun and thin lit stratus, faint layered hills and a
 * tree line on the horizon, a lagoon mirroring it all and a reed bed in front. It does not move, so
 * `paintSky` paints it once per picture size into a texture.
 */
const landscapeCode = `
const HORIZON: f32 = 0.79;
const SUN = vec2<f32>(0.42, 0.766);

fn hash2(p: vec2<f32>) -> f32 {
  let c = vec2<i32>(floor(p));
  return f32(hash((bitcast<u32>(c.x) * 1597334673u) ^ (bitcast<u32>(c.y) * 3812015801u)) >> 8u) / 16777216.0;
}
fn noise(p: vec2<f32>) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash2(i), hash2(i + vec2<f32>(1.0, 0.0)), u.x), mix(hash2(i + vec2<f32>(0.0, 1.0)), hash2(i + vec2<f32>(1.0, 1.0)), u.x), u.y);
}
fn fbm(p: vec2<f32>) -> f32 {
  var sum = 0.0;
  var amplitude = 0.5;
  var q = p;
  for (var i = 0; i < 5; i++) {
    sum += amplitude * noise(q);
    q = q * 2.03 + vec2<f32>(17.1, 9.3);
    amplitude *= 0.5;
  }
  return sum;
}

/** The sky and what stands on the horizon, at x (in picture heights from the centre) and y (0 top, 1 bottom). */
fn above(x: f32, y: f32) -> vec3<f32> {
  let h = clamp((HORIZON - y) / HORIZON, 0.0, 1.0);
  var c = mix(vec3<f32>(0.98, 0.74, 0.5), vec3<f32>(0.9, 0.6, 0.48), smoothstep(0.0, 0.1, h));
  c = mix(c, vec3<f32>(0.7, 0.49, 0.55), smoothstep(0.06, 0.3, h));
  c = mix(c, vec3<f32>(0.42, 0.38, 0.54), smoothstep(0.25, 0.56, h));
  c = mix(c, vec3<f32>(0.19, 0.21, 0.37), smoothstep(0.5, 0.8, h));
  c = mix(c, vec3<f32>(0.08, 0.095, 0.21), smoothstep(0.76, 1.0, h));

  let to_sun = vec2<f32>(x - SUN.x, (y - SUN.y) * 2.4);
  let r = length(to_sun);
  c += vec3<f32>(1.0, 0.55, 0.28) * 0.5 * exp(-r * 2.2) * (1.0 - 0.7 * h);
  c += vec3<f32>(1.0, 0.75, 0.48) * 0.55 * exp(-r * 9.0);
  let disc = length(vec2<f32>(x - SUN.x, y - SUN.y));
  c += vec3<f32>(1.0, 0.8, 0.55) * 0.6 * exp(-disc * 40.0);

  // Thin stratus, lit from below near the sun and slate-violet away from it.
  let warp = fbm(vec2<f32>(x * 0.7 + 4.0, y * 2.5));
  let streaks = fbm(vec2<f32>(x * 0.9 + warp * 0.8, y * 13.0 + warp * 1.5));
  let band = smoothstep(0.36, 0.48, y) * (1.0 - smoothstep(0.64, 0.74, y)) + 0.6 * smoothstep(0.12, 0.2, y) * (1.0 - smoothstep(0.26, 0.34, y));
  let cloud = smoothstep(0.48, 0.74, streaks) * band * 0.55;
  let warm = exp(-abs(x - SUN.x) * 1.3) * smoothstep(0.2, 0.72, y);
  let lit = mix(vec3<f32>(0.3, 0.25, 0.38), vec3<f32>(1.0, 0.66, 0.46), warm);
  c = mix(c, lit, cloud);

  // Faint layers on the horizon, paler the farther they are. The sun's disc sets behind them all.
  let far = clamp((y - (HORIZON - 0.006 - 0.055 * pow(peaks(x * 1.4 + 2.0), 1.8))) * 1100.0, 0.0, 1.0);
  let hills = clamp((y - (HORIZON - 0.003 - 0.032 * pow(peaks(x * 2.6 + 9.0), 2.0))) * 1100.0, 0.0, 1.0);
  let copse = smoothstep(0.42, 0.62, fbm(vec2<f32>(x * 2.2, 8.0)));
  let trees = clamp((y - (HORIZON - 0.002 - 0.006 * fbm(vec2<f32>(x * 4.0, 2.5)) - 0.022 * pow(fbm(vec2<f32>(x * 30.0, 4.5)), 2.0) * copse)) * 1100.0, 0.0, 1.0);
  c += vec3<f32>(1.0, 0.88, 0.66) * 1.5 * smoothstep(0.0172, 0.0152, disc) * (1.0 - max(far, max(hills, trees)));
  c = mix(c, c * vec3<f32>(0.84, 0.78, 0.86), far);
  c = mix(c, c * vec3<f32>(0.56, 0.47, 0.57), hills);
  c = mix(c, vec3<f32>(0.14, 0.1, 0.14), trees);
  return c;
}

/** A line of soft summits, 0 to 1. */
fn peaks(x: f32) -> f32 {
  var sum = 0.0;
  var amplitude = 0.62;
  var q = x;
  for (var i = 0; i < 3; i++) {
    sum += amplitude * (1.0 - abs(2.0 * noise(vec2<f32>(q, 0.37 + f32(i) * 5.0)) - 1.0));
    q *= 2.3;
    amplitude *= 0.38;
  }
  return sum;
}

/** The scene, the lagoon reflecting it below the horizon and a reed bed in front. */
fn landscape(x: f32, y: f32, pixel: f32) -> vec3<f32> {
  var c = above(x, y);
  if y > HORIZON {
    let depth = y - HORIZON;
    let ripple = noise(vec2<f32>(x * 5.0, y * 300.0)) - 0.5;
    var mirrored = above(x + ripple * 0.003, HORIZON - depth - ripple * (0.006 + depth * 0.35));
    let glitter = exp(-abs(x - SUN.x) * 7.0 / (0.2 + depth * 6.0)) * smoothstep(-0.05, 0.35, ripple);
    mirrored += vec3<f32>(1.0, 0.72, 0.44) * glitter * 0.6;
    c = mirrored * vec3<f32>(0.74, 0.69, 0.75);
  }
  let shore = 0.93 + 0.05 * fbm(vec2<f32>(x * 1.1 + 2.0, 11.0));
  var ground = clamp((y - shore) / pixel + 0.5, 0.0, 1.0);
  let cells = 220.0;
  let cell = floor(x * cells);
  let local = fract(x * cells) - 0.5;
  let clump = smoothstep(0.34, 0.56, fbm(vec2<f32>(x * 1.8, 3.0)));
  let tall = (0.01 + 0.11 * hash2(vec2<f32>(cell, 1.0)) * (0.4 + 0.6 * hash2(vec2<f32>(cell, 2.0)))) * clump;
  let rise = shore - y;
  let lean = (hash2(vec2<f32>(cell, 3.0)) - 0.5) * 0.5 * rise * cells + 0.08 * rise * cells;
  let blade = (0.07 - abs(local - lean)) / (pixel * cells) + 0.5;
  let reed = clamp(blade, 0.0, 1.0) * clamp((tall - rise) / pixel + 0.5, 0.0, 1.0) * step(0.0, rise);
  let plume = vec2<f32>((local - lean) / cells / 0.0035, (rise - tall + 0.008) / 0.011);
  let head = clamp((1.0 - length(plume)) * 4.0, 0.0, 1.0) * step(0.55, hash2(vec2<f32>(cell, 4.0))) * step(0.03, tall);
  ground = max(ground, max(reed, head));
  return mix(c, vec3<f32>(0.05, 0.04, 0.06), ground);
}

`;

/**
 * Paints the landscape into `sky` when the picture's size is not the one `stamp` holds. Thread 0
 * notes the size it painted (stamp 2-3); `sealSky`, the next pass, makes it the one painted
 * (stamp 0-1), so a frame that ran without this pass (still compiling) never seals an empty sky.
 */
export const paintSky = common + landscapeCode + `
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let size = vec2<u32>(uniforms.picture);
  if stamp[0] == size.x && stamp[1] == size.y { return; }
  if id.x >= size.x || id.y >= size.y { return; }
  let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
  let x = (uv.x - 0.5) * f32(size.x) / f32(size.y);
  textureStore(sky, id.xy, vec4<f32>(landscape(x, uv.y, 1.0 / f32(size.y)), 1.0));
  if id.x == 0u && id.y == 0u {
    stamp[2] = size.x;
    stamp[3] = size.y;
  }
}`;

export const sealSky = `
@compute @workgroup_size(1)
fn main() {
  if stamp[2] != 0u {
    stamp[0] = stamp[2];
    stamp[1] = stamp[3];
  }
}`;

/** The photograph: the birds laid on the landscape, near ones ink-dark and far ones paling into the haze; then a vignette and grain. */
export const paint = common + coverScreen + `
const INK = vec3<f32>(0.045, 0.037, 0.06);

fn fragment(in: VertexOutput) -> vec4<f32> {
  let uv = in.world_position.xy;
  let size = uniforms.picture;
  let pixel = vec2<u32>(min(uv * size, size - 1.0));
  var c = textureLoad(sky, vec2<i32>(pixel), 0).rgb;

  let packed = ink[pixel.y * u32(size.x) + pixel.x];
  let coverage = f32(packed & 0xffffu) / ${f(STEPS)};
  let haze = f32(packed >> 16u) / ${f(STEPS)} / max(coverage, 1e-3);
  let bird = mix(INK, c * vec3<f32>(0.62, 0.58, 0.66), haze * 0.85);
  c = mix(c, bird, 1.0 - exp(-coverage * 1.8));

  let off = (uv - 0.5) * vec2<f32>(1.0, 0.85);
  c *= 1.0 - 0.4 * pow(clamp(length(off) * 1.35, 0.0, 1.0), 2.4);
  let frame = u32(time() * 60.0);
  let grain = f32(hash(pixel.x + pixel.y * 7919u + frame * 104729u) >> 8u) / 16777216.0
    + f32(hash(pixel.y + pixel.x * 6143u + frame * 15485863u) >> 8u) / 16777216.0 - 1.0;
  c += grain * 0.024;
  return vec4<f32>(pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2)), 1.0);
}`;
