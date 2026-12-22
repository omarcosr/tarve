// Tidal: a black hole, ray-traced along curved light paths in the scene's own WGSL, and a star you feed it.
// Press to make a star, let go and it falls, is torn into a stream, winds around the hole and is swallowed.
import type { Effect, StageSize } from "./stage";
import { DEBRIS, EXTENT, SPEED, STAR_RADIUS, Tidal } from "./tidal-physics";
import { STREAM_TEXELS, blackHole, resolveStream, splatStream } from "./tidal-shader";

const LOOP = 12;
const FOV = 40;
const DISTANCE = 24;
const ELEVATION = 0.15;
/** The star's orbital plane leans this far from the disk's toward the camera, so the stream is seen open, not edge-on. */
const TILT = (55 * Math.PI) / 180;
const STREAM_U = [1, 0, 0] as const;
const STREAM_V = [0, Math.sin(TILT), -Math.cos(TILT)] as const;
const STREAM_NORMAL = [0, Math.cos(TILT), Math.sin(TILT)] as const;

type Vec3 = [number, number, number];

const physics = new Tidal();
const debris = new Float32Array(DEBRIS * 4);
const view = {
  azimuth: 0,
  elevation: ELEVATION,
  clock: 0,
  pixel: (FOV * Math.PI) / 180 / 720,
  /** Seconds since the star was made: it is born in a flash. */
  starAge: 0,
  /** False until the first frame places the camera where the pointer puts it, so it does not glide in from nowhere. */
  placed: false,
};

function cameraPosition(): Vec3 {
  const { azimuth, elevation } = view;
  return [DISTANCE * Math.sin(azimuth) * Math.cos(elevation), DISTANCE * Math.sin(elevation), DISTANCE * Math.cos(azimuth) * Math.cos(elevation)];
}

const dot = (a: readonly number[], b: readonly number[]) => a[0]! * b[0]! + a[1]! * b[1]! + a[2]! * b[2]!;
const cross = (a: readonly number[], b: readonly number[]): Vec3 => [a[1]! * b[2]! - a[2]! * b[1]!, a[2]! * b[0]! - a[0]! * b[2]!, a[0]! * b[1]! - a[1]! * b[0]!];
const normalize = (a: readonly number[]): Vec3 => {
  const length = Math.hypot(a[0]!, a[1]!, a[2]!);
  return [a[0]! / length, a[1]! / length, a[2]! / length];
};

/** Where the pointer's line of sight meets the star's orbital plane, in that plane's coordinates. */
function pointerOnPlane(x: number, y: number, width: number, height: number): [number, number] {
  const eye = cameraPosition();
  const forward = normalize([-eye[0], -eye[1], -eye[2]]);
  const right = normalize(cross(forward, [0, 1, 0]));
  const up = cross(right, forward);
  const span = Math.tan((FOV * Math.PI) / 360);
  const sx = (x / width * 2 - 1) * span * (width / height);
  const sy = (1 - y / height * 2) * span;
  const ray = [0, 1, 2].map(i => forward[i]! + right[i]! * sx + up[i]! * sy);
  const facing = dot(ray, STREAM_NORMAL);
  const t = Math.abs(facing) > 1e-4 ? -dot(eye, STREAM_NORMAL) / facing : -1;
  const hit = t > 0 ? ray.map((value, i) => eye[i]! + value * t) : ray;
  return [dot(hit, STREAM_U), dot(hit, STREAM_V)];
}

function report(event: { message: string }): void {
  console.error(`tidal: ${event.message}`);
}

function TidalView(size: StageSize) {
  const eye = cameraPosition();
  const radius = physics.size > 0 ? STAR_RADIUS * easeOutBack(physics.size) : 0;
  const centre = [0, 1, 2].map(i => STREAM_U[i]! * physics.x + STREAM_V[i]! * physics.y);
  const along = radius > 0 ? normalize(centre) : [1, 0, 0];
  const flash = Math.exp(-view.starAge * 3.5);
  const glow = 1.1 + 3 * flash;
  const accretion = physics.accretion;
  return (
    <scene style={{ width: size.width, height: size.height }} background="#000000" msaa={1} bloom onError={report}>
      <camera position={eye} lookAt={[0, 0, 0]} fov={FOV} near={0.1} far={400} />
      <buffer name="tidalDebris" size={DEBRIS * 16} data={debris} onError={report} />
      <buffer name="tidalAccum" size={STREAM_TEXELS * STREAM_TEXELS * 12} dataType="u32" onError={report} />
      <texture name="tidalStream" size={[STREAM_TEXELS, STREAM_TEXELS]} format="rgba16float" onError={report} />
      <compute code={splatStream} workgroups={DEBRIS - 1} onError={report}
        uniforms={{ count: DEBRIS, extent: EXTENT, streaming: physics.streamAge >= 0 ? 1 : 0 }}
        bindings={{ debris: { buffer: "tidalDebris", type: "array<vec4<f32>>" }, accum: { buffer: "tidalAccum", access: "read_write", type: "array<atomic<u32>>" } }} />
      <compute code={resolveStream} workgroups={[STREAM_TEXELS / 8, STREAM_TEXELS / 8]} onError={report}
        uniforms={{ streaming: physics.streamAge >= 0 ? 1 : 0 }}
        bindings={{ accum: { buffer: "tidalAccum", access: "read_write", type: "array<atomic<u32>>" }, stream: { texture: "tidalStream", access: "write" } }} />
      <mesh geometry={{ type: "sphere", radius: 200 }} onError={report}
        material={{ side: "back", shader: { code: blackHole,
          uniforms: {
            clock: view.clock, flow: LOOP / 2, cycles: 2, spin: SPEED * 0.35, pixel: view.pixel,
            disk: [0.86, 1.7],
            ring: 0.9,
            star: [...centre, radius],
            starAxis: [...along, physics.stretch],
            starGlow: [glow, glow * 0.62, glow * 0.32, 2.4 + 3 * flash],
            streamU: [...STREAM_U, EXTENT],
            streamV: [...STREAM_V, physics.streamAge >= 0 ? 1 : 0],
            accretion: [accretion.flare, accretion.shockRadius, accretion.shockStrength, physics.streamAge],
            jet: [accretion.jet, accretion.jetLength],
          },
          bindings: { stream: { texture: "tidalStream" }, bilinear: { sampler: "linear" } } } }} />
    </scene>
  );
}

function easeOutBack(t: number): number {
  const s = 1.6;
  const u = t - 1;
  return 1 + u * u * ((s + 1) * u + s);
}

const smooth = (t: number) => t * t * (3 - 2 * t);
const clamp01 = (t: number) => Math.min(Math.max(t, 0), 1);

type Point = { x: number; y: number };
const REST: Point = { x: 1000, y: 455 };
const GRAB: Point = { x: 330, y: 215 };
const LET_GO: Point = { x: 372, y: 238 };
const DRIFT: Point = { x: 560, y: 170 };

function between(a: Point, b: Point, t: number): Point {
  const e = smooth(clamp01(t));
  return { x: a.x + (b.x - a.x) * e, y: a.y + (b.y - a.y) * e };
}

export const tidal: Effect = {
  id: "tidal",
  title: "Tidal",
  caption: "Press to make a star, let go to feed it to the hole; move to look around.",
  background: "#000000",
  loop: LOOP,
  ring: false,
  View: TidalView,
  guide: time => {
    const t = time % LOOP;
    if (t < 0.8) return between(REST, GRAB, t / 0.75);
    if (t < 1.9) return { ...between(GRAB, LET_GO, (t - 0.8) / 1.1), down: true };
    if (t < 5) return between(LET_GO, DRIFT, (t - 1.9) / 3.1);
    return between(DRIFT, REST, (t - 5) / 6);
  },
  enter() {
    physics.reset();
    debris.fill(0);
    view.azimuth = 0;
    view.elevation = ELEVATION;
    view.clock = 0;
    view.starAge = 0;
    view.placed = false;
  },
  frame(frame, app) {
    const { pointer, width, height, dt } = frame;
    const nx = Math.min(Math.max((pointer.x - width / 2) / (width / 2), -1), 1);
    const ny = Math.min(Math.max((pointer.y - height / 2) / (height / 2), -1), 1);
    const follow = view.placed ? 1 - Math.exp(-dt * 2.2) : 1;
    view.placed = true;
    view.azimuth += (-nx * 0.3 - view.azimuth) * follow;
    view.elevation += (ELEVATION - ny * 0.08 - view.elevation) * follow;
    view.clock = frame.time % LOOP;
    view.pixel = (FOV * Math.PI) / 180 / (height * frame.dpr);
    view.starAge += dt;

    const [x, y] = pointerOnPlane(pointer.x, pointer.y, width, height);
    if (pointer.pressed && physics.phase === "none") {
      physics.press(x, y);
      view.starAge = 0;
    } else if (pointer.down) {
      physics.hold(x, y);
    }
    if (pointer.released) physics.release();
    physics.step(dt);
    physics.write(debris);
    app.update();
  },
};
