// Mercury: the whole interface is one drop of liquid metal. It drips from a pill, splashes open into a
// player, buds a call that splits into two answers, throws a timer into orbit and swallows it, then
// flows home. Each drop runs on its own springs; a scene shader (mercury-shader.ts) joins them into
// one polished surface. The words and controls are ordinary views that ride on the liquid, on dark
// screens it flattens into, and spring in and out with it.
import { Path, Svg, Text, View, batch, component, onCleanup, rerender, signal, type MotionTransitions, type Signal, type Style, type Transform, type VNode } from "@tarve/core";
import type { Effect, Frame, StageSize } from "./stage";
import { Drop, PART_FLOATS, Thread, advance, contact, type Shape, type Tuning } from "./mercury-liquid";
import { BUFFER_FLOATS, FIRST_PART, FIRST_RIPPLE, RIPPLES, RIPPLE_LIFE, liquidShader } from "./mercury-shader";

const LOOP = 14;
const TAU = Math.PI * 2;
/** One turn per loop: every wave runs at a whole multiple of it, so the loop closes on itself. */
const TURN = TAU / LOOP;
/** How far apart two parts of the liquid start to bridge; necks break at half of it. */
const BLEND = 48;
/** The design is drawn this much larger than the 1280×720 stage, grown from the line at its top. */
const ZOOM = 1.25;
const TOP = 24;
/** The set's floor line, in stage px. */
const FLOOR = 610;
/** The beats of the story, in seconds of the loop. */
const T = {
  drip: 0.1, neck: 0.38, snap: 0.7, impact: 1.06,
  incoming: 4.3, bud: 4.6, budSnap: 5.05, split: 5.5, accept: 6.85, call: 7.15,
  orbit: 7.7, orbitEnd: 10.15, swallow: 10.45,
  gather: 10.75, reach: 11.35, contact: 11.8, absorbed: 12.35,
};

const PILL: Shape = { x: 640, y: 54, w: 172, h: 56, radius: 28 };
const PLAYER: Shape = { x: 640, y: 330, w: 636, h: 216, radius: 64 };
const INCOMING: Shape = { x: 560, y: 330, w: 480, h: 140, radius: 70 };
const CALL: Shape = { x: 640, y: 330, w: 560, h: 150, radius: 75 };
const BALL: Shape = { x: 640, y: 330, w: 150, h: 150, radius: 75 };
const CALLER: Shape = { x: 882, y: 330, w: 84, h: 84, radius: 42 };
const DECLINE: Shape = { x: 875, y: 330, w: 70, h: 70, radius: 35 };
const ACCEPT: Shape = { x: 875 + 70 + BLEND / 2 + 12, y: 330, w: 70, h: 70, radius: 35 };
const TIMER: Shape = { x: 862, y: 330, w: 92, h: 44, radius: 22 };
const ORBIT = { x: 640, y: 330, rx: 340, ry: 136 };
const HIDDEN: Shape = { x: 640, y: 50, w: 30, h: 30, radius: 999 };
/** The drip: where the drop hangs swollen, where it lets go, and how fast it is falling then. */
const DRIP = { swell: 122, free: 204, speed: 220 };
/** The pull that brings the free drop down onto the player's line at the impact, in design px/s². */
const GRAVITY = (2 * (PLAYER.y - DRIP.free - DRIP.speed * (T.impact - T.snap))) / (T.impact - T.snap) ** 2;

const pill = new Drop(PILL);
const body = new Drop(PLAYER);
// The three small drops are the splash's spray first, then the caller and its answers, and the timer.
const decline = new Drop(HIDDEN);
const answer = new Drop(HIDDEN);
const timer = new Drop(HIDDEN);
// What the pointer raises from the surface or pulls out of it.
const grab = new Drop(HIDDEN);
const drops = [pill, body, decline, answer, timer, grab];
const touchable = [pill, body, decline, answer, timer];
// The story's necks (the drip, the bud, the way home), and the neck the pointer draws out.
const neck = new Thread();
const pull = new Thread();

const SPRAY_GRAVITY = 2400;
/** The splash's spray: thrown from the impact, they land back on the player and sink into it. */
const SPRAY = [
  { drop: decline, vx: -330, vy: -720, size: 26 },
  { drop: answer, vx: 390, vy: -800, size: 20 },
  { drop: timer, vx: 130, vy: -900, size: 15 },
].map(spray => {
  // Seconds until the arc comes back down onto the player's top edge.
  const rise = PLAYER.h / 2 - 18;
  const land = (-spray.vy + Math.sqrt(spray.vy * spray.vy - 2 * SPRAY_GRAVITY * rise)) / SPRAY_GRAVITY;
  return { ...spray, land, x: PLAYER.x + spray.vx * land };
});

const clamp01 = (v: number) => Math.min(1, Math.max(0, v));
const lerp = (a: number, b: number, u: number) => a + (b - a) * u;
const progress = (t: number, from: number, to: number) => clamp01((t - from) / (to - from));
const within = (t: number, from: number, to: number) => t >= from && t < to;
const smooth = (u: number) => u * u * (3 - 2 * u);
const easeIn = (u: number) => u * u;
const easeOut = (u: number) => 1 - (1 - u) * (1 - u);
const fract = (v: number) => v - Math.floor(v);
const tune = (omega: number, zeta: number): Tuning => ({ omega, zeta });

// ---------------------------------------------------------------- sound

/** A kick on every beat at 120 bpm: 28 beats a loop. */
const kick = (t: number) => Math.exp(-6 * fract(t * 2));
/** A band of the spectrum that flickers on its own. */
const band = (t: number, i: number) =>
  (0.5 + 0.5 * Math.sin(TURN * 41 * t + i * 1.9)) * (0.55 + 0.45 * Math.sin(TURN * 17 * t + i * 0.7));

function gains(t: number) {
  const music = progress(t, T.impact, T.impact + 0.25) * (1 - progress(t, T.incoming, T.incoming + 0.4));
  let ring = 0;
  if (within(t, T.incoming + 0.3, T.accept)) {
    // Ring, ring, pause.
    const c = fract((t - T.incoming - 0.3) / 1.1);
    if (c < 0.16) ring = Math.sin((Math.PI * c) / 0.16);
    else if (c >= 0.24 && c < 0.4) ring = Math.sin((Math.PI * (c - 0.24)) / 0.16);
  }
  const voice = progress(t, T.call, T.call + 0.3) * (1 - progress(t, T.swallow, T.swallow + 0.3));
  return { music, ring, voice };
}

// ---------------------------------------------------------------- the story

function directPill(t: number): void {
  pill.aim(PILL);
  pill.move = tune(20, 0.6);
  pill.size = tune(18, 0.35);
  if (within(t, T.drip, T.snap)) {
    const u = Math.sin(Math.PI * progress(t, T.drip, T.snap + 0.1));
    pill.aim({ y: PILL.y + 4 * u, w: PILL.w - 8 * u, h: PILL.h + 2 * u });
  } else if (within(t, T.reach, T.absorbed)) {
    const u = progress(t, T.reach, T.absorbed);
    pill.aim({ y: PILL.y + 8 * u, w: lerp(PILL.w, 200, u), h: lerp(PILL.h, 64, u) });
  } else if (within(t, T.absorbed, T.absorbed + 0.14)) {
    // Bloated by the volume it took in, then settling with surface tension.
    pill.aim({ w: 262, h: 80 });
    pill.size = tune(16, 0.5);
  } else if (within(t, T.absorbed + 0.14, LOOP)) {
    pill.size = tune(8, 0.24);
  }
}

function directBody(t: number): void {
  body.move = tune(14, 0.55);
  body.size = tune(10, 0.42);
  const breath = Math.sin(TURN * 6 * t);
  if (t < T.drip) {
    body.aim({ ...HIDDEN, presence: 0 });
  } else if (t < T.neck) {
    // The drop gathers under the pill.
    const u = smooth(progress(t, T.drip, T.neck));
    body.move = tune(40, 1);
    body.size = tune(30, 0.8);
    body.aim({ x: 640, y: lerp(64, DRIP.swell, u), w: lerp(34, 72, u), h: lerp(34, 80, u), radius: 999, presence: 1 });
  } else if (t < T.snap) {
    // Its weight draws it down on a neck that thins to a thread.
    const u = easeIn(progress(t, T.neck, T.snap));
    body.move = tune(70, 1);
    body.size = tune(30, 0.8);
    body.aim({ x: 640, y: lerp(DRIP.swell, DRIP.free, u), w: lerp(72, 90, u), h: lerp(80, 108, u), radius: 999, presence: 1 });
  } else if (t < T.impact) {
    const fall = t - T.snap;
    body.move = tune(60, 1);
    body.size = tune(16, 0.3);
    body.aim({ x: 640, y: DRIP.free + DRIP.speed * fall + 0.5 * GRAVITY * fall * fall, w: 98, h: 98, radius: 999, presence: 1 });
  } else if (t < T.incoming) {
    body.aim({ ...PLAYER, w: PLAYER.w + 5 * breath, h: PLAYER.h - 4 * breath, presence: 1 });
  } else if (t < T.accept + 0.1) {
    body.size = tune(11, 0.45);
    body.aim({ ...INCOMING, presence: 1 });
  } else if (t < T.gather) {
    body.aim({ ...CALL, w: CALL.w + 4 * breath, h: CALL.h - 3 * breath, presence: 1 });
  } else if (t < T.reach) {
    body.size = tune(8, 0.42);
    body.aim({ ...BALL, presence: 1 });
  } else if (t < T.contact) {
    body.size = tune(8, 0.42);
    body.aim({ ...BALL, y: lerp(BALL.y, 250, smooth(progress(t, T.reach, T.contact))), presence: 1 });
  } else if (t < T.absorbed) {
    const u = progress(t, T.contact, T.absorbed);
    body.move = tune(40, 1);
    body.size = tune(24, 0.9);
    body.aim({ x: 640, y: lerp(250, 62, easeIn(u)), w: lerp(150, 60, u), h: lerp(150, 54, u), radius: 999, presence: u > 0.85 ? 0 : 1 });
  } else {
    body.aim({ presence: 0 });
  }
}

/** Sets the story's neck between two points, `thickness` wide. */
function rod(from: { x: number; y: number }, to: { x: number; y: number }, thickness: number): void {
  neck.set(from, to, thickness / 2);
}

let snapBottom = 0;
let budEnd = 0;

function directNeck(t: number): void {
  const top = { x: 640, y: pill.y.value + 8 };
  if (within(t, T.drip + 0.03, T.snap)) {
    snapBottom = body.y.value;
    const thickness = t < T.neck ? 22 : lerp(20, 3, Math.pow(progress(t, T.neck, T.snap), 0.7));
    rod(top, { x: 640, y: snapBottom }, thickness);
  } else if (within(t, T.snap, T.snap + 0.12)) {
    // The thread recoils into the pill, the larger mass, and the drop is free.
    rod(top, { x: 640, y: lerp(snapBottom - 30, top.y, easeOut(progress(t, T.snap, T.snap + 0.12))) }, 4);
  } else if (within(t, T.bud, T.budSnap)) {
    const u = progress(t, T.bud, T.budSnap);
    budEnd = decline.x.value;
    rod({ x: body.x.value + body.w.value / 2 - 24, y: 330 }, { x: budEnd, y: 330 }, lerp(46, 5, Math.pow(u, 0.6)));
  } else if (within(t, T.budSnap, T.budSnap + 0.12)) {
    const from = body.x.value + body.w.value / 2 - 24;
    rod({ x: from, y: 330 }, { x: lerp(budEnd - 30, from, easeOut(progress(t, T.budSnap, T.budSnap + 0.12))), y: 330 }, 4);
  } else if (within(t, T.reach, T.contact)) {
    // The pill reaches down for the drop coming home.
    const u = progress(t, T.reach, T.contact);
    rod(top, { x: 640, y: lerp(top.y + 14, 196, easeOut(u)) }, lerp(18, 40, u));
  } else if (within(t, T.contact, T.absorbed)) {
    rod(top, { x: 640, y: Math.max(top.y, body.y.value) }, lerp(40, 30, progress(t, T.contact, T.absorbed)));
  } else {
    neck.presence = 0;
  }
}

/** Flies a drop of the spray along its arc, then lets it sink into the player. */
function directSpray(t: number, index: number): boolean {
  const spray = SPRAY[index]!;
  const { drop } = spray;
  const flight = t - T.impact;
  if (flight < 0 || flight > spray.land + 0.6) return false;
  if (flight < spray.land) {
    drop.pinned = true;
    drop.x.set(PLAYER.x + spray.vx * flight, spray.vx);
    drop.y.set(PLAYER.y - 12 + spray.vy * flight + 0.5 * SPRAY_GRAVITY * flight * flight, spray.vy + SPRAY_GRAVITY * flight);
    drop.w.set(spray.size);
    drop.h.set(spray.size);
    drop.target.radius = 999;
    drop.presence.set(1);
    drop.aim({ presence: 1 });
  } else {
    drop.pinned = false;
    drop.move = tune(16, 0.9);
    drop.aim({ x: spray.x, y: PLAYER.y - PLAYER.h / 2 + 30, presence: 0 });
  }
  return true;
}

function directDecline(t: number): void {
  if (directSpray(t, 0)) return;
  decline.pinned = false;
  if (within(t, T.bud, T.budSnap)) {
    const u = progress(t, T.bud, T.budSnap);
    decline.move = tune(30, 1);
    decline.size = tune(20, 0.6);
    decline.aim({ x: lerp(INCOMING.x + INCOMING.w / 2 - 40, CALLER.x, smooth(u)), y: 330, w: lerp(56, 84, u), h: lerp(56, 84, u), radius: 999, presence: 1 });
  } else if (within(t, T.budSnap, T.split)) {
    decline.move = tune(12, 0.45);
    decline.size = tune(14, 0.32);
    decline.aim({ ...CALLER, presence: 1 });
  } else if (within(t, T.split, T.accept + 0.12)) {
    decline.move = tune(9, 0.45);
    decline.size = tune(12, 0.4);
    decline.aim({ ...DECLINE, presence: 1 });
  } else if (within(t, T.accept + 0.12, T.call + 0.5)) {
    decline.move = tune(15, 0.75);
    decline.aim({ x: 800, y: 330, w: 54, h: 54, presence: t > T.accept + 0.32 ? 0 : 1 });
  } else {
    decline.aim({ presence: 0 });
  }
}

function directAnswer(t: number): void {
  if (directSpray(t, 1)) return;
  answer.pinned = false;
  if (within(t, T.split, T.accept)) {
    answer.move = tune(9, 0.45);
    answer.size = tune(12, 0.4);
    answer.aim({ ...ACCEPT, presence: 1 });
  } else if (within(t, T.accept, T.call + 0.5)) {
    answer.move = tune(16, 0.7);
    answer.aim({ x: 800, y: 330, w: 54, h: 54, presence: t > T.accept + 0.2 ? 0 : 1 });
  } else {
    answer.aim({ presence: 0 });
  }
}

function directTimer(t: number): void {
  if (directSpray(t, 2)) return;
  timer.pinned = false;
  timer.move = tune(30, 0.85);
  timer.size = tune(16, 0.45);
  if (within(t, T.call, T.orbit)) {
    timer.aim({ ...TIMER, presence: 1 });
  } else if (within(t, T.orbit, T.swallow)) {
    // Out of the body's right end, once around it, and back in where it left.
    const angle = -TAU * smooth(progress(t, T.orbit, T.orbitEnd));
    const reach = lerp((TIMER.x - ORBIT.x) / ORBIT.rx, 1, smooth(progress(t, T.orbit, T.orbit + 0.5)))
      * lerp(1, 0.55, easeIn(progress(t, T.orbitEnd, T.swallow)));
    const gulp = t > T.orbitEnd + 0.1;
    timer.aim({
      ...TIMER, x: ORBIT.x + ORBIT.rx * reach * Math.cos(angle), y: ORBIT.y + ORBIT.ry * reach * Math.sin(angle),
      w: gulp ? 40 : TIMER.w, h: gulp ? 40 : TIMER.h, presence: t > T.orbitEnd + 0.2 ? 0 : 1,
    });
  } else {
    timer.aim({ presence: 0 });
  }
}

/** True on the frame the loop passes `at`. */
let previous = 0;
function passed(t: number, at: number): boolean {
  return previous <= t ? previous < at && at <= t : previous < at || at <= t;
}

/** Rings running over the surface: where each started, when (effect seconds) and how high. */
const ripples = Array.from({ length: RIPPLES }, () => ({ x: 0, y: 0, start: -100, height: 0 }));
let nextRipple = 0;
let now = 0;

function ripple(x: number, y: number, height: number): void {
  ripples[nextRipple] = { x, y, start: now, height };
  nextRipple = (nextRipple + 1) % RIPPLES;
}

function events(t: number): void {
  if (passed(t, T.drip)) body.place({ x: 640, y: 62, w: 34, h: 34, radius: 999 }, 1);
  if (passed(t, T.snap)) { pill.kick({ y: -140, h: -160, w: 120 }); body.kick({ h: -260, w: 120 }); ripple(640, 66, 2.5); }
  if (passed(t, T.impact)) { body.kick({ w: 2600, h: -1100, y: -200 }); ripple(640, 330, 7); }
  for (const spray of SPRAY) if (passed(t, T.impact + spray.land)) { body.kick({ h: 40 + spray.size * 3 }); ripple(spray.x, PLAYER.y - PLAYER.h / 2 + 12, 3); }
  if (passed(t, T.bud)) decline.place({ x: INCOMING.x + INCOMING.w / 2 - 40, y: 330, w: 56, h: 56, radius: 999 }, 1);
  if (passed(t, T.budSnap)) { decline.kick({ x: 240, w: -160, h: 140 }); body.kick({ w: -160 }); ripple(INCOMING.x + INCOMING.w / 2 - 10, 330, 3.5); }
  if (passed(t, T.split)) { answer.place(decline.shape, 1); ripple(CALLER.x, 330, 2.5); }
  if (passed(t, T.accept + 0.16)) { body.kick({ w: 260, h: 200 }); ripple(INCOMING.x + INCOMING.w / 2 - 20, 330, 6); }
  if (passed(t, T.accept + 0.3)) body.kick({ w: 160, h: 140 });
  if (passed(t, T.call)) timer.place({ ...TIMER, x: TIMER.x - 20, w: 60 }, 1);
  if (passed(t, T.orbit + 0.4)) { body.kick({ w: -120, h: 80 }); ripple(CALL.x + CALL.w / 2 - 20, 330, 3); }
  if (passed(t, T.swallow)) { body.kick({ w: -220, h: 220 }); ripple(timer.x.value, timer.y.value, 5); }
  if (passed(t, T.contact)) { body.kick({ h: 260, w: -200 }); ripple(640, 180, 4); }
  if (passed(t, T.absorbed)) { pill.kick({ w: 400, h: 220 }); ripple(640, 60, 3.5); }
}

// ---------------------------------------------------------------- the pointer

const hold = {
  /** The body a drop is being pulled out of, while held or flying back. */
  from: undefined as Drop | undefined,
  attached: false,
  returning: false,
  /** A button drop under a press. */
  pressed: undefined as Drop | undefined,
  /** The body the pointer is raising a bulge on. */
  bulging: undefined as Drop | undefined,
  /** Seconds left of the broken neck's recoil, where it broke, and how thick it was. */
  recoil: 0,
  tip: { x: 0, y: 0 },
  thread: 0,
};
/** How far past the surface a pulled drop gets before its neck breaks, in design px. */
const SNAP = 105;
const RECOIL = 0.14;

function nearest(x: number, y: number): { drop: Drop; distance: number } | undefined {
  let best: { drop: Drop; distance: number } | undefined;
  for (const drop of touchable) {
    if (drop.presence.value < 0.5 || drop.w.value < 12) continue;
    const distance = contact(drop.shape, x, y).distance;
    if (!best || distance < best.distance) best = { drop, distance };
  }
  return best;
}

function lean(drop: Drop, nx: number, ny: number, amount: number): void {
  if (drop !== pill && drop !== body) return;
  drop.target.x += nx * amount;
  drop.target.y += ny * amount;
}

function touch(p: { x: number; y: number; down: boolean; pressed: boolean; released: boolean }, dt: number): void {
  const near = nearest(p.x, p.y);
  recoil(dt);
  if (p.pressed && near && near.distance < 16) {
    if (near.drop === decline || near.drop === answer) {
      hold.pressed = near.drop;
    } else {
      const at = contact(near.drop.shape, p.x, p.y);
      hold.from = near.drop;
      hold.attached = true;
      hold.returning = false;
      grab.place({ x: at.x - at.nx * 12, y: at.y - at.ny * 12, w: 30, h: 30, radius: 999 }, 1);
    }
  }
  if (p.released) {
    hold.pressed = undefined;
    if (hold.from) hold.returning = true;
  }
  if (hold.pressed) {
    hold.pressed.aim({ w: hold.pressed.target.w * 0.84, h: hold.pressed.target.h * 0.84 });
    hold.pressed.size = tune(26, 0.5);
  }

  const from = hold.from;
  if (from && !from.visible) { hold.from = undefined; hold.returning = false; }
  if (from && !hold.returning) {
    const size = Math.max(28, Math.min(52, Math.min(from.w.value, from.h.value) * 0.5));
    grab.move = tune(26, 0.55);
    grab.size = tune(18, 0.4);
    grab.aim({ x: p.x, y: p.y, w: size, h: size, radius: 999, presence: 1 });
    const at = contact(from.shape, grab.x.value, grab.y.value);
    const stretch = Math.max(0, Math.hypot(grab.x.value - at.x, grab.y.value - at.y) * Math.sign(at.distance));
    if (hold.attached) {
      // The neck thins as it grows, and breaks once it has been drawn out too far.
      const r = lerp(size * 0.4, size * 0.12, clamp01(stretch / SNAP));
      const root = { x: at.x - at.nx * 6, y: at.y - at.ny * 6 };
      pull.set(root, { x: grab.x.value, y: grab.y.value }, r);
      lean(from, at.nx, at.ny, Math.min(12, stretch * 0.07));
      if (stretch > SNAP) {
        hold.attached = false;
        hold.recoil = RECOIL;
        hold.tip = { x: grab.x.value, y: grab.y.value };
        hold.thread = r;
        grab.kick({ w: -140, h: 160 });
        from.kick({ x: -at.nx * 180, y: -at.ny * 180, w: 120 * Math.abs(at.nx) - 60, h: 120 * Math.abs(at.ny) - 60 });
        ripple(at.x, at.y, 4);
      }
    }
  } else if (from) {
    const at = contact(from.shape, grab.x.value, grab.y.value);
    grab.move = tune(17, 0.62);
    grab.fade = tune(10, 1);
    grab.aim({ x: at.x - at.nx * grab.w.value * 0.5, y: at.y - at.ny * grab.w.value * 0.5, presence: at.distance < grab.w.value * 0.2 ? 0 : 1 });
    if (hold.recoil <= 0) pull.presence = 0;
    if (grab.presence.value < 0.04) {
      hold.from = undefined;
      hold.returning = false;
      from.kick({ w: 90, h: 90 });
      ripple(grab.x.value, grab.y.value, 3);
    }
  } else {
    bulge(p, near);
  }
}

/** A broken neck snaps back into the body it came from, thinning to nothing. */
function recoil(dt: number): void {
  if (hold.recoil <= 0) return;
  hold.recoil = Math.max(0, hold.recoil - dt);
  const u = easeOut(1 - hold.recoil / RECOIL);
  const root = { x: pull.ax, y: pull.ay };
  pull.set(root, { x: lerp(hold.tip.x, root.x, u), y: lerp(hold.tip.y, root.y, u) }, hold.thread * (1 - u));
  if (hold.recoil <= 0) pull.presence = 0;
}

/** The surface swells toward a pointer that comes near, as liquid reaching for a fingertip. */
function bulge(p: { x: number; y: number }, near: { drop: Drop } | undefined): void {
  if (hold.recoil <= 0) pull.presence = 0;
  grab.fade = tune(12, 1);
  if (!near) { grab.aim({ presence: 0 }); return; }
  const at = contact(near.drop.shape, p.x, p.y);
  if (near.drop !== hold.bulging) {
    if (grab.presence.value > 0.05 && hold.bulging) { grab.aim({ presence: 0 }); return; }
    hold.bulging = near.drop;
    grab.place({ x: at.x - at.nx * 14, y: at.y - at.ny * 14, w: 24, h: 24, radius: 999 }, 0);
  }
  const reach = at.distance > 0 ? clamp01(1 - at.distance / 170) : 0;
  const swell = reach * reach;
  const scale = Math.max(0.55, Math.min(1, Math.min(near.drop.w.value, near.drop.h.value) / 90));
  const r = (12 + 20 * swell) * scale;
  grab.move = tune(15, 0.5);
  grab.size = tune(14, 0.45);
  const out = r * (-0.75 + 1.25 * swell);
  grab.aim({ x: at.x + at.nx * out, y: at.y + at.ny * out, w: r * 2, h: r * 2, radius: 999, presence: reach > 0.04 ? 1 : 0 });
  lean(near.drop, at.nx, at.ny, 5 * swell);
}

// ---------------------------------------------------------------- content

interface Item { opacity: Signal<number>; transform: Signal<Transform>; on: boolean }
interface Group { drop: Drop; rest: Shape; from: number; to: number; items: Item[]; follow: Signal<Transform> }

const HIDE: Transform = { y: 12, scale: 0.8 };
const SHOW: Transform = { y: 0, scale: 1 };
const REVEAL: MotionTransitions = {
  opacity: { duration: 240, easing: "easeOut" },
  transform: { duration: 620, easing: { type: "spring", duration: 620, bounce: 0.42 } },
};

function group(drop: Drop, rest: Shape, from: number, to: number, count: number): Group {
  return {
    drop, rest, from, to, follow: signal<Transform>({}),
    items: Array.from({ length: count }, () => ({ opacity: signal(0), transform: signal(HIDE), on: false })),
  };
}

const player = group(body, PLAYER, T.impact + 0.26, T.incoming, 6);
const incoming = group(body, INCOMING, T.incoming + 0.3, T.accept + 0.05, 3);
const call = group(body, CALL, T.accept + 0.22, T.swallow - 0.05, 3);
// The caller's icon hands over to the answers as it divides, each riding its own half out.
const caller = group(decline, CALLER, T.budSnap - 0.05, T.split + 0.08, 1);
const declineIcon = group(decline, DECLINE, T.split + 0.08, T.accept + 0.1, 1);
const acceptIcon = group(answer, ACCEPT, T.split + 0.1, T.accept, 1);
const clock = group(timer, TIMER, T.orbit + 0.3, T.orbitEnd + 0.15, 1);
const groups = [player, incoming, call, caller, declineIcon, acceptIcon, clock];

const WAVE = 40;
const VOICE = 16;
const wave = Array.from({ length: WAVE }, () => ({ transform: signal<Transform>({ scaleY: 0.2 }), color: signal("#ffffff4d"), played: false }));
const voice = Array.from({ length: VOICE }, () => signal<Transform>({ scaleY: 0.2 }));
const elapsed = signal("1:24");
const remaining = signal("-2:34");
const duration = signal("0:00");
/** Where the song is when the drop lands, and how long it is, in seconds. */
const SONG = { at: 84, length: 238 };

const minutes = (seconds: number) => `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, "0")}`;

function showContent(t: number): void {
  for (const g of groups) {
    const shape = g.drop.shape;
    const scale = Math.max(0.55, Math.min(1.12, Math.sqrt((shape.w * shape.h) / (g.rest.w * g.rest.h))));
    g.follow.value = { x: shape.x - g.rest.x, y: shape.y - g.rest.y, scale };
    g.items.forEach((item, index) => {
      const on = t >= g.from + index * 0.065 && t < g.to + index * 0.025;
      if (on === item.on) return;
      item.on = on;
      item.opacity.value = on ? 1 : 0;
      item.transform.value = on ? SHOW : HIDE;
    });
  }
  // Where content shows, the metal under it flattens into a dark screen.
  const shows = (g: Group) => g.items[0]!.on;
  // The body keeps its screen from the player to the end of the call, through the changes of content.
  body.target.face = within(t, T.impact + 0.04, call.to) ? 1 : 0;
  decline.target.face = shows(caller) || shows(declineIcon) ? 1 : 0;
  answer.target.face = shows(acceptIcon) ? 1 : 0;
  timer.target.face = shows(clock) ? 1 : 0;
  const at = SONG.at + Math.max(0, t - T.impact);
  const text = minutes(at);
  if (elapsed.value !== text) { elapsed.value = text; remaining.value = `-${minutes(SONG.length - at)}`; }
  const talked = minutes(Math.max(0, t - T.accept));
  if (duration.value !== talked) duration.value = talked;
  if (player.items[4]!.on) {
    const head = (at / SONG.length) * WAVE;
    wave.forEach((bar, index) => {
      const live = 0.55 * kick(t) * (0.4 + 0.6 * band(t, index * 2)) + 0.6 * band(t, index + 13) * (0.35 + 0.65 * Math.sin((Math.PI * (index + 0.5)) / WAVE));
      bar.transform.value = { scaleY: 0.14 + 0.86 * clamp01(live) };
      const played = index < head;
      if (played !== bar.played) { bar.played = played; bar.color.value = played ? "#ffffff" : "#ffffff4d"; }
    });
  }
  if (call.items[2]!.on) {
    voice.forEach((bar, index) => {
      const level = band(t, index * 3) * (0.5 + 0.5 * Math.sin(TURN * 11 * t + index * 0.4)) * Math.sin((Math.PI * (index + 0.5)) / VOICE);
      bar.value = { scaleY: 0.12 + 0.88 * clamp01(level * 1.4) };
    });
  }
}

// ---------------------------------------------------------------- what the shader is given

/** Where the design sits on a stage: logical px of its origin, and logical px per design px. */
function placement(width: number, height: number, unit: number) {
  const scale = unit * ZOOM;
  return { left: width / 2 - 640 * scale, top: height / 2 - (360 - TOP) * unit - TOP * scale, scale };
}

let gpu = new Float32Array(BUFFER_FLOATS);
let refresh: (() => void) | undefined;

function upload(t: number, frame: StageSize, pointer: { x: number; y: number }, shiver: number): void {
  const data = new Float32Array(BUFFER_FLOATS);
  const { left, top, scale } = placement(frame.width, frame.height, frame.unit);
  const { music, ring, voice } = gains(t);
  // The studio turns a little with the pointer and on its own, so reflections slide over the metal.
  const spin = 0.1 * Math.sin(TURN * 2 * t) + 0.14 * Math.max(-1, Math.min(1, (pointer.x - 640) / 640));
  data.set([
    left, top, scale, frame.dpr,
    frame.width, frame.height, frame.unit, now,
    music, ring, voice, kick(t),
    pointer.x, pointer.y, spin, 0,
  ]);
  ripples.forEach((r, i) => data.set([r.x, r.y, now - r.start, now - r.start < RIPPLE_LIFE ? r.height : 0], FIRST_RIPPLE + i * 4));
  drops.forEach((drop, i) => drop.write(data, FIRST_PART + i * PART_FLOATS, drop === pill ? { w: 4 * shiver, h: -2.5 * shiver } : {}));
  neck.write(data, FIRST_PART + drops.length * PART_FLOATS);
  pull.write(data, FIRST_PART + (drops.length + 1) * PART_FLOATS);
  gpu = data;
  refresh?.();
}

const report = ({ message }: { message: string }) => console.error(`mercury: ${message}`);
const material = {
  side: "double",
  shader: { code: liquidShader(BLEND, FLOOR), vertex: "full_screen", bindings: { liquid: { buffer: "mercuryLiquid", type: "array<vec4<f32>>" } } },
} as const;

const Liquid = component<{ width: number; height: number }>(() => {
  refresh = rerender();
  onCleanup(() => { refresh = undefined; });
  return ({ width, height }) => (
    <scene style={{ position: "absolute", left: 0, top: 0, width, height }} background="#000000" msaa={1} tonemapping={false} onError={report}>
      <camera position={[0, 0, 3]} lookAt={[0, 0, 0]} />
      <buffer name="mercuryLiquid" size={BUFFER_FLOATS * 4} data={gpu} onError={report} />
      <mesh geometry={{ type: "plane", size: [2, 2] }} rotation={[Math.PI / 2, 0, 0]} material={material} onError={report} />
    </scene>
  );
});

// ---------------------------------------------------------------- views

const INK = "#ffffff";
const SOFT = "#ffffffad";
const ICONS = {
  previous: "M6 5h2.2v14H6zM19.5 5.6v12.8L9.6 12z",
  pause: "M7 5h3.6v14H7zM13.4 5H17v14h-3.6z",
  next: "M15.8 5H18v14h-2.2zM4.5 5.6v12.8l9.9-6.4z",
  phone: "M6.62 10.79c1.44 2.83 3.76 5.14 6.59 6.59l2.2-2.2c.27-.27.67-.36 1.02-.24 1.12.37 2.33.57 3.57.57.55 0 1 .45 1 1V20c0 .55-.45 1-1 1-9.39 0-17-7.61-17-17 0-.55.45-1 1-1h3.5c.55 0 1 .45 1 1 0 1.25.2 2.45.57 3.57.11.35.03.74-.25 1.02l-2.2 2.2z",
  hangUp: "M12 9c-1.6 0-3.15.25-4.6.72v3.1c0 .39-.23.74-.56.9-.98.49-1.87 1.12-2.66 1.85-.18.18-.43.28-.7.28-.28 0-.53-.11-.71-.29L.29 13.08c-.18-.17-.29-.42-.29-.7 0-.28.11-.53.29-.71C3.34 8.78 7.46 7 12 7s8.66 1.78 11.71 4.67c.18.18.29.43.29.71 0 .28-.11.53-.29.71l-2.48 2.48c-.18.18-.43.29-.71.29-.27 0-.52-.11-.7-.28-.79-.74-1.69-1.36-2.67-1.85-.33-.16-.56-.5-.56-.9v-3.1C15.15 9.25 13.6 9 12 9z",
};

function Glyph({ d, size, color = INK }: { d: string; size: number; color?: string }): VNode {
  return (
    <Svg size={size} viewBox="0 0 24 24" color={color} fill={color} stroke="none">
      <Path d={d} />
    </Svg>
  );
}

function Reveal({ item, children, style }: { item: Item; children: VNode | VNode[]; style?: Style }): VNode {
  return <View style={{ ...style, opacity: item.opacity, transform: item.transform, transition: REVEAL }}>{children}</View>;
}

function Riding({ group: g, children, style }: { group: Group; children: VNode | VNode[]; style?: Style }): VNode {
  const { x, y, w, h } = g.rest;
  return (
    <View style={{ position: "absolute", left: x - w / 2, top: y - h / 2, width: w, height: h, transform: g.follow, pointerEvents: "none", ...style }}>
      {children}
    </View>
  );
}

function Avatar({ size }: { size: number }): VNode {
  return (
    <View style={{ width: size, height: size, radius: size / 2, align: "center", justify: "center", background: "linear-gradient(140deg, #ffd27a 0%, #ff7a45 48%, #c8327a 100%)", boxShadow: { y: 6, blur: 22, color: "#ff5a6a55" } }}>
      <Text size={size * 0.34} weight={700} color="#3a0d1e" style={{ letterSpacing: -0.5 }}>MO</Text>
    </View>
  );
}

function Artwork(): VNode {
  return (
    <View style={{ width: 152, height: 152, radius: 30, overflow: "hidden", background: "linear-gradient(180deg, #0c1a4a 0%, #3a2a92 52%, #ff5a7a 100%)", boxShadow: { y: 10, blur: 30, color: "#00000080" } }}>
      <View style={{ position: "absolute", left: 82, top: 24, width: 40, height: 40, radius: 20, background: "#ffeccc", boxShadow: { blur: 30, spread: 4, color: "#ffd9a0aa" } }} />
      <Svg width={152} height={152} viewBox={[0, 0, 152, 152]} fill="none" stroke="#ffffff" strokeWidth={2.5} strokeLinecap="round" style={{ position: "absolute", left: 0, top: 0 }}>
        <Path d="M-4 104 C 22 94, 44 114, 76 104 S 128 94, 156 104" opacity={0.75} />
        <Path d="M-4 120 C 22 110, 44 130, 76 120 S 128 110, 156 120" opacity={0.5} />
        <Path d="M-4 136 C 22 126, 44 146, 76 136 S 128 126, 156 136" opacity={0.3} />
      </Svg>
    </View>
  );
}

function PlayerContent(): VNode {
  const [art, title, artist, controls, waveform, times] = player.items as [Item, Item, Item, Item, Item, Item];
  return (
    <Riding group={player} style={{ direction: "row", align: "center", gap: 24, padding: { left: 32, right: 40 } }}>
      <Reveal item={art}><Artwork /></Reveal>
      <View style={{ flex: 1, gap: 12 }}>
        <View style={{ direction: "row", align: "center" }}>
          <View style={{ flex: 1, gap: 2 }}>
            <Reveal item={title}><Text size={27} weight={700} color={INK} style={{ letterSpacing: -0.6 }}>Night Swim</Text></Reveal>
            <Reveal item={artist}><Text size={15} color={SOFT}>Low Tide Choir</Text></Reveal>
          </View>
          <Reveal item={controls} style={{ direction: "row", align: "center", gap: 14 }}>
            <Glyph d={ICONS.previous} size={22} />
            <View style={{ width: 46, height: 46, radius: 23, align: "center", justify: "center", background: "#ffffff" }}>
              <Glyph d={ICONS.pause} size={20} color="#0b0c13" />
            </View>
            <Glyph d={ICONS.next} size={22} />
          </Reveal>
        </View>
        <Reveal item={waveform} style={{ direction: "row", align: "center", justify: "between", height: 46 }}>
          {wave.map((bar, index) => <View key={index} style={{ width: 4, height: 44, radius: 2, background: bar.color, transform: bar.transform }} />)}
        </Reveal>
        <Reveal item={times} style={{ direction: "row", justify: "between" }}>
          <Text size={13} weight={600} color={SOFT} style={{ fontFeatureSettings: '"tnum"' }}>{elapsed}</Text>
          <Text size={13} weight={600} color={SOFT} style={{ fontFeatureSettings: '"tnum"' }}>{remaining}</Text>
        </Reveal>
      </View>
    </Riding>
  );
}

function IncomingContent(): VNode {
  const [face, name, status] = incoming.items as [Item, Item, Item];
  return (
    <Riding group={incoming} style={{ direction: "row", align: "center", gap: 20, padding: { left: 22, right: 22 } }}>
      <Reveal item={face}><Avatar size={96} /></Reveal>
      <View style={{ gap: 4 }}>
        <Reveal item={name}><Text size={29} weight={700} color={INK} style={{ letterSpacing: -0.6 }}>Maya Okafor</Text></Reveal>
        <Reveal item={status} style={{ direction: "row", align: "center", gap: 8 }}>
          <View style={{ width: 8, height: 8, radius: 4, background: "#3ee07a", animation: { from: { opacity: 0.25 }, duration: 550, iterations: "infinite", direction: "alternate" } }} />
          <Text size={15} color={SOFT}>incoming call</Text>
        </Reveal>
      </View>
    </Riding>
  );
}

function CallContent(): VNode {
  const [face, name, talk] = call.items as [Item, Item, Item];
  return (
    <Riding group={call} style={{ direction: "row", align: "center", gap: 18, padding: { left: 24 } }}>
      <Reveal item={face}><Avatar size={84} /></Reveal>
      <Reveal item={name} style={{ gap: 4, width: 168 }}>
        <Text size={24} weight={700} color={INK} style={{ letterSpacing: -0.5 }}>Maya Okafor</Text>
        <View style={{ direction: "row", align: "center", gap: 8 }}>
          <View style={{ width: 8, height: 8, radius: 4, background: "#3ee07a" }} />
          <Text size={14} color={SOFT}>on call</Text>
        </View>
      </Reveal>
      <Reveal item={talk} style={{ direction: "row", align: "center", gap: 5, height: 40 }}>
        {voice.map((bar, index) => <View key={index} style={{ width: 4, height: 38, radius: 2, background: "#7dffb0", transform: bar }} />)}
      </Reveal>
    </Riding>
  );
}

function ButtonContent({ group: g, color, icon }: { group: Group; color?: string; icon: string }): VNode {
  return (
    <Riding group={g} style={{ align: "center", justify: "center" }}>
      <Reveal item={g.items[0]!}>
        <View style={{ width: 52, height: 52, radius: 26, align: "center", justify: "center", ...(color ? { background: color, boxShadow: { blur: 22, color: `${color}99` } } : {}) }}>
          <Glyph d={icon} size={26} />
        </View>
      </Reveal>
    </Riding>
  );
}

function MercuryView(size: StageSize): VNode {
  const { width, height, unit } = size;
  const { left, top, scale } = placement(width, height, unit);
  // The first picture, before the first frame: the pill at rest.
  if (gpu[2] === 0) upload(0, size, { x: 640, y: 0 }, 0);
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width, height, overflow: "hidden" }}>
      <Liquid width={width} height={height} />
      {/* Designed at 1280×720 and scaled whole: the shader maps the same design px, so content stays on its drop. */}
      <View style={{ position: "absolute", left, top, width: 1280, height: 720, transform: { scale, originX: 0, originY: 0 }, pointerEvents: "none" }}>
        <PlayerContent />
        <IncomingContent />
        <CallContent />
        <ButtonContent group={caller} icon={ICONS.phone} />
        <ButtonContent group={declineIcon} color="#ff3b4e" icon={ICONS.hangUp} />
        <ButtonContent group={acceptIcon} color="#24c866" icon={ICONS.phone} />
        <Riding group={clock} style={{ direction: "row", align: "center", justify: "center", gap: 7 }}>
          <Reveal item={clock.items[0]!} style={{ direction: "row", align: "center", gap: 7 }}>
            <View style={{ width: 7, height: 7, radius: 3.5, background: "#3ee07a" }} />
            <Text size={18} weight={700} color={INK} style={{ fontFeatureSettings: '"tnum"' }}>{duration}</Text>
          </Reveal>
        </Riding>
      </View>
    </View>
  );
}

// ---------------------------------------------------------------- the guide

/** Where the demo's pointer goes, in design px: it tugs a drop out of the player, then answers the call. */
const PATH: readonly [number, number, number][] = [
  [0, 940, 500], [1.5, 905, 490], [2.3, 800, 452], [2.75, 762, 437], [3.45, 782, 556], [3.8, 784, 558],
  [4.4, 900, 515], [5.6, 1000, 450], [6.45, ACCEPT.x + 2, 336], [6.9, ACCEPT.x + 4, 340], [7.5, 1010, 430],
  [8.7, 1060, 500], [10.1, 870, 520], [12, 850, 520], [14, 940, 500],
];
const PRESSES: readonly [number, number][] = [[2.8, 3.8], [6.6, 6.85]];

function guide(time: number): { x: number; y: number; down: boolean } {
  const t = ((time % LOOP) + LOOP) % LOOP;
  const last = PATH.length - 1;
  let k = 0;
  while (k < last - 1 && t >= PATH[k + 1]![0]) k++;
  // Catmull-Rom through the keys, wrapping round the loop.
  const at = (i: number) => PATH[((i % last) + last) % last]!;
  const [t1, x1, y1] = PATH[k]!, [t2, x2, y2] = PATH[k + 1]!;
  const [, x0, y0] = at(k - 1), [, x3, y3] = at(k + 2);
  const u = (t - t1) / (t2 - t1);
  const spline = (p0: number, p1: number, p2: number, p3: number) =>
    0.5 * (2 * p1 + (p2 - p0) * u + (2 * p0 - 5 * p1 + 4 * p2 - p3) * u * u + (3 * p1 - p0 - 3 * p2 + p3) * u * u * u);
  // From design px to the guide's 1280×720 stage px (see `placement`).
  return {
    x: 640 + (spline(x0, x1, x2, x3) - 640) * ZOOM,
    y: TOP + (spline(y0, y1, y2, y3) - TOP) * ZOOM,
    down: PRESSES.some(([from, to]) => t >= from && t < to),
  };
}

// ---------------------------------------------------------------- the effect

function reset(): void {
  previous = 0;
  now = 0;
  pill.place(PILL, 1);
  for (const drop of drops) {
    if (drop !== pill) { drop.place(HIDDEN, 0); drop.pinned = false; }
    drop.target.face = 0;
    drop.face.set(0);
  }
  neck.presence = 0;
  pull.presence = 0;
  for (const r of ripples) r.start = -100;
  hold.from = undefined; hold.pressed = undefined; hold.bulging = undefined; hold.attached = false; hold.returning = false; hold.recoil = 0;
  for (const g of groups) for (const item of g.items) { item.on = false; item.opacity.value = 0; item.transform.value = HIDE; }
}

function play(frame: Frame): void {
  const t = frame.time % LOOP;
  now = frame.time;
  const { left, top, scale } = placement(frame.width, frame.height, frame.unit);
  const pointer = { ...frame.pointer, x: (frame.pointer.x - left) / scale, y: (frame.pointer.y - top) / scale };
  batch(() => {
    events(t);
    directPill(t);
    directBody(t);
    directDecline(t);
    directAnswer(t);
    directTimer(t);
    touch(pointer, frame.dt);
    advance(drops, frame.dt);
    directNeck(t);
    showContent(t);
  });
  // A tremble runs through the pill before it lets go of a drop.
  const tremble = Math.sin(Math.PI * progress(fract((t + 0.45) / LOOP) * LOOP, 0, 0.6));
  upload(t, frame, pointer, Math.sin(TAU * 13 * t) * tremble);
  previous = t;
}

export const mercury: Effect = {
  id: "mercury",
  title: "Mercury",
  caption: "Bring the pointer close to the liquid, then press and pull a drop out of it.",
  background: "#040308",
  loop: LOOP,
  View: MercuryView,
  guide,
  enter: reset,
  frame: play,
};