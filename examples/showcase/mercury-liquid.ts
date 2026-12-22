/** How fast a spring pulls (rad/s) and how much it damps (1 settles without overshoot, lower wobbles). */
export interface Tuning { omega: number; zeta: number }

/** A damped spring on one number. */
export class Spring {
  velocity = 0;
  constructor(public value: number) {}

  set(value: number, velocity = 0): void {
    this.value = value;
    this.velocity = velocity;
  }

  step(target: number, { omega, zeta }: Tuning, dt: number): void {
    this.velocity += (omega * omega * (target - this.value) - 2 * zeta * omega * this.velocity) * dt;
    this.value += this.velocity * dt;
  }
}

/** A rounded box by its centre, in design px. */
export interface Shape { x: number; y: number; w: number; h: number; radius: number }

/** The nearest point of a shape's outline to a point, the outward normal there, and the signed distance to it. */
export interface Contact { distance: number; x: number; y: number; nx: number; ny: number }

export function contact(shape: Shape, px: number, py: number): Contact {
  const r = Math.max(0, Math.min(shape.radius, shape.w / 2, shape.h / 2));
  const dx = px - shape.x, dy = py - shape.y;
  const qx = Math.abs(dx) - (shape.w / 2 - r), qy = Math.abs(dy) - (shape.h / 2 - r);
  let nx: number, ny: number, distance: number;
  if (qx > 0 && qy > 0) {
    const length = Math.hypot(qx, qy);
    nx = qx / length; ny = qy / length; distance = length - r;
  } else if (qx > qy) {
    nx = 1; ny = 0; distance = qx - r;
  } else {
    nx = 0; ny = 1; distance = qy - r;
  }
  nx *= dx < 0 ? -1 : 1;
  ny *= dy < 0 ? -1 : 1;
  return { distance, x: px - nx * distance, y: py - ny * distance, nx, ny };
}

/** Floats per part of the liquid in the shader's buffer: two vec4. */
export const PART_FLOATS = 8;

/**
 * One rounded box of the liquid. Its centre, size, presence and face each follow a target on a
 * spring. Presence below 1 shrinks it into the surface it joins, as a drop being swallowed; face
 * turns its flat top from bright metal into the dark screen content sits on.
 */
export class Drop {
  readonly x: Spring;
  readonly y: Spring;
  readonly w: Spring;
  readonly h: Spring;
  readonly presence = new Spring(0);
  readonly face = new Spring(0);
  target: Shape & { presence: number; face: number };
  move: Tuning = { omega: 18, zeta: 0.7 };
  size: Tuning = { omega: 16, zeta: 0.4 };
  fade: Tuning = { omega: 14, zeta: 1 };
  /** Placed by hand each frame instead of following its target. */
  pinned = false;

  constructor(shape: Shape) {
    this.x = new Spring(shape.x);
    this.y = new Spring(shape.y);
    this.w = new Spring(shape.w);
    this.h = new Spring(shape.h);
    this.target = { ...shape, presence: 0, face: 0 };
  }

  /** Puts it at `shape` at rest, at `presence`, and aims it there. */
  place(shape: Shape, presence: number): void {
    this.x.set(shape.x); this.y.set(shape.y); this.w.set(shape.w); this.h.set(shape.h);
    this.presence.set(presence);
    this.target = { ...shape, presence, face: this.target.face };
  }

  aim(shape: Partial<Shape> & { presence?: number }): void {
    Object.assign(this.target, shape);
  }

  /** Throws it: adds to its velocities (px/s). */
  kick(push: { x?: number; y?: number; w?: number; h?: number }): void {
    this.x.velocity += push.x ?? 0;
    this.y.velocity += push.y ?? 0;
    this.w.velocity += push.w ?? 0;
    this.h.velocity += push.h ?? 0;
  }

  get visible(): boolean { return this.presence.value > 0.02 || this.target.presence > 0; }

  /** Where it is now, as a shape. */
  get shape(): Shape {
    return { x: this.x.value, y: this.y.value, w: Math.max(0, this.w.value), h: Math.max(0, this.h.value), radius: this.target.radius };
  }

  step(dt: number): void {
    if (!this.pinned) {
      this.x.step(this.target.x, this.move, dt);
      this.y.step(this.target.y, this.move, dt);
      this.w.step(this.target.w, this.size, dt);
      this.h.step(this.target.h, this.size, dt);
    }
    this.presence.step(this.target.presence, this.fade, dt);
    this.face.step(this.target.face, FACE, dt);
  }

  /** Writes it into the shader's buffer. Speed stretches it along the axis it travels, keeping its area. */
  write(data: Float32Array, at: number, extra: { w?: number; h?: number } = {}): void {
    let w = Math.max(0, this.w.value + (extra.w ?? 0)), h = Math.max(0, this.h.value + (extra.h ?? 0));
    // Small drops stretch the most, as surface tension holds a big body together.
    const give = 0.00042 * Math.min(1, 110 / Math.max(w, h, 1));
    const stretch = Math.max(-0.3, Math.min(0.3, give * (Math.abs(this.y.velocity) - Math.abs(this.x.velocity))));
    w /= 1 + stretch;
    h *= 1 + stretch;
    const presence = w < 1 || h < 1 ? 0 : clamp01(this.presence.value);
    data.set([this.x.value, this.y.value, w / 2, h / 2, Math.min(this.target.radius, w / 2, h / 2), presence, clamp01(this.face.value), 0], at);
  }
}

const FACE: Tuning = { omega: 13, zeta: 1 };
const clamp01 = (v: number) => Math.min(1, Math.max(0, v));

/** A thread of liquid between two points: a capsule, so a neck is round in any direction. */
export class Thread {
  ax = 0; ay = 0; bx = 0; by = 0; radius = 0; presence = 0;

  set(a: { x: number; y: number }, b: { x: number; y: number }, radius: number): void {
    this.ax = a.x; this.ay = a.y; this.bx = b.x; this.by = b.y;
    this.radius = radius;
    this.presence = 1;
  }

  write(data: Float32Array, at: number): void {
    data.set([this.ax, this.ay, this.bx, this.by, this.radius, this.radius > 0.3 ? this.presence : 0, 0, 1], at);
  }
}

/** Steps every drop by `dt` seconds in slices short enough for the stiffest spring to stay stable. */
export function advance(drops: readonly Drop[], dt: number): void {
  const slices = Math.max(1, Math.ceil(dt * 480));
  for (let slice = 0; slice < slices; slice++) for (const drop of drops) drop.step(dt / slices);
}
