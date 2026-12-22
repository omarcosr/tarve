// The type and its WGSL. Letters are signed distance fields made of boxes, slanted strokes and
// half-planes, a heavy condensed grotesque with a cap height of 1, centred on the origin, y up.
// A distance in glyph units times the letter's pixels per unit is a distance in pixels, which
// gives each edge its one-pixel antialiasing however far the camera has zoomed in.

/** Index into the shader's glyph switch and full advance width, in cap heights. */
export const GLYPHS = {
  O: { id: 0, width: 0.68 },
  D: { id: 1, width: 0.66 },
  N: { id: 2, width: 0.6 },
  E: { id: 3, width: 0.46 },
  W: { id: 4, width: 0.9 },
  R: { id: 5, width: 0.58 },
  H: { id: 6, width: 0.6 },
  L: { id: 7, width: 0.44 },
  S: { id: 8, width: 0.56 },
  A: { id: 9, width: 0.72 },
  T: { id: 10, width: 0.52 },
} as const;
export type Letter = keyof typeof GLYPHS;

/** The counters a word can be entered through: their inner width and height, in cap heights. */
export const COUNTERS: Partial<Record<Letter, { width: number; height: number }>> = {
  O: { width: 0.28, height: 0.7 },
  D: { width: 0.26, height: 0.7 },
};

/**
 * The sentence, read by falling through it. Each word waits in the counter of the letter `target`
 * of the word before it, and the last one's leads back to the first: "…holds another / one word…".
 */
export const WORDS: readonly { text: readonly Letter[]; target: number; background: string; ink: string; tilt: number }[] = [
  { text: ["O", "N", "E"], target: 0, background: "#1d2bff", ink: "#ffd400", tilt: 0 },
  { text: ["W", "O", "R", "D"], target: 3, background: "#ff3d1f", ink: "#16112b", tilt: -0.035 },
  { text: ["H", "O", "L", "D", "S"], target: 1, background: "#f2ecdf", ink: "#ff2d87", tilt: 0.03 },
  { text: ["A", "N", "O", "T", "H", "E", "R"], target: 2, background: "#0d0c12", ink: "#c6ff3d", tilt: -0.02 },
];

/** Space between two letters, in cap heights. */
export const TRACKING = 0.05;
/** Nested words drawn at most: the parent of the word on screen, it, and three inside it. */
export const LEVELS = 5;
/** Letter slots per level: the longest word. */
export const SLOTS = Math.max(...WORDS.map(word => word.text.length));
/** vec4s before the letters: the view, the camera, the pointer's lens and the level count. */
export const HEADER = 8;
/** vec4s per letter: its inverse transform; its scale, flight speed and glyph; how high it has lifted and its half width. */
export const STRIDE = 3;
export const BUFFER_FLOATS = (HEADER + LEVELS * SLOTS * STRIDE) * 4;

const rgb = (hex: string) => {
  const value = Number.parseInt(hex.slice(1), 16);
  return `vec3<f32>(${[16, 8, 0].map(shift => (((value >> shift) & 255) / 255).toFixed(4)).join(", ")})`;
};
/** A WGSL function of a word's index; a switch, as a constant array indexed at run time is copied first. */
const perWord = (name: string, type: string, value: (word: (typeof WORDS)[number]) => string) => `
fn ${name}(word: u32) -> ${type} {
  switch word {
${WORDS.map((word, index) => `    case ${index}u: { return ${value(word)}; }`).join("\n")}
    default: { return ${value(WORDS[0]!)}; }
  }
}`;

export const shader = /* wgsl */ `
const SLOTS = ${SLOTS}u;
const HEADER = ${HEADER}u;
${perWord("word_length", "u32", word => `${word.text.length}u`)}
${perWord("background", "vec3<f32>", word => rgb(word.background))}
${perWord("ink", "vec3<f32>", word => rgb(word.ink))}

fn rbox(p: vec2<f32>, b: vec2<f32>, r: vec4<f32>) -> f32 {
  let side = select(r.zw, r.xy, p.x > 0.0);
  let k = select(side.y, side.x, p.y > 0.0);
  let q = abs(p) - b + k;
  return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - k;
}

fn rect(p: vec2<f32>, c: vec2<f32>, b: vec2<f32>) -> f32 {
  let q = abs(p - c) - b;
  return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0)));
}

/** A straight stroke of width th from a to b, its ends cut square. */
fn stroke(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, th: f32) -> f32 {
  let l = length(b - a);
  let d = (b - a) / l;
  let m = p - (a + b) * 0.5;
  let q = abs(vec2<f32>(d.x * m.x + d.y * m.y, -d.y * m.x + d.x * m.y)) - vec2<f32>(l, th) * 0.5;
  return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0);
}

/** Distance to the right of the line a→b: outside, for the edges of a counter-clockwise polygon. */
fn edge(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
  let e = normalize(b - a);
  let r = p - a;
  return r.x * e.y - r.y * e.x;
}

fn outer(id: u32, p: vec2<f32>) -> f32 {
  if id == 0u { return rbox(p, vec2<f32>(0.34, 0.5), vec4<f32>(0.26)); }
  return rbox(p, vec2<f32>(0.33, 0.5), vec4<f32>(0.26, 0.26, 0.0, 0.0));
}

fn counter(id: u32, p: vec2<f32>) -> f32 {
  if id == 0u { return rbox(p, vec2<f32>(0.14, 0.35), vec4<f32>(0.08)); }
  return rbox(p, vec2<f32>(0.13, 0.35), vec4<f32>(0.08, 0.08, 0.0, 0.0));
}

fn glyph(id: u32, p: vec2<f32>) -> f32 {
  switch id {
    case 0u, 1u: {
      return max(outer(id, p), -counter(id, p));
    }
    case 2u: {
      let stems = min(rect(p, vec2<f32>(-0.2, 0.0), vec2<f32>(0.1, 0.5)), rect(p, vec2<f32>(0.2, 0.0), vec2<f32>(0.1, 0.5)));
      return min(stems, max(stroke(p, vec2<f32>(-0.19, 0.62), vec2<f32>(0.19, -0.62), 0.21), abs(p.y) - 0.5));
    }
    case 3u: {
      let arms = min(rect(p, vec2<f32>(0.0, 0.425), vec2<f32>(0.23, 0.075)), rect(p, vec2<f32>(0.0, -0.425), vec2<f32>(0.23, 0.075)));
      return min(min(rect(p, vec2<f32>(-0.13, 0.0), vec2<f32>(0.1, 0.5)), arms), rect(p, vec2<f32>(-0.02, 0.0), vec2<f32>(0.21, 0.072)));
    }
    case 4u: {
      let sides = min(stroke(p, vec2<f32>(-0.383, 0.618), vec2<f32>(-0.142, -0.618), 0.19),
                      stroke(p, vec2<f32>(0.383, 0.618), vec2<f32>(0.142, -0.618), 0.19));
      let middle = max(min(stroke(p, vec2<f32>(0.04, 0.496), vec2<f32>(-0.205, -0.696), 0.16),
                           stroke(p, vec2<f32>(-0.04, 0.496), vec2<f32>(0.205, -0.696), 0.16)), p.y - 0.3);
      return max(min(sides, middle), max(abs(p.y) - 0.5, abs(p.x) - 0.45));
    }
    case 5u: {
      let bowl = max(rbox(p - vec2<f32>(0.0, 0.21), vec2<f32>(0.29, 0.29), vec4<f32>(0.2, 0.2, 0.0, 0.0)),
                     -rbox(p - vec2<f32>(0.0, 0.21), vec2<f32>(0.09, 0.14), vec4<f32>(0.06, 0.06, 0.0, 0.0)));
      let leg = max(stroke(p, vec2<f32>(-0.03, 0.0), vec2<f32>(0.24, -0.62), 0.21), max(max(p.y, -0.5 - p.y), p.x - 0.29));
      return min(min(rect(p, vec2<f32>(-0.19, 0.0), vec2<f32>(0.1, 0.5)), bowl), leg);
    }
    case 6u: {
      let stems = min(rect(p, vec2<f32>(-0.2, 0.0), vec2<f32>(0.1, 0.5)), rect(p, vec2<f32>(0.2, 0.0), vec2<f32>(0.1, 0.5)));
      return min(stems, rect(p, vec2<f32>(0.0, 0.0), vec2<f32>(0.2, 0.075)));
    }
    case 7u: {
      return min(rect(p, vec2<f32>(-0.12, 0.0), vec2<f32>(0.1, 0.5)), rect(p, vec2<f32>(0.0, -0.425), vec2<f32>(0.22, 0.075)));
    }
    case 8u: {
      // Two rings sharing the middle bar, each opened on one side.
      let y = 0.2125;
      let upper = max(rbox(p - vec2<f32>(0.0, y), vec2<f32>(0.28, 0.2875), vec4<f32>(0.2)),
                      -rbox(p - vec2<f32>(0.0, y), vec2<f32>(0.08, 0.1375), vec4<f32>(0.05)));
      let lower = max(rbox(p + vec2<f32>(0.0, y), vec2<f32>(0.28, 0.2875), vec4<f32>(0.2)),
                      -rbox(p + vec2<f32>(0.0, y), vec2<f32>(0.08, 0.1375), vec4<f32>(0.05)));
      return min(max(upper, min(p.x - 0.01, y - p.y)), max(lower, min(-p.x - 0.01, p.y + y)));
    }
    case 9u: {
      let body = max(max(edge(p, vec2<f32>(-0.36, -0.5), vec2<f32>(0.36, -0.5)), edge(p, vec2<f32>(0.36, -0.5), vec2<f32>(0.07, 0.5))),
                     max(edge(p, vec2<f32>(0.07, 0.5), vec2<f32>(-0.07, 0.5)), edge(p, vec2<f32>(-0.07, 0.5), vec2<f32>(-0.36, -0.5))));
      let inside = max(edge(p, vec2<f32>(-0.179, -0.6), vec2<f32>(0.179, -0.6)),
                       max(edge(p, vec2<f32>(0.179, -0.6), vec2<f32>(0.0, 0.017)), edge(p, vec2<f32>(0.0, 0.017), vec2<f32>(-0.179, -0.6))));
      return min(max(body, -inside), max(rect(p, vec2<f32>(0.0, -0.19), vec2<f32>(0.3, 0.065)), body));
    }
    case 10u: {
      return min(rect(p, vec2<f32>(0.0, 0.425), vec2<f32>(0.26, 0.075)), rect(p, vec2<f32>(0.0, 0.0), vec2<f32>(0.1, 0.5)));
    }
    default: {
      return 1.0;
    }
  }
}

fn cmul(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> { return vec2<f32>(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x); }
fn cexp(z: vec2<f32>) -> vec2<f32> { return exp(z.x) * vec2<f32>(cos(z.y), sin(z.y)); }
fn cover(px: f32) -> f32 { return clamp(0.5 - px, 0.0, 1.0); }

/** Where light falls from, on screen: letters lifted towards the camera cast their shadow away from it. */
const SHADOW = vec2<f32>(0.55, -0.83);

/**
 * One level's letters at q, \`ago\` seconds before now (motion blur): how much of the pixel the
 * letters flying off cover (x), the target letter (y), its counter (z, through which the next
 * level shows) and the flying letters' shadow (w).
 */
fn level(l: u32, word: u32, q: vec2<f32>, ago: f32, focus: vec2<f32>, dpr: f32) -> vec4<f32> {
  var flying = 0.0;
  var letter = 0.0;
  var hole = 0.0;
  var shade = 0.0;
  for (var i = 0u; i < word_length(word); i++) {
    let slot = HEADER + (l * SLOTS + i) * ${STRIDE}u;
    let place = letters[slot];
    let info = letters[slot + 1u];
    let extent = letters[slot + 2u];
    let lift = extent.x;
    var x = q;
    if info.y != 0.0 || info.z != 0.0 { x = focus + cmul(q - focus, cexp(-info.yz * ago)); }
    let g = cmul(place.xy, x) + place.zw;
    let px = info.x * dpr;
    let margin = 1.0 / px + lift * 0.3;
    if abs(g.x) > extent.y + margin || abs(g.y) > 0.5 + margin { continue; }
    let code = u32(info.w);
    let id = code >> 1u;
    if (code & 1u) == 1u {
      let inner = counter(id, g);
      hole = cover(inner * px);
      letter = cover(max(outer(id, g), -inner) * px);
    } else {
      flying = max(flying, cover(glyph(id, g) * px));
      if lift > 0.001 {
        let away = cmul(place.xy, SHADOW) * (info.x * lift * 0.12);
        let soft = lift * 0.06 + 0.5 / px;
        shade = max(shade, smoothstep(soft, -soft, glyph(id, g - away)) * min(lift * 1.5, 0.4));
      }
    }
  }
  return vec4<f32>(flying, letter, hole, shade);
}

/** The nested worlds at q, \`ago\` seconds before now. */
fn worlds(q: vec2<f32>, ago: f32, focus: vec2<f32>, dpr: f32, first: u32, count: u32) -> vec3<f32> {
  var color = vec3<f32>(0.0);
  var through = 1.0;
  for (var l = 0u; l < count; l++) {
    let word = (first + l) % ${WORDS.length}u;
    let hit = level(l, word, q, ago, focus, dpr);
    let beneath = (1.0 - hit.x) * (1.0 - hit.w);
    color += through * (ink(word) * (hit.x + beneath * hit.y) + background(word) * beneath * (1.0 - hit.y - hit.z));
    through *= beneath * hit.z;
    if through < 0.001 { return color; }
  }
  return color + through * background((first + count) % ${WORDS.length}u);
}

fn hash(p: vec2<f32>) -> f32 {
  return fract(sin(dot(p, vec2<f32>(12.9898, 78.233))) * 43758.5453);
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
  let view = letters[0];
  let camera = letters[1];
  let lens = letters[2];
  let drag = letters[3];
  let levels = letters[4];
  let dpr = view.z;
  let screen = vec2<f32>(in.position.x / dpr - view.x * 0.5, view.y * 0.5 - in.position.y / dpr);

  // The pointer bends the material: what was near it is pushed outwards and dragged along.
  let from_pointer = screen - lens.xy;
  let bend = exp(-dot(from_pointer, from_pointer) / (lens.w * lens.w));
  let p = screen - bend * (lens.z * from_pointer + drag.xy);

  let focus = camera.xy;
  let spin = camera.zw;
  let shutter = drag.z;
  let first = u32(drag.w);
  let count = u32(levels.x);
  let streak = (length(spin) + levels.y) * shutter * length(p - focus) * dpr;
  let samples = u32(clamp(ceil(streak / 3.5), 1.0, 10.0));
  var color = vec3<f32>(0.0);
  if samples == 1u {
    color = worlds(p, 0.0, focus, dpr, first, count);
  } else {
    let jitter = hash(in.position.xy);
    for (var j = 0u; j < samples; j++) {
      let ago = shutter * ((f32(j) + jitter) / f32(samples) - 0.5);
      color += worlds(focus + cmul(p - focus, cexp(-spin * ago)), ago, focus, dpr, first, count);
    }
    color /= f32(samples);
  }

  let corner = length(screen) / length(view.xy * 0.5);
  color *= 1.0 - 0.2 * smoothstep(0.45, 1.2, corner);
  color += (hash(in.position.xy + fract(view.w * 7.0) * 113.0) - 0.5) * 0.03;
  return vec4<f32>(to_linear(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}
`;
