// Portal: a collectible card with a world inside it. The card leans towards the pointer on springs
// and its window looks into a ray-traced sea at dusk, with true parallax as it turns; a press
// turns it over, and its other face is the same sea seven hours later, glowing, which rises,
// brims over the frame and throws the lighthouse's beam out into the room.
import { component, onCleanup, rerender } from "@tarve/core";
import { lettering, type Line } from "./portal-font";
import { BEAM_DIP, CAMERA, EYE_HEIGHT, LAMP, LIFT, LOOP, RISE, STATE_SLOTS, WINDOW, ZOOM, shader } from "./portal-shader";
import type { Effect, Frame } from "./stage";

type Vec3 = [number, number, number];
/** Row-major. */
type Mat3 = [Vec3, Vec3, Vec3];

const BACKGROUND = "#030304";
/** Seconds the lighthouse takes to turn once, and when its beam first sweeps across the eye. */
const BEAM_PERIOD = 7;
const BEAM_AT_EYE = 0.6;
/** The card leans its face up towards the camera when the pointer rests in the middle. */
const REST_PITCH = -0.1;
const LEAN_YAW = 0.36;
const LEAN_PITCH = 0.22;
const PHYSICS_STEP = 1 / 240;
const POUR_FROM = 0.02;

const plate = (face: 0 | 1, top: [string, string], subtitle: string, note: string): Line[] => {
  const common = { face } as const;
  return [
    { ...common, text: top[0], x: -WINDOW.halfWidth, y: 0.414, size: 0.022, align: "left", tracking: 0.38, weight: 0.09 },
    { ...common, text: top[1], x: WINDOW.halfWidth, y: 0.414, size: 0.022, align: "right", tracking: 0.25, weight: 0.09 },
    { ...common, text: "THE LAST LIGHTHOUSE", x: 0, y: -0.32, size: 0.03, align: "center", tracking: 0.34, weight: 0.075 },
    { ...common, text: subtitle, x: 0, y: -0.385, size: 0.0135, align: "center", tracking: 0.32, weight: 0.075 },
    { ...common, text: note, x: 0, y: -0.418, size: 0.0135, align: "center", tracking: 0.32, weight: 0.075 },
  ];
};

const LETTERING = lettering([
  ...plate(0, ["DUSK", "19:42"], "SEA OF HOURS · CARD 07 / 12", "ONE FLASH EVERY SEVEN SECONDS"),
  ...plate(1, ["NIGHT", "02:42"], "THE SAME SEA · SEVEN HOURS LATER", "BIOLUMINESCENT TIDE"),
]);
const FLOATS = STATE_SLOTS * 4 + LETTERING.length;

const state = {
  yaw: 0, yawSpeed: 0,
  pitch: REST_PITCH, pitchSpeed: 0,
  /** Radians the card has turned over, chasing `flips` half turns. */
  flip: 0, flipSpeed: 0, flips: 0,
  /** Seconds the night face has been towards the camera. */
  nightFor: 0,
  /** How far the night sea has risen out of the card, 0 to 1. */
  spill: 0,
  /** Seconds the sea has been over the window's lip: it times the rivulets and drops. */
  pour: 0,
  debt: 0,
};
let gpu = new Float32Array(FLOATS);
let refresh: (() => void) | undefined;

function reset(): void {
  Object.assign(state, { yaw: 0, yawSpeed: 0, pitch: REST_PITCH, pitchSpeed: 0, flip: 0, flipSpeed: 0, flips: 0, nightFor: 0, spill: 0, pour: 0, debt: 0 });
  gpu = new Float32Array(FLOATS);
}

const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));
const smoothstep = (low: number, high: number, x: number) => {
  const t = clamp((x - low) / (high - low), 0, 1);
  return t * t * (3 - 2 * t);
};
const wrap = (value: number, length: number) => ((value % length) + length) % length;
const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const normalize = (a: Vec3): Vec3 => {
  const l = Math.hypot(...a);
  return [a[0] / l, a[1] / l, a[2] / l];
};
const rotateY = (a: number): Mat3 => [[Math.cos(a), 0, Math.sin(a)], [0, 1, 0], [-Math.sin(a), 0, Math.cos(a)]];
const rotateX = (a: number): Mat3 => [[1, 0, 0], [0, Math.cos(a), -Math.sin(a)], [0, Math.sin(a), Math.cos(a)]];
const multiply = (a: Mat3, b: Mat3): Mat3 =>
  a.map(row => [0, 1, 2].map(j => row[0] * b[0][j] + row[1] * b[1][j] + row[2] * b[2][j])) as Mat3;
const apply = (m: Mat3, v: Vec3): Vec3 => [dot(m[0], v), dot(m[1], v), dot(m[2], v)];
const applyTransposed = (m: Mat3, v: Vec3): Vec3 => [
  m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2],
  m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2],
  m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2],
];
const column = (m: Mat3, j: number): Vec3 => [m[0][j], m[1][j], m[2][j]];
/** A world direction as the card's window maps it back to the glass: the inverse of the shader's magnification. */
const toGlass = (d: Vec3): Vec3 => normalize([d[0] / ZOOM, (d[1] + d[2] * LIFT) / ZOOM, d[2]]);

function integrate(frame: Frame): void {
  const { pointer, width, height } = frame;
  const reach = Math.min(width, height) / 2;
  const across = clamp((pointer.x - width / 2) / reach, -1.5, 1.5);
  const up = clamp((height / 2 - pointer.y) / reach, -1.5, 1.5);
  const yawTarget = across * LEAN_YAW;
  const pitchTarget = REST_PITCH - up * LEAN_PITCH;
  if (pointer.pressed) state.flips += 1;
  state.debt += frame.dt;
  while (state.debt >= PHYSICS_STEP) {
    const h = PHYSICS_STEP;
    state.debt -= h;
    state.yawSpeed += ((yawTarget - state.yaw) * 60 - state.yawSpeed * 7) * h;
    state.pitchSpeed += ((pitchTarget - state.pitch) * 60 - state.pitchSpeed * 7) * h;
    state.flipSpeed += ((state.flips * Math.PI - state.flip) * 42 - state.flipSpeed * 8.5) * h;
    state.yaw += state.yawSpeed * h;
    state.pitch += state.pitchSpeed * h;
    state.flip += state.flipSpeed * h;
  }
  // A whole turn looks like none: keep the numbers small.
  if (state.flips >= 2 && state.flip > 1.5 * Math.PI) {
    state.flips -= 2;
    state.flip -= 2 * Math.PI;
  }
}

function frame(frame: Frame): void {
  integrate(frame);
  const phase = wrap(frame.time, LOOP);
  const idleYaw = 0.035 * Math.sin((2 * Math.PI * phase) / LOOP);
  const idlePitch = 0.02 * Math.sin((4 * Math.PI * phase) / LOOP + 1);
  const card = multiply(multiply(rotateY(state.yaw + idleYaw), rotateX(state.pitch + idlePitch)), rotateY(state.flip));
  const position: Vec3 = [0, 0.014 * Math.sin((4 * Math.PI * phase) / LOOP), 0.2 * Math.abs(Math.sin(state.flip))];
  const toCamera = normalize([CAMERA[0] - position[0], CAMERA[1] - position[1], CAMERA[2] - position[2]]);
  const night = dot(column(card, 2), toCamera) < 0;

  state.nightFor = night ? state.nightFor + frame.dt : 0;
  const rise = smoothstep(1, 2, state.nightFor) * (1 - smoothstep(5.6, 7, state.nightFor));
  state.spill += (rise - state.spill) * (1 - Math.exp(-frame.dt * 2.5));
  state.pour = state.spill > POUR_FROM ? state.pour + frame.dt : 0;

  // The beam, in the world and as it leaves the window into the room.
  const beamAngle = (2 * Math.PI * (phase - BEAM_AT_EYE)) / BEAM_PERIOD + Math.atan2(-LAMP[0], -LAMP[2]);
  const beam = normalize([Math.sin(beamAngle), BEAM_DIP, Math.cos(beamAngle)]);
  const eye = EYE_HEIGHT - (night ? RISE * state.spill : 0);
  const fromLamp = normalize([-LAMP[0], eye - LAMP[1], -LAMP[2]]);
  const worldFlash = Math.max(dot(beam, fromLamp), 0) ** 24;
  const face: Mat3 = night ? multiply(card, rotateY(Math.PI)) : card;
  const camera = applyTransposed(face, [CAMERA[0] - position[0], CAMERA[1] - position[1], CAMERA[2] - position[2]]);
  const lamp = toGlass([LAMP[0], LAMP[1] - eye, LAMP[2]]);
  const reachGlass = -camera[2] / lamp[2];
  // Where the lamp shows on the glass, kept inside the window: the beam leaves through the glass.
  const inset = 0.03;
  const onGlass: Vec3 = [
    clamp(camera[0] + lamp[0] * reachGlass, WINDOW.x - WINDOW.halfWidth + inset, WINDOW.x + WINDOW.halfWidth - inset),
    clamp(camera[1] + lamp[1] * reachGlass, WINDOW.y - WINDOW.halfHeight + inset, WINDOW.y + WINDOW.halfHeight - inset),
    0,
  ];
  const beamOnGlass = toGlass(beam);
  const outward = night ? state.spill * smoothstep(0, 0.35, beamOnGlass[2]) : 0;
  const origin = apply(face, onGlass).map((c, i) => c + position[i]!) as Vec3;
  const direction = apply(face, beamOnGlass);
  const toEye = normalize([CAMERA[0] - origin[0], CAMERA[1] - origin[1], CAMERA[2] - origin[2]]);
  const flash = worldFlash * (night ? 0.6 : 0.4) + outward * Math.max(dot(direction, toEye), 0) ** 30;

  const data = new Float32Array(FLOATS);
  data.set([
    frame.width, frame.height, frame.dpr, phase,
    ...column(card, 0), state.spill,
    ...column(card, 1), state.pour,
    ...column(card, 2), beamAngle,
    ...position, outward,
    ...origin, 0,
    ...direction, flash,
  ]);
  data.set(LETTERING, STATE_SLOTS * 4);
  gpu = data;
  refresh?.();
}

const report = ({ message }: { message: string }) => console.error(`portal: ${message}`);
const material = {
  side: "double",
  shader: { code: shader, vertex: "full_screen", bindings: { portal: { buffer: "portalState", type: "array<vec4<f32>>" } } },
} as const;

const Card = component<{ width: number; height: number }>(() => {
  refresh = rerender();
  onCleanup(() => { refresh = undefined; });
  return ({ width, height }) => (
    <scene style={{ width, height }} background={BACKGROUND} msaa={1} tonemapping={false} onError={report}>
      <camera position={[0, 0, 3]} lookAt={[0, 0, 0]} />
      <buffer name="portalState" size={FLOATS * 4} data={gpu} onError={report} />
      <mesh geometry={{ type: "plane", size: [2, 2] }} rotation={[Math.PI / 2, 0, 0]} material={material} onError={report} />
    </scene>
  );
});

/**
 * The demo's pointer: [seconds, x, y] in design px, closed (the last key is the first). It rests
 * at the loop's seam so the card's springs are still there, and stays near the middle through the
 * climax so the beam comes out at the viewer.
 */
const PATH: readonly (readonly [number, number, number])[] = [
  [0, 640, 360], [0.9, 640, 360], [2.2, 430, 400], [3.4, 900, 440], [4.3, 700, 330], [4.6, 700, 330],
  [5.6, 560, 300], [7.0, 680, 360], [8.6, 610, 340], [9.9, 540, 320], [10.1, 540, 320], [11.2, 900, 270],
  [12.2, 640, 360], [LOOP, 640, 360],
];
const PRESSES = [[4.3, 4.5], [9.9, 10.1]] as const;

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
  return { x: hermite(x1, mx1, x2, mx2), y: hermite(y1, my1, y2, my2), down: PRESSES.some(([from, to]) => t >= from && t < to) };
}

export const portal: Effect = {
  id: "portal",
  title: "Portal",
  caption: "Move to tilt the card and look round inside it; press to turn it over.",
  background: BACKGROUND,
  loop: LOOP,
  ring: false,
  View: ({ width, height }) => <Card width={width} height={height} />,
  guide,
  enter: reset,
  frame,
};
