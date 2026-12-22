// The star and its debris, in the plane the star orbits in. Lengths are in Schwarzschild radii (the horizon is
// r = 1), with the Paczyński–Wiita potential −M / (r − 1), which places the innermost stable orbit at r = 3 and
// the marginally bound one at r = 2, as around a real Schwarzschild hole, so a star skimming r ≈ 2.7 whirls.

const MASS = 0.5;
/** Physics time units per second of the show. */
export const SPEED = 15;
export const DEBRIS = 192;
export const STAR_RADIUS = 0.55;
/** Where the hole's tides win over the star's own gravity. */
export const TIDAL_RADIUS = 6;
export const PERICENTRE = 2.75;
/** The stream texture covers ±EXTENT in both plane axes. */
export const EXTENT = 16;
const ORBIT_ENERGY = -0.01;
/** The velocity spread along the orbit the disruption gives the debris (exaggerated, so the stream unwinds in seconds). */
const KICK = 0.03;
const SWALLOW = 1.2;

export type StarPhase = "none" | "held" | "falling";

export interface Accretion {
  /** Brightening of the disk, 0 at rest. */
  flare: number;
  /** Radius of the shock front running out along the disk, and its strength (0: none). */
  shockRadius: number;
  shockStrength: number;
  /** The brief jets fired along the spin axis at the swallow: strength (0: none) and how far they reach. */
  jet: number;
  jetLength: number;
}

export class Tidal {
  phase: StarPhase = "none";
  x = 0;
  y = 0;
  vx = 0;
  vy = 0;
  /** 0 → 1 as the star condenses, back to 0 when it is torn. */
  size = 0;
  private targetX = 0;
  private targetY = 0;
  private torn = 0;

  readonly px = new Float64Array(DEBRIS);
  readonly py = new Float64Array(DEBRIS);
  readonly vxs = new Float64Array(DEBRIS);
  readonly vys = new Float64Array(DEBRIS);
  /** Each particle's brightness: 0 once swallowed or gone. */
  readonly light = new Float64Array(DEBRIS);
  /** Seconds since the star was torn apart; negative when there is no stream. */
  streamAge = -1;
  private fading = 0;
  private swallowed = 0;
  private shocked = false;
  readonly accretion: Accretion = { flare: 0, shockRadius: 0, shockStrength: 0, jet: 0, jetLength: 0 };

  reset(): void {
    this.phase = "none";
    this.size = 0;
    this.torn = 0;
    this.light.fill(0);
    this.streamAge = -1;
    this.fading = 0;
    this.swallowed = 0;
    this.shocked = false;
    this.accretion.flare = 0;
    this.accretion.shockRadius = 0;
    this.accretion.shockStrength = 0;
    this.accretion.jet = 0;
    this.accretion.jetLength = 0;
  }

  /** A press: a star condenses there, unless one is already falling. */
  press(x: number, y: number): void {
    if (this.phase !== "none") return;
    this.phase = "held";
    [this.x, this.y] = clampToReach(x, y);
    this.targetX = this.x;
    this.targetY = this.y;
    this.size = 0;
    this.torn = 0;
  }

  hold(x: number, y: number): void {
    [this.targetX, this.targetY] = clampToReach(x, y);
  }

  /** Lets the star go on a near-parabolic orbit whose pericentre lies inside the tidal radius, turning with the disk. */
  release(): void {
    if (this.phase !== "held") return;
    this.phase = "falling";
    const r = Math.hypot(this.x, this.y);
    const speed = Math.sqrt(2 * (ORBIT_ENERGY + MASS / (r - 1)));
    const momentum = PERICENTRE * Math.sqrt(2 * (ORBIT_ENERGY + MASS / (PERICENTRE - 1)));
    const tangential = momentum / r;
    const radial = -Math.sqrt(Math.max(speed * speed - tangential * tangential, 0));
    const ux = this.x / r;
    const uy = this.y / r;
    this.vx = ux * radial - uy * tangential;
    this.vy = uy * radial + ux * tangential;
    if (this.streamAge >= 0) this.fading = 1;
  }

  /** How far the falling star is drawn out along the line to the hole: 1 round, more as the tides grow. */
  get stretch(): number {
    if (this.phase !== "falling") return 1;
    const r = Math.hypot(this.x, this.y);
    return 1 + 1.4 * smoothstep(TIDAL_RADIUS * 1.8, TIDAL_RADIUS, r) ** 2 + this.torn * 2;
  }

  step(dt: number): void {
    if (this.phase === "held") {
      const ease = 1 - Math.exp(-dt * 10);
      this.x += (this.targetX - this.x) * ease;
      this.y += (this.targetY - this.y) * ease;
      this.size = Math.min(1, this.size + dt / 0.45);
    } else if (this.phase === "falling") {
      const state = [this.x, this.y, this.vx, this.vy] as [number, number, number, number];
      advance(state, dt * SPEED);
      [this.x, this.y, this.vx, this.vy] = state;
      if (Math.hypot(this.x, this.y) < TIDAL_RADIUS && this.torn === 0) this.tear();
      if (this.torn > 0) {
        this.torn = Math.min(1, this.torn + dt / 0.35);
        this.size = 1 - this.torn;
        if (this.torn >= 1) this.phase = "none";
      }
    }
    this.stepStream(dt);
    const accretion = this.accretion;
    accretion.flare *= Math.exp(-dt / 0.9);
    if (accretion.shockStrength > 0) {
      accretion.shockRadius += dt * 9 / Math.sqrt(accretion.shockRadius);
      accretion.shockStrength *= Math.exp(-dt / 1.3);
      if (accretion.shockStrength < 0.002) accretion.shockStrength = 0;
    }
    if (accretion.jet > 0) {
      accretion.jetLength += dt * 45;
      accretion.jet *= Math.exp(-dt / 0.35);
      if (accretion.jet < 0.002) accretion.jet = 0;
    }
  }

  private tear(): void {
    this.torn = 1e-6;
    this.streamAge = 0;
    this.fading = 0;
    this.swallowed = 0;
    this.shocked = false;
    const r = Math.hypot(this.x, this.y);
    const ux = this.x / r;
    const uy = this.y / r;
    const speed = Math.hypot(this.vx, this.vy);
    const tx = this.vx / speed;
    const ty = this.vy / speed;
    const length = STAR_RADIUS * 1.6;
    for (let i = 0; i < DEBRIS; i++) {
      // The side nearer the hole is the more bound: it leads, the far side lags and may escape. Each piece keeps the
      // star's angular momentum, so all of them swing through about the same pericentre.
      const u = (i / (DEBRIS - 1)) * 2 - 1;
      const share = r / (r + u * length);
      this.px[i] = this.x + ux * u * length;
      this.py[i] = this.y + uy * u * length;
      this.vxs[i] = (this.vx + tx * u * KICK * speed) * share;
      this.vys[i] = (this.vy + ty * u * KICK * speed) * share;
      this.light[i] = 1;
    }
  }

  private stepStream(dt: number): void {
    if (this.streamAge < 0) return;
    this.streamAge += dt;
    const state: [number, number, number, number] = [0, 0, 0, 0];
    // Viscosity, switched on after the first pericentre passage, circularises the bound debris, which then spirals in.
    const drag = 0.15 * smoothstep(0.8, 2.2, this.streamAge);
    const inflow = 0.05 + 0.3 * smoothstep(1.5, 3, this.streamAge);
    let alive = 0;
    let eaten = 0;
    for (let i = 0; i < DEBRIS; i++) {
      if (this.light[i] <= 0) continue;
      state[0] = this.px[i]!;
      state[1] = this.py[i]!;
      state[2] = this.vxs[i]!;
      state[3] = this.vys[i]!;
      const r0 = Math.hypot(state[0], state[1]);
      const energy = 0.5 * (state[2] * state[2] + state[3] * state[3]) - MASS / (r0 - 1);
      advance(state, dt * SPEED, energy < 0 ? drag : 0, inflow);
      this.px[i] = state[0];
      this.py[i] = state[1];
      this.vxs[i] = state[2];
      this.vys[i] = state[3];
      const r = Math.hypot(state[0], state[1]);
      if (r < SWALLOW) {
        this.light[i] = 0;
        eaten++;
        continue;
      }
      const light = 1 - smoothstep(EXTENT * 0.6, EXTENT * 0.95, r);
      this.light[i] = light;
      if (light <= 0) continue;
      alive++;
    }
    if (this.fading > 0) {
      this.fading = Math.max(0, this.fading - dt / 0.8);
      for (let i = 0; i < DEBRIS; i++) this.light[i]! *= this.fading;
    }
    this.swallowed += eaten;
    this.accretion.flare += eaten * 0.03;
    if (!this.shocked && this.swallowed > DEBRIS * 0.3) {
      this.shocked = true;
      this.accretion.shockRadius = 2.5;
      this.accretion.shockStrength = 1;
      this.accretion.jet = 1;
      this.accretion.jetLength = 2;
    }
    if (alive === 0) this.streamAge = -1;
  }

  /** The debris as `vec4`s for the GPU: x, y, width and brightness (0: no stream through it). */
  write(out: Float32Array): void {
    const age = Math.max(this.streamAge, 0);
    const width = 0.05 + 0.4 * Math.exp(-age * 2.2);
    const clumping = smoothstep(0.3, 1.5, age);
    for (let i = 0; i < DEBRIS; i++) {
      // As it is drawn out the stream swells and pinches along its length, as clumps of the star's gas do.
      const swell = 0.5 + 0.5 * Math.sin(i * 0.19 + 2.0 * Math.sin(i * 0.053));
      out[i * 4] = this.px[i]!;
      out[i * 4 + 1] = this.py[i]!;
      out[i * 4 + 2] = width * (1 + clumping * (1.1 * swell * swell - 0.55));
      out[i * 4 + 3] = this.streamAge < 0 ? 0 : this.light[i]!;
    }
  }
}

function clampToReach(x: number, y: number): [number, number] {
  const r = Math.hypot(x, y) || 1;
  const clamped = Math.min(Math.max(r, 8), 13);
  return [x / r * clamped, y / r * clamped];
}

function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = Math.min(Math.max((x - edge0) / (edge1 - edge0), 0), 1);
  return t * t * (3 - 2 * t);
}

function circularSpeed(r: number): number {
  return Math.sqrt(MASS * r) / (r - 1);
}

/** Advances [x, y, vx, vy] by `time` in steps that shrink near the hole; `drag` pulls toward a slowly decaying circular orbit. */
function advance(state: [number, number, number, number], time: number, drag = 0, inflow = 0): void {
  let left = time;
  while (left > 0) {
    const r = Math.hypot(state[0], state[1]);
    if (r < SWALLOW) return;
    const h = Math.min(left, 0.04 * r * Math.sqrt(r));
    left -= h;
    // Kick–drift–kick leapfrog.
    kick(state, h / 2, drag, inflow);
    state[0] += state[2] * h;
    state[1] += state[3] * h;
    kick(state, h / 2, drag, inflow);
  }
}

function kick(state: [number, number, number, number], h: number, drag: number, inflow: number): void {
  const [x, y] = state;
  const r = Math.hypot(x, y);
  const pull = MASS / ((r - 1) * (r - 1) * r);
  state[2] -= x * pull * h;
  state[3] -= y * pull * h;
  if (drag > 0) {
    const ux = x / r;
    const uy = y / r;
    const spin = Math.sign(x * state[3] - y * state[2]) || 1;
    const circular = circularSpeed(Math.max(r, 3.05));
    const tx = -uy * spin * circular - ux * inflow * circular;
    const ty = ux * spin * circular - uy * inflow * circular;
    const k = Math.min(drag * h, 1);
    state[2] += (tx - state[2]) * k;
    state[3] += (ty - state[3]) * k;
  }
}
