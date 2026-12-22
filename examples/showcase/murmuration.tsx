// Murmuration: tens of thousands of starlings at dusk, flown and drawn on the GPU (murmuration-gpu.ts).
// The flock folds and breathes across the sky, pours itself into a giant bird that beats its wings,
// writes a word, and lets it go again. The pointer is a hawk: the birds tear away from it, and a
// press is a dive that scatters them.
import { component, memo, rerender } from "@tarve/core";
import type { Effect, StageSize } from "./stage";
import { BIRDS, LOOP, flockData } from "./murmuration-shapes";
import { clearInk, drawHawk, paint, paintSky, sealSky, simulate } from "./murmuration-gpu";

const report = ({ message }: { message: string }) => console.error(`murmuration: ${message}`);

/** The picture plane is this many world units across and high, fitted inside the stage. */
const PLANE = [16, 9] as const;

/** The hawk's half wingspan, in world units. */
const HAWK_SPAN = 0.34;

/**
 * What the passes are told each frame: loop time, step, which flight this is, and the hawk: where
 * it is in world units with whether it dives and how hard the dive just struck (`hawk`), and how it
 * is drawn, in device pixels (`at`, `heading`, `stoop`).
 */
const live = {
  time: 0, dt: 0, flight: 0, dive: 0,
  hawk: [0, 40, 0, 0] as [number, number, number, number],
  at: [-1000, -1000] as [number, number], heading: Math.PI, stoop: 0,
  velocity: [0, 0] as [number, number],
};
let rerenderPasses: (() => void) | undefined;
let packed: Uint32Array | undefined;

const ink = { buffer: "flockInk", access: "read_write", type: "array<atomic<u32>>" } as const;
const flyBindings = {
  state: { buffer: "flockState", access: "read_write", type: "array<vec4<f32>>" },
  birds: { buffer: "flockBirds", type: "array<u32>" },
  ink,
} as const;
const inkBindings = { ink } as const;

/** The picture's buffers, the landscape painted once, and the surface showing it all: they change only with its size. */
const Picture = memo(function Picture({ width, height }: { width: number; height: number }) {
  packed ??= flockData();
  return <>
    <camera position={[0, 0, 5]} lookAt={[0, 0, 0]} />
    <buffer onError={report} name="flockBirds" data={packed} />
    <buffer onError={report} name="flockState" size={BIRDS * 48} />
    <buffer onError={report} name="flockInk" size={width * height * 4} dataType="u32" />
    <texture onError={report} name="flockSky" size={[width, height]} />
    <buffer onError={report} name="flockStamp" size={16} dataType="u32" />
    <compute onError={report} code={paintSky} workgroups={[Math.ceil(width / 16), Math.ceil(height / 16), 1]} uniforms={{ picture: [width, height] }}
      bindings={{ sky: { texture: "flockSky", access: "write" }, stamp: { buffer: "flockStamp", access: "read_write", type: "array<u32>" } }} />
    <compute onError={report} code={sealSky} workgroups={1} bindings={{ stamp: { buffer: "flockStamp", access: "read_write", type: "array<u32>" } }} />
    <mesh onError={report} geometry={{ type: "plane", size: [2, 2] }} rotation={[Math.PI / 2, 0, 0]}
      material={{ side: "double", shader: { code: paint, vertex: "cover_screen", uniforms: { picture: [width, height] },
        bindings: { ink: { buffer: "flockInk", type: "array<u32>" }, sky: { texture: "flockSky" } } } }} />
  </>;
});

/** The compute passes, rendered again each frame with the frame's uniforms. */
const Passes = component<{ width: number; height: number; scale: number }>(() => {
  rerenderPasses = rerender();
  return ({ width, height, scale }) => {
    const span = HAWK_SPAN * scale;
    const tile = Math.ceil((span * 2.6) / 8) * 8;
    return <>
      <compute onError={report} key="clear" code={clearInk} workgroups={Math.ceil((width * height) / 256)} bindings={inkBindings} />
      <compute onError={report} key="fly" code={simulate} workgroups={BIRDS / 64} bindings={flyBindings}
        uniforms={{ clock: [live.time, live.dt, live.flight, 0], view: [width, height, scale, 0], hawk: live.hawk }} />
      <compute onError={report} key="hawk" code={drawHawk} workgroups={[tile / 8, tile / 8, 1]} bindings={inkBindings}
        uniforms={{ at: live.at, pose: [live.heading, span, live.stoop, live.time], picture: [width, height], tile }} />
    </>;
  };
});

function Flock(size: StageSize) {
  const width = Math.max(1, Math.round(size.width * size.dpr));
  const height = Math.max(1, Math.round(size.height * size.dpr));
  return (
    <scene style={{ width: size.width, height: size.height }} background="#14182f" msaa={1} tonemapping={false} onError={report}>
      <Picture width={width} height={height} />
      <Passes width={width} height={height} scale={Math.min(width / PLANE[0], height / PLANE[1])} />
    </scene>
  );
}

/** The hawk's flight when no one is at the pointer, in design px: [loop seconds, x, y]. It waits off stage. */
const HAWK: readonly (readonly [number, number, number])[] = [
  [0, 1420, 150], [0.25, 1420, 150], [0.9, 1030, 220], [1.6, 700, 320], [2.3, 380, 250], [3, -140, 150],
  [5.4, -140, 460], [6.3, 190, 420], [7, 420, 270], [7.7, 780, -140],
  [9.4, 780, -140], [10.2, 700, 210], [10.75, 650, 300], [11.1, 656, 306], [11.8, 920, 150], [12.6, 1420, 150],
  [LOOP, 1420, 150],
];
/** The dive: the hawk's press, in loop seconds. */
const DIVE = [10.75, 11.1] as const;

function catmullRom(a: number, b: number, c: number, d: number, u: number): number {
  return b + 0.5 * u * (c - a + u * (2 * a - 5 * b + 4 * c - d + u * (3 * (b - c) + d - a)));
}

export const murmuration: Effect = {
  id: "murmuration",
  title: "Murmuration",
  caption: "You are the hawk: sweep through the flock, press to dive.",
  background: "#14182f",
  loop: LOOP,
  ring: false,
  View: size => <Flock {...size} />,
  guide: time => {
    const t = time % LOOP;
    let at = 0;
    while (at < HAWK.length - 2 && HAWK[at + 1]![0] <= t) at++;
    const a = HAWK[Math.max(at - 1, 0)]!;
    const b = HAWK[at]!;
    const c = HAWK[at + 1]!;
    const d = HAWK[Math.min(at + 2, HAWK.length - 1)]!;
    const u = (t - b[0]) / (c[0] - b[0]);
    return { x: catmullRom(a[1], b[1], c[1], d[1], u), y: catmullRom(a[2], b[2], c[2], d[2], u), down: t >= DIVE[0] && t < DIVE[1] };
  },
  enter: () => {
    live.time = 0;
    live.dt = 0;
    live.dive = 0;
    live.flight++;
    live.hawk = [0, 40, 0, 0];
    live.at = [-1000, -1000];
    live.velocity = [0, 0];
    live.heading = Math.PI;
    live.stoop = 0;
  },
  frame: ({ time, dt, width, height, dpr, pointer }) => {
    const unit = Math.min(width / PLANE[0], height / PLANE[1]);
    live.time = time % LOOP;
    live.dt = dt;
    live.dive = pointer.pressed ? 1 : live.dive * Math.exp(-dt * 5);
    live.hawk = [(pointer.x - width / 2) / unit, (height / 2 - pointer.y) / unit, pointer.down ? 1 : 0, live.dive];

    // The hawk faces the way it has been flying; holding still, it keeps its last heading.
    const x = pointer.x * dpr;
    const y = pointer.y * dpr;
    if (dt > 0 && live.at[0] > -1000) {
      const follow = 1 - Math.exp(-dt * 5);
      live.velocity = [
        live.velocity[0] + ((x - live.at[0]) / dt - live.velocity[0]) * follow,
        live.velocity[1] + ((y - live.at[1]) / dt - live.velocity[1]) * follow,
      ];
      if (Math.hypot(live.velocity[0], live.velocity[1]) > 60 * dpr) live.heading = Math.atan2(live.velocity[1], live.velocity[0]);
    }
    live.at = [x, y];
    live.stoop += ((pointer.down ? 1 : 0) - live.stoop) * (1 - Math.exp(-dt * 8));
    rerenderPasses?.();
  },
};
