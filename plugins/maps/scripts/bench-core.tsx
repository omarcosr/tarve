// The measurement bench.tsx (desktop) and android-bench-app.tsx run: a map of `tiles` in a window,
// driven a step per frame as a drag and a pinch drive it, then the native frame phases and the JS
// work of each frame.
import { Window, createApp, createRef, type AppHandle, type PhaseSummary } from "@tarve/core";
import maps, { MapView, type MapController, type TileSource } from "../src/index";
import { project } from "../src/projection";

const DEADLINE_MS = 60_000;
/** The port android-bench-app.tsx asks for tiles on; android-bench.ts brings it to the host's. */
export const ANDROID_BENCH_PORT = 47821;

function percentiles(values: number[]): { p50: number; p95: number; p99: number; max: number } {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (q: number) => Math.round(sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))]! * 1000) / 1000;
  return { p50: at(0.5), p95: at(0.95), p99: at(0.99), max: at(1) };
}

const summary = (phase: PhaseSummary | undefined) => phase && { p50: phase.p50, p95: phase.p95, p99: phase.p99, max: phase.max, count: phase.count };

/** Runs `step(frame)` at the start of each of `count` frames; resolves with the ms each frame's step took and the frame intervals. */
function drive(app: AppHandle, count: number, step: (frame: number) => void): Promise<{ steps: number[]; intervals: number[] }> {
  const steps: number[] = [];
  const intervals: number[] = [];
  let last: number | undefined;
  return new Promise(resolve => {
    const frame = (time: number) => {
      if (last !== undefined) intervals.push(time - last);
      last = time;
      const start = performance.now();
      step(steps.length);
      steps.push(performance.now() - start);
      if (steps.length < count) app.requestAnimationFrame(frame);
      else resolve({ steps, intervals });
    };
    app.requestAnimationFrame(frame);
  });
}

/** `width`/`height`: the window's (a phone's window is its screen). */
export async function measureMap(tiles: TileSource, options: { frames: number; width?: number; height?: number }) {
  const map = createRef<MapController>();
  let loads = 0;
  const errors: string[] = [];
  let wake: (() => void) | undefined;
  const app = createApp(() => (
    <Window title="maps bench" width={options.width} height={options.height} resizable={false}>
      <MapView ref={map} tiles={tiles} center={[38.7223, -9.1393]} zoom={12} onTileLoad={() => { loads++; wake?.(); }}
        onTileError={event => errors.push(`${event.z}/${event.x}/${event.y}: ${event.message}`)} />
    </Window>
  ), { plugins: [maps] });
  await app.ready;
  const until = (label: string, predicate: () => boolean) => new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${label}: not within ${DEADLINE_MS} ms (${loads} tiles loaded; errors: ${errors.join("; ") || "none"})`)), DEADLINE_MS);
    wake = () => {
      if (!predicate()) return;
      clearTimeout(timer);
      wake = undefined;
      resolve();
    };
    wake();
  });
  const phase = async (name: string, step: (frame: number) => void) => {
    const before = await app.stats();
    const loadsBefore = loads;
    const driven = await drive(app, options.frames, step);
    const after = await app.stats();
    const phases = after.native.phases;
    return {
      phase: name,
      frames: options.frames,
      tileLoads: loads - loadsBefore,
      renders: after.js.update.count - before.js.update.count,
      frameIntervalMs: percentiles(driven.intervals),
      jsStepMs: percentiles(driven.steps),
      jsUpdateMs: summary(after.js.update),
      nativeFrameMs: summary(phases?.frame),
      layoutMs: summary(phases?.layout),
      paintMs: summary(phases?.paint),
      presentMs: summary(phases?.present),
      gpuMs: summary(phases?.gpu),
    };
  };
  try {
    await until("a first tile loads", () => loads >= 1);
    // Every tile the view covers, whatever the screen's size (laid out once a tile showed).
    const { bounds } = map.current!.view;
    const corner = (lat: number, lng: number) => project({ lat, lng }, 12);
    const [nw, se] = [corner(bounds.north, bounds.west), corner(bounds.south, bounds.east)];
    const covered = (Math.floor(se.x / 256) - Math.floor(nw.x / 256) + 1) * (Math.floor(se.y / 256) - Math.floor(nw.y / 256) + 1);
    await until(`the ${covered} tiles in view load`, () => loads >= covered);
    const results = [];
    // A drag: the map follows the pointer 6 px right and 3 px down a frame (360 px/s at 60 Hz).
    results.push(await phase("pan", () => map.current!.panBy(6, 3, { animate: false })));
    // A pinch: fractional zoom in and out around the centre, crossing tile levels both ways.
    results.push(await phase("zoom", frame => {
      map.current!.setView({ zoom: 12 + 2.5 * Math.sin((frame / options.frames) * 2 * Math.PI) }, { animate: false });
    }));
    const memory = (await app.stats()).native.memory?.current ?? null;
    return { tileLoads: loads, memory, results };
  } finally {
    app.close();
    await app.closed;
  }
}
