// Infinite type: a sentence read by falling through it. Each word waits, turned a quarter, inside a
// counter of a letter of the word before it; the camera spirals into that counter until the word
// inside is upright and fills the screen, and four quarter turns bring it back to the first word.
// One fragment shader draws every nested word from signed distance fields, so each edge is one
// pixel wide at any zoom; JS only works out, each frame, where every letter is on the screen.
import { component, onCleanup, rerender } from "@tarve/core";
import type { Effect, Frame } from "./stage";
import { BUFFER_FLOATS, COUNTERS, GLYPHS, HEADER, LEVELS, SLOTS, STRIDE, TRACKING, WORDS, shader } from "./infinite-type-shader";

const LOOP = 14;
/** Seconds the dive spends on each word. */
const STEP = LOOP / WORDS.length;
/** Where the dive is at time 0, in seconds of its first word's step: landing on it. */
const START = -0.6;
/** Part of each step spent hovering over the word, creeping in by CREEP of the way. */
const HOVER = 0.42;
const CREEP = 0.05;
/** Seconds of motion each frame blurs. */
const SHUTTER = 0.018;
/** A word's letters spring up one after another, this long before the camera lands on it. */
const POP_LEAD = 0.42;
const POP_STAGGER = 0.06;
/** How far the letters the camera passes by fly towards it (log scale), and how much they turn. */
const FLY = 1.5;
const SWIRL = 0.32;
/** A press holds the dive, and held longer than HOLD seconds plays it backwards at REVERSE. */
const HOLD = 0.3;
const REVERSE = -0.85;
/** How fast the dive catches up with the clock once released (critically damped, per second). */
const CATCH = 4;
const PHYSICS_STEP = 1 / 240;
/** How far a still pointer swells the material under it (a moving one more, a press pinches it). */
const LENS = 0.16;

interface Complex { re: number; im: number }
/** x ↦ a·x + b on the complex plane: a similarity, the only kind of map the camera makes. */
interface Similarity { a: Complex; b: Complex }

const complex = (re: number, im = 0): Complex => ({ re, im });
const add = (x: Complex, y: Complex) => complex(x.re + y.re, x.im + y.im);
const sub = (x: Complex, y: Complex) => complex(x.re - y.re, x.im - y.im);
const mul = (x: Complex, y: Complex) => complex(x.re * y.re - x.im * y.im, x.re * y.im + x.im * y.re);
const scale = (x: Complex, k: number) => complex(x.re * k, x.im * k);
const size = (x: Complex) => Math.hypot(x.re, x.im);
const div = (x: Complex, y: Complex) => {
  const d = y.re * y.re + y.im * y.im;
  return complex((x.re * y.re + x.im * y.im) / d, (x.im * y.re - x.re * y.im) / d);
};
const exp = (x: Complex) => scale(complex(Math.cos(x.im), Math.sin(x.im)), Math.exp(x.re));
const log = (x: Complex) => complex(Math.log(size(x)), Math.atan2(x.im, x.re));
const ONE = complex(1);
const compose = (f: Similarity, g: Similarity): Similarity => ({ a: mul(f.a, g.a), b: add(mul(f.a, g.b), f.b) });
const invert = (f: Similarity): Similarity => {
  const a = div(ONE, f.a);
  return { a, b: scale(mul(a, f.b), -1) };
};

const wrap = (value: number, length: number) => ((value % length) + length) % length;
const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

const lengths = WORDS.map(word => word.text.reduce((sum, letter) => sum + GLYPHS[letter].width, 0) + TRACKING * (word.text.length - 1));
const layouts = WORDS.map((word, index) => {
  let x = -lengths[index]! / 2;
  const centres = word.text.map(letter => {
    const centre = x + GLYPHS[letter].width / 2;
    x += GLYPHS[letter].width + TRACKING;
    return centre;
  });
  const hole = COUNTERS[word.text[word.target]!]!;
  const next = lengths[(index + 1) % WORDS.length]!;
  /** Cap height of the next word, laid along the counter. */
  const inner = Math.min(hole.width * 0.86, (hole.height * 0.92) / next);
  return { centres, inner, glyphs: word.text.map(letter => GLYPHS[letter].id) };
});

/** Each letter of each word hangs on springs: pushed by the pointer, it wobbles back into place. */
const springs = WORDS.map(word => {
  const n = word.text.length;
  return {
    x: new Float64Array(n), y: new Float64Array(n), vx: new Float64Array(n), vy: new Float64Array(n),
    turn: new Float64Array(n), spin: new Float64Array(n),
    fx: new Float64Array(n), fy: new Float64Array(n), torque: new Float64Array(n),
  };
});

const state = {
  /** Seconds the dive is behind the clock: what pressing builds up. */
  lag: 0,
  lagSpeed: 0,
  held: 0,
  /** Seconds into the dive: the clock, less the lag. */
  playhead: START,
  /** Seconds the fixed-step physics has yet to run. */
  debt: 0,
  primed: false,
  pointer: complex(0),
  velocity: complex(0),
  lens: LENS,
  lensSpeed: 0,
  drag: complex(0),
  dragSpeed: complex(0),
  clench: 0,
  clenchSpeed: 0,
};
let gpu = new Float32Array(BUFFER_FLOATS);
let refresh: (() => void) | undefined;

function reset(): void {
  Object.assign(state, {
    lag: 0, lagSpeed: 0, held: 0, playhead: START, debt: 0, primed: false, pointer: complex(0), velocity: complex(0),
    lens: LENS, lensSpeed: 0, drag: complex(0), dragSpeed: complex(0), clench: 0, clenchSpeed: 0,
  });
  for (const spring of springs) for (const values of Object.values(spring)) values.fill(0);
  gpu = new Float32Array(BUFFER_FLOATS);
}

/** The camera's progress through one step (0 to 1) and its derivative: a slow creep, then the plunge. */
function progress(u: number): { e: number; slope: number } {
  const x = clamp((u - HOVER) / (1 - HOVER), 0, 1);
  const y = Math.pow(x, 1.35);
  const eased = y * y * y * (10 - 15 * y + 6 * y * y);
  const easedSlope = x > 0 && x < 1 ? 30 * y * y * (1 - y) * (1 - y) * 1.35 * Math.pow(x, 0.35) / (1 - HOVER) : 0;
  return { e: CREEP * u + (1 - CREEP) * eased, slope: CREEP + (1 - CREEP) * easedSlope };
}

const wordAt = (level: number) => wrap(level, WORDS.length);

/** A word at rest, centred and as large as the stage lets it be, slightly tilted. */
function rest(level: number, width: number, height: number): Similarity {
  const word = wordAt(level);
  const zoom = Math.min((0.86 * width) / lengths[word]!, 0.66 * height);
  return { a: exp(complex(Math.log(zoom), WORDS[word]!.tilt)), b: complex(0) };
}

/** Letter i of a level, in its word's units: its spring offset, and its turn and swell as one complex factor. */
function pose(level: number, i: number): { offset: Complex; turn: Complex } {
  const word = wordAt(level);
  const spring = springs[word]!;
  const rank = Math.abs(i - WORDS[word]!.target);
  const since = state.playhead - (level * STEP - POP_LEAD) - rank * POP_STAGGER;
  const ring = since > 0 ? Math.exp(-4.5 * since) * Math.sin(13 * since) : 0;
  const swell = rank === 0 ? ring * 0.05 : ring * 0.12 + state.clench;
  const angle = spring.turn[i]! + ring * 0.08 * (i % 2 === 0 ? -1 : 1);
  const drop = rank === 0 ? 0 : ring * 0.1;
  return { offset: complex(spring.x[i]!, spring.y[i]! - drop), turn: exp(complex(swell, angle)) };
}

/** Where the next word sits in a level's word: laid a quarter turn round inside the target letter's counter. */
function placement(level: number): Similarity {
  const word = wordAt(level);
  const layout = layouts[word]!;
  const target = WORDS[word]!.target;
  const { offset, turn } = pose(level, target);
  return { a: mul(turn, complex(0, layout.inner)), b: add(complex(layout.centres[target]!), offset) };
}

function integrate(seconds: number, frame: Frame): void {
  state.debt += seconds;
  const down = frame.pointer.down;
  const sigma = 0.17 * Math.min(frame.width, frame.height);
  const speed = size(state.velocity);
  const lensTarget = down ? -0.2 : LENS + Math.min(speed / 2500, 0.2);
  let dragTarget = scale(state.velocity, 0.05);
  if (size(dragTarget) > sigma * 0.5) dragTarget = scale(dragTarget, (sigma * 0.5) / size(dragTarget));
  while (state.debt >= PHYSICS_STEP) {
    const h = PHYSICS_STEP;
    state.debt -= h;
    if (down) {
      state.held += h;
      const rate = state.held < HOLD ? 0 : REVERSE;
      state.lagSpeed += (1 - rate - state.lagSpeed) * (1 - Math.exp(-h * 9));
    } else {
      // Back in step with the clock's beat, at the nearest word: a short hold is caught up with a
      // slingshot, a long rewind is kept.
      state.held = 0;
      const anchor = STEP * Math.round(state.lag / STEP);
      state.lagSpeed += (-CATCH * CATCH * (state.lag - anchor) - 2 * CATCH * state.lagSpeed) * h;
    }
    state.lag += state.lagSpeed * h;
    if (state.lag >= LOOP) state.lag -= LOOP;

    state.lensSpeed += ((lensTarget - state.lens) * 70 - state.lensSpeed * 7) * h;
    state.lens += state.lensSpeed * h;
    state.dragSpeed = add(state.dragSpeed, scale(sub(scale(sub(dragTarget, state.drag), 55), scale(state.dragSpeed, 9)), h));
    state.drag = add(state.drag, scale(state.dragSpeed, h));
    state.clenchSpeed += (((down ? -0.06 : 0) - state.clench) * 120 - state.clenchSpeed * 8) * h;
    state.clench += state.clenchSpeed * h;

    for (const spring of springs) {
      for (let i = 0; i < spring.x.length; i++) {
        spring.vx[i] = spring.vx[i]! + (spring.fx[i]! - 160 * spring.x[i]! - 9 * spring.vx[i]!) * h;
        spring.vy[i] = spring.vy[i]! + (spring.fy[i]! - 160 * spring.y[i]! - 9 * spring.vy[i]!) * h;
        spring.spin[i] = spring.spin[i]! + (spring.torque[i]! - 130 * spring.turn[i]! - 7 * spring.spin[i]!) * h;
        spring.x[i] = clamp(spring.x[i]! + spring.vx[i]! * h, -0.15, 0.15);
        spring.y[i] = clamp(spring.y[i]! + spring.vy[i]! * h, -0.15, 0.15);
        spring.turn[i] = clamp(spring.turn[i]! + spring.spin[i]! * h, -0.3, 0.3);
      }
    }
  }
}

/**
 * Leans letter i of a word away from the pointer, as a pin standing on its baseline would, nudges
 * it aside, and spins it the way the pointer brushes past.
 */
function push(word: number, i: number, place: Similarity, pointer: Complex, height: number): void {
  const letterSize = size(place.a);
  if (letterSize < 24 || letterSize > 0.9 * height) return;
  const away = sub(place.b, pointer);
  const distance = size(away);
  const reach = 1.1 * letterSize;
  if (distance >= reach) return;
  const falloff = (1 - distance / reach) ** 2;
  const unturn = div(complex(letterSize), place.a);
  const direction = mul(scale(away, 1 / Math.max(distance, 1e-3)), unturn);
  const velocity = scale(mul(state.velocity, unturn), 1 / letterSize);
  const lever = scale(mul(scale(away, -1), unturn), 1 / letterSize);
  const spring = springs[word]!;
  spring.fx[i] = spring.fx[i]! + (direction.re * 6 + velocity.re * 1.2) * falloff;
  spring.fy[i] = spring.fy[i]! + (direction.im * 6 + velocity.im * 1.2) * falloff;
  spring.torque[i] = spring.torque[i]! + (-direction.re * 16 + (lever.re * velocity.im - lever.im * velocity.re) * 6) * falloff;
}

function frame(frame: Frame): void {
  const { width, height, dt } = frame;
  const pointer = complex(frame.pointer.x - width / 2, height / 2 - frame.pointer.y);
  if (state.primed && dt > 0) {
    const raw = scale(sub(pointer, state.pointer), 1 / dt);
    state.velocity = add(state.velocity, scale(sub(raw, state.velocity), 1 - Math.exp(-dt * 18)));
  }
  state.pointer = pointer;
  state.primed = true;
  integrate(dt, frame);
  for (const spring of springs) {
    spring.fx.fill(0);
    spring.fy.fill(0);
    spring.torque.fill(0);
  }

  state.playhead = frame.time + START - state.lag;
  const k = Math.floor(state.playhead / STEP);
  const { e, slope } = progress(state.playhead / STEP - k);
  const zeta = k + e;
  const zetaRate = (slope / STEP) * (1 - state.lagSpeed);

  // The camera moves from word k at rest to word k+1 at rest along the spiral similarity between
  // the two views: about its fixed point, the focus, zooming and turning at a steady log rate.
  const inward = placement(k);
  const restK = rest(k, width, height);
  const step = compose(rest(k + 1, width, height), compose(invert(inward), invert(restK)));
  const focus = div(step.b, sub(ONE, step.a));
  const spiral = log(step.a);
  const along = exp(scale(spiral, e));
  const screens: Similarity[] = [];
  screens[1] = { a: mul(along, restK.a), b: mul(focus, sub(ONE, along)) };
  screens[0] = compose(screens[1], invert(placement(k - 1)));
  screens[2] = compose(screens[1], inward);
  for (let l = 3; l < LEVELS; l++) screens[l] = compose(screens[l - 1]!, placement(k + l - 2));
  let count = 0;
  while (count < LEVELS && size(screens[count]!.a) >= 0.5) count++;

  const data = new Float32Array(BUFFER_FLOATS);
  let fastest = 0;
  for (let l = 0; l < count; l++) {
    const level = k - 1 + l;
    const word = wordAt(level);
    const target = WORDS[word]!.target;
    const screen = screens[l]!;
    const flight = clamp(zeta - level, 0, 1);
    for (let i = 0; i < layouts[word]!.glyphs.length; i++) {
      const { offset, turn } = pose(level, i);
      let place: Similarity = { a: mul(screen.a, turn), b: add(mul(screen.a, add(complex(layouts[word]!.centres[i]!), offset)), screen.b) };
      push(word, i, place, pointer, height);
      let rho = complex(0);
      let lift = 0;
      if (i !== target && flight > 0) {
        const rank = Math.abs(i - target);
        const depth = FLY * (0.7 + 0.45 * (rank - 1));
        const swirl = SWIRL * Math.sign(i - target) * rank;
        lift = depth * flight * flight;
        const toward = exp(complex(lift, swirl * flight * flight));
        place = { a: mul(toward, place.a), b: add(focus, mul(toward, sub(place.b, focus))) };
        if (flight < 1) rho = scale(complex(depth, swirl), 2 * flight * zetaRate);
        fastest = Math.max(fastest, size(rho));
      }
      const back = invert(place);
      const at = (HEADER + (l * SLOTS + i) * STRIDE) * 4;
      data.set([
        back.a.re, back.a.im, back.b.re, back.b.im,
        size(place.a), rho.re, rho.im, layouts[word]!.glyphs[i]! * 2 + (i === target ? 1 : 0),
        lift, GLYPHS[WORDS[word]!.text[i]!].width / 2, 0, 0,
      ], at);
    }
  }
  const sigma = 0.17 * Math.min(width, height);
  const omega = scale(spiral, zetaRate);
  data.set([
    width, height, frame.dpr, frame.time,
    focus.re, focus.im, omega.re, omega.im,
    pointer.re, pointer.im, state.lens, sigma,
    state.drag.re, state.drag.im, SHUTTER, wordAt(k - 1),
    count, fastest, 0, 0,
  ]);
  gpu = data;
  refresh?.();
}

const report = ({ message }: { message: string }) => console.error(`infinite-type: ${message}`);
const material = {
  side: "double",
  shader: { code: shader, vertex: "full_screen", bindings: { letters: { buffer: "infiniteTypeLetters", type: "array<vec4<f32>>" } } },
} as const;

const Dive = component<{ width: number; height: number }>(() => {
  refresh = rerender();
  onCleanup(() => { refresh = undefined; });
  return ({ width, height }) => (
    <scene style={{ width, height }} background={WORDS[0]!.background} msaa={1} tonemapping={false} onError={report}>
      <camera position={[0, 0, 3]} lookAt={[0, 0, 0]} />
      <buffer name="infiniteTypeLetters" size={BUFFER_FLOATS * 4} data={gpu} onError={report} />
      <mesh geometry={{ type: "plane", size: [2, 2] }} rotation={[Math.PI / 2, 0, 0]} material={material} onError={report} />
    </scene>
  );
});

/**
 * The demo's pointer: [seconds, x, y] in design px, closed (the last key is the first). It rests
 * in a corner, clear of the letters, around the loop's seam, so the springs it shook are still.
 */
const PATH: readonly (readonly [number, number, number])[] = [
  [0, 1200, 650], [0.5, 1200, 650], [1.4, 820, 420], [2.3, 560, 300], [4.3, 300, 420], [5.3, 900, 300],
  [6.6, 760, 470], [8.0, 520, 300], [8.9, 640, 420], [9.9, 640, 360], [10.75, 655, 350], [11.6, 950, 260],
  [12.0, 420, 440], [12.6, 1200, 650], [LOOP, 1200, 650],
];
const PRESS = [9.9, 10.75] as const;

/** Key i of the closed path, its time unwrapped past either end. */
function key(i: number): readonly [number, number, number] {
  const n = PATH.length - 1;
  const [t, x, y] = PATH[wrap(i, n)]!;
  return [t + Math.floor(i / n) * LOOP, x, y];
}

/** The pointer's velocity at key i: Catmull-Rom's, or still where it rests. */
function tangent(i: number): [number, number] {
  const [t0, x0, y0] = key(i - 1), [, x1, y1] = key(i), [t2, x2, y2] = key(i + 1);
  if ((x0 === x1 && y0 === y1) || (x1 === x2 && y1 === y2)) return [0, 0];
  return [(x2 - x0) / (t2 - t0), (y2 - y0) / (t2 - t0)];
}

function guide(time: number): { x: number; y: number; down: boolean } {
  const t = wrap(time, LOOP);
  let i = 0;
  while (t > PATH[i + 1]![0]) i++;
  const [t1, x1, y1] = key(i), [t2, x2, y2] = key(i + 1);
  const [mx1, my1] = tangent(i), [mx2, my2] = tangent(i + 1);
  const h = t2 - t1, u = (t - t1) / h;
  const hermite = (p1: number, m1: number, p2: number, m2: number) =>
    (2 * u ** 3 - 3 * u ** 2 + 1) * p1 + (u ** 3 - 2 * u ** 2 + u) * h * m1 + (3 * u ** 2 - 2 * u ** 3) * p2 + (u ** 3 - u ** 2) * h * m2;
  return { x: hermite(x1, mx1, x2, mx2), y: hermite(y1, my1, y2, my2), down: t >= PRESS[0] && t < PRESS[1] };
}

export const infiniteType: Effect = {
  id: "infinite-type",
  title: "Infinite type",
  caption: "Move over the letters to bend them; press to hold the dive, keep holding to rise back up.",
  background: WORDS[0]!.background,
  loop: LOOP,
  View: ({ width, height }) => <Dive width={width} height={height} />,
  guide,
  enter: reset,
  frame,
};
