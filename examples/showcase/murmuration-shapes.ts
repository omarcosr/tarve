// The figures the flock writes, and where in them each bird goes. Worked out once, on the CPU, and
// handed to the GPU as four packed u32 per bird (see `flockData`).

export const BIRDS = 65_536;
/** Seconds before the story starts over. */
export const LOOP = 16;
/** Turns the wild flock circulates within its sheet per loop. */
export const SPIN = 2;
/** Half extents of the sheet the wild flock lives in, in world units, before it tilts and folds. */
export const SHEET = [6, 2] as const;
/** Birds on the sheet's rim, beyond this radius, stay strays: the loose birds around a figure. */
export const RIM = 0.95;
/** Picture-plane coordinates are packed in 16 bits over this span, centred on 0. */
export const SPAN = 32;
/** The loop time the pour into the bird begins: where a bird is on its sheet then decides its place in the figure. */
export const POUR = 4.4;
/** The giant bird's wings turn about its body from this distance off its axis. */
export const SHOULDER = 0.66;

type Inside = (x: number, y: number) => boolean;
type Point = readonly [number, number];

function seeded(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const polygon = (points: readonly Point[]): Inside => {
  const xs = Float64Array.from(points, point => point[0]);
  const ys = Float64Array.from(points, point => point[1]);
  return (x, y) => {
    let inside = false;
    for (let i = 0, j = xs.length - 1; i < xs.length; j = i++) {
      const yi = ys[i]!;
      const yj = ys[j]!;
      if (yi > y !== yj > y && x < ((xs[j]! - xs[i]!) * (y - yi)) / (yj - yi) + xs[i]!) inside = !inside;
    }
    return inside;
  };
};
const rect = (x0: number, y0: number, x1: number, y1: number): Inside => (x, y) => x >= x0 && x <= x1 && y >= y0 && y <= y1;
const union = (...parts: Inside[]): Inside => (x, y) => parts.some(part => part(x, y));
const moved = (part: Inside, dx: number, dy: number): Inside => (x, y) => part(x - dx, y - dy);

/** Cap height, stroke and the horizontal thickness of a slanted stroke, of the word's heavy geometric capitals. */
const CAP = 3;
const STROKE = 0.68;
const SLANT = 0.8;

const letters: Record<string, { width: number; inside: Inside }> = {
  T: { width: 2.3, inside: union(rect(0, CAP - STROKE, 2.3, CAP), rect(1.15 - STROKE / 2, 0, 1.15 + STROKE / 2, CAP)) },
  A: (() => {
    const w = 2.5;
    const apex = [w / 2 - SLANT / 2, w / 2 + SLANT / 2] as const;
    const hull = polygon([[0, 0], [w, 0], [apex[1], CAP], [apex[0], CAP]]);
    return {
      width: w,
      inside: union(
        polygon([[0, 0], [SLANT, 0], [apex[1], CAP], [apex[0], CAP]]),
        polygon([[w - SLANT, 0], [w, 0], [apex[1], CAP], [apex[0], CAP]]),
        (x, y) => y >= 0.85 && y <= 0.85 + STROKE * 0.85 && hull(x, y),
      ),
    };
  })(),
  R: (() => {
    const w = 2.3;
    const radius = CAP * 0.3;
    const cx = w - radius;
    const cy = CAP - radius;
    const bottom = cy - radius;
    const bowl: Inside = (x, y) => {
      const distance = Math.hypot(x - cx, y - cy);
      return x >= cx && distance <= radius && distance >= radius - STROKE;
    };
    return {
      width: w,
      inside: union(
        rect(0, 0, STROKE, CAP), rect(0, CAP - STROKE, cx, CAP), rect(0, bottom, cx, bottom + STROKE), bowl,
        polygon([[cx - 0.45, bottom + 0.1], [cx - 0.45 + SLANT, bottom + 0.1], [w, 0], [w - SLANT, 0]]),
      ),
    };
  })(),
  V: (() => {
    const w = 2.5;
    const foot = [w / 2 - SLANT / 2, w / 2 + SLANT / 2] as const;
    return {
      width: w,
      inside: union(
        polygon([[0, CAP], [SLANT, CAP], [foot[1], 0], [foot[0], 0]]),
        polygon([[w - SLANT, CAP], [w, CAP], [foot[1], 0], [foot[0], 0]]),
      ),
    };
  })(),
  E: {
    width: 2,
    inside: union(rect(0, 0, STROKE, CAP), rect(0, CAP - STROKE, 2, CAP), rect(0, CAP / 2 - STROKE / 2, 1.72, CAP / 2 + STROKE / 2), rect(0, 0, 2, STROKE)),
  },
};

interface Figure { inside: Inside; bounds: readonly [number, number, number, number] }

/** A word set in `letters`, centred on (0, `rise`). */
function word(text: string, gap: number, rise: number): Figure {
  const glyphs = [...text].map(char => letters[char]!);
  const width = glyphs.reduce((sum, glyph) => sum + glyph.width, 0) + gap * (glyphs.length - 1);
  let x = -width / 2;
  const parts: Inside[] = [];
  for (const glyph of glyphs) {
    parts.push(moved(glyph.inside, x, rise - CAP / 2));
    x += glyph.width + gap;
  }
  return { inside: union(...parts), bounds: [-width / 2, rise - CAP / 2, width / 2, rise + CAP / 2] };
}

/** Half a starling seen from below, wings spread, head up: from the bill's tip round the right side to the tail's centre. */
const STARLING: readonly Point[] = [
  [0, 2.66], [0.12, 2.52], [0.34, 2.44], [0.5, 2.22], [0.56, 1.9], [SHOULDER, 1.45],
  [1.4, 1.64], [2.5, 1.72], [3.6, 1.56], [4.8, 1.12], [5.8, 0.52], [6.6, -0.05],
  [5.6, -0.04], [4.6, -0.16], [3.5, -0.38], [2.4, -0.64], [1.3, -0.86], [SHOULDER, -1.02],
  [0.56, -1.5], [0.46, -1.92], [0.9, -2.75], [0.46, -2.58], [0, -2.66],
];

/** The giant bird in its own frame (the GPU tilts, places and flaps it). */
function giantBird(): Figure {
  const left = STARLING.slice(1, -1).map(([x, y]) => [-x, y] as const).reverse();
  return { inside: polygon([...STARLING, ...left]), bounds: [-6.6, -2.75, 6.6, 2.75] };
}

/** `count` points spread evenly inside `figure`. */
function fill(figure: Figure, count: number, random: () => number): Float64Array {
  const [x0, y0, x1, y1] = figure.bounds;
  const points = new Float64Array(count * 2);
  for (let found = 0; found < count;) {
    const x = x0 + (x1 - x0) * random();
    const y = y0 + (y1 - y0) * random();
    if (!figure.inside(x, y)) continue;
    points[found * 2] = x;
    points[found * 2 + 1] = y;
    found++;
  }
  return points;
}

/** `count` points just outside `figure`, near those of `core`, thinning with distance: the strays. */
function halo(figure: Figure, core: Float64Array, count: number, random: () => number): Float64Array {
  const points = new Float64Array(count * 2);
  const coreCount = core.length / 2;
  for (let found = 0; found < count;) {
    const from = Math.floor(random() * coreCount);
    const angle = random() * Math.PI * 2;
    const reach = 0.15 + 1.4 * random() ** 2;
    const x = core[from * 2]! + Math.cos(angle) * reach;
    const y = core[from * 2 + 1]! + Math.sin(angle) * reach;
    if (figure.inside(x, y)) continue;
    points[found * 2] = x;
    points[found * 2 + 1] = y;
    found++;
  }
  return points;
}

/**
 * Pairs two point sets of the same size so that neighbours stay neighbours: both are cut into
 * columns by x and each column is sorted by y. `result[i]` is the point of `to` for point i of `from`.
 */
function pair(from: Float64Array, to: Float64Array, columns: number): Int32Array {
  const arrange = (points: Float64Array) => {
    const count = points.length / 2;
    const xs = new Float64Array(count);
    for (let i = 0; i < count; i++) xs[i] = points[i * 2]!;
    const byX = sortedBy(xs);
    for (let column = 0; column < columns; column++) {
      const start = Math.floor((column * count) / columns);
      const slice = byX.slice(start, Math.floor(((column + 1) * count) / columns));
      const ys = new Float64Array(slice.length);
      for (let k = 0; k < slice.length; k++) ys[k] = points[slice[k]! * 2 + 1]!;
      const byY = sortedBy(ys);
      for (let k = 0; k < slice.length; k++) byX[start + k] = slice[byY[k]!]!;
    }
    return byX;
  };
  const a = arrange(from);
  const b = arrange(to);
  const result = new Int32Array(a.length);
  for (let i = 0; i < a.length; i++) result[a[i]!] = b[i]!;
  return result;
}

/**
 * The indices of `keys` in ascending order of key. Each key, scaled to 30 bits, and its index share
 * one float, so the native numeric sort does the work without a comparator.
 */
function sortedBy(keys: Float64Array): Int32Array {
  const slots = 2 ** 17;
  let low = Infinity;
  let high = -Infinity;
  for (const key of keys) {
    low = Math.min(low, key);
    high = Math.max(high, key);
  }
  const scale = (2 ** 30 - 1) / Math.max(high - low, 1e-9);
  const packed = new Float64Array(keys.length);
  for (let i = 0; i < keys.length; i++) packed[i] = Math.floor((keys[i]! - low) * scale) * slots + i;
  packed.sort();
  const order = new Int32Array(keys.length);
  for (let i = 0; i < keys.length; i++) order[i] = packed[i]! % slots;
  return order;
}

/** Each value's rank among `values`, from 0 to 1. */
function ranks(values: Float64Array): Float64Array {
  const result = new Float64Array(values.length);
  sortedBy(values).forEach((index, rank) => { result[index] = rank / Math.max(1, values.length - 1); });
  return result;
}

const unit16 = (value: number) => Math.round(Math.min(Math.max(value, 0), 1) * 65535);
const packPoint = (x: number, y: number) => (unit16(x / SPAN + 0.5) | (unit16(y / SPAN + 0.5) << 16)) >>> 0;

/** Where the word is: its centre's height in world units. */
export const WORD_RISE = 0.55;

/**
 * Four u32 per bird: its home on the sheet (angle, radius), its place in the giant bird and in the
 * word (x, y), and the order it pours into each figure (0 first, 1 last), 16 bits each.
 */
export function flockData(): Uint32Array {
  const random = seeded(1729);
  const theta = new Float64Array(BIRDS);
  const radius = new Float64Array(BIRDS);
  const core: number[] = [];
  const strays: number[] = [];
  for (let i = 0; i < BIRDS; i++) {
    theta[i] = random() * Math.PI * 2;
    radius[i] = Math.sqrt(random());
    (radius[i]! > RIM ? strays : core).push(i);
  }

  const bird = giantBird();
  const text = word("TARVE", 0.42, WORD_RISE);
  const turned = (Math.PI * 2 * SPIN * POUR) / LOOP;
  const homes = new Float64Array(core.length * 2);
  core.forEach((i, k) => {
    homes[k * 2] = Math.cos(theta[i]! + turned) * radius[i]! * SHEET[0];
    homes[k * 2 + 1] = Math.sin(theta[i]! + turned) * radius[i]! * SHEET[1];
  });

  const birdPoints = fill(bird, core.length, random);
  const toBird = pair(homes, birdPoints, 48);
  const inBird = new Float64Array(core.length * 2);
  for (let k = 0; k < core.length; k++) {
    inBird[k * 2] = birdPoints[toBird[k]! * 2]!;
    inBird[k * 2 + 1] = birdPoints[toBird[k]! * 2 + 1]!;
  }
  const wordPoints = fill(text, core.length, random);
  const toWord = pair(inBird, wordPoints, 64);
  const inWord = new Float64Array(core.length * 2);
  for (let k = 0; k < core.length; k++) {
    inWord[k * 2] = wordPoints[toWord[k]! * 2]!;
    inWord[k * 2 + 1] = wordPoints[toWord[k]! * 2 + 1]!;
  }

  // The bird fills from its body out to its wing tips; the word is written from left to right.
  const fromBody = new Float64Array(core.length);
  const alongWord = new Float64Array(core.length);
  for (let k = 0; k < core.length; k++) {
    fromBody[k] = Math.abs(inBird[k * 2]!) + 0.3 * Math.abs(inBird[k * 2 + 1]! - 0.3);
    alongWord[k] = inWord[k * 2]! - 0.15 * inWord[k * 2 + 1]!;
  }
  const birdOrder = ranks(fromBody);
  const wordOrder = ranks(alongWord);

  const birdHalo = halo(bird, birdPoints, strays.length, random);
  const wordHalo = halo(text, wordPoints, strays.length, random);

  const data = new Uint32Array(BIRDS * 4);
  const write = (i: number, birdX: number, birdY: number, wordX: number, wordY: number, first: number, second: number) => {
    data[i * 4] = (unit16(theta[i]! / (Math.PI * 2)) | (unit16(radius[i]!) << 16)) >>> 0;
    data[i * 4 + 1] = packPoint(birdX, birdY);
    data[i * 4 + 2] = packPoint(wordX, wordY);
    data[i * 4 + 3] = (unit16(first) | (unit16(second) << 16)) >>> 0;
  };
  core.forEach((i, k) => write(i, inBird[k * 2]!, inBird[k * 2 + 1]!, inWord[k * 2]!, inWord[k * 2 + 1]!, birdOrder[k]!, wordOrder[k]!));
  strays.forEach((i, k) => write(i, birdHalo[k * 2]!, birdHalo[k * 2 + 1]!, wordHalo[k * 2]!, wordHalo[k * 2 + 1]!, random(), random()));
  return data;
}
