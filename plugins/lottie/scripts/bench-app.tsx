// What an animation costs: an app showing each scenario for a few seconds and counting the frames
// drawn, after the native rasterizer's per-frame time with no app around it. It logs
// `tarve-lottie-bench-begin {json}` when a scenario's measured span starts, `tarve-lottie-bench
// {json}` when it ends and `tarve-lottie-bench-done` at the end, then closes. The process's CPU
// time (every thread: JS, the native renderer, the plugin's rasterizer) and GPU are sampled from
// outside, the same way on every runtime: scripts/bench.ts on the Windows desktop,
// scripts/bench-android.ts on Android.
import { Column, Row, Text, Window, createApp } from "@tarve/core";
import lottie, { Lottie, LottieAnimation, openLottie } from "@tarve/plugin-lottie";
import busy from "../fixtures/busy.json" with { type: "json" };
import gradientTrim from "../fixtures/gradient-trim.json" with { type: "json" };
import mattePrecomp from "../fixtures/matte-precomp.json" with { type: "json" };
import repeater from "../fixtures/repeater.json" with { type: "json" };
import shapes from "../fixtures/shapes.json" with { type: "json" };

const ANIMATIONS: Record<string, object> = { shapes, "gradient-trim": gradientTrim, "matte-precomp": mattePrecomp, repeater, busy };
/** Box side in CSS px. */
const SIZE = 300;
const SECONDS = 5;

/** `side`: the box side in device px instead of SIZE CSS px. */
interface Scenario { name: string; animation?: string; count: number; playing: boolean; ticks?: boolean; side?: number }
const SCENARIOS: Scenario[] = [
  { name: "empty", count: 0, playing: false },
  // No animation: a line of text changing 30 times a second, the core's own cost of a frame.
  { name: "core-text-30", count: 0, playing: false, ticks: true },
  { name: "busy-paused", animation: "busy", count: 1, playing: false },
  ...Object.keys(ANIMATIONS).map(animation => ({ name: animation, animation, count: 1, playing: true })),
  { name: "busy-x4", animation: "busy", count: 4, playing: true },
  ...Object.keys(ANIMATIONS).map(animation => ({ name: `${animation}@400`, animation, count: 1, playing: true, side: 400 })),
];

let current: Scenario | undefined;
let frames = 0;
let tick = 0;
let scale = 1;

function Bench() {
  const scenario = current;
  const size = scenario?.side ? scenario.side / scale : SIZE;
  return (
    <Window title="Lottie bench" width={1320} height={460}>
      <Column padding={10} gap={6}>
        <Text size={12}>{scenario ? `${scenario.name}${scenario.ticks ? ` ${tick}` : ""}` : "starting"}</Text>
        <Row gap={10}>
          {scenario?.animation ? Array.from({ length: scenario.count }, (_, index) => (
            <Lottie key={`${scenario.name}-${index}`} src={ANIMATIONS[scenario.animation!]!} width={size} height={size} autoplay={scenario.playing} loop onFrame={() => drawn(index)} />
          )) : []}
        </Row>
      </Column>
    </Window>
  );
}

const app = createApp(Bench, { plugins: [lottie] });
await app.ready;
const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

// The rasterizer alone, at the device size of a SIZE box on this window.
const { renderer, width, height, ...inspected } = await app.inspect() as { scale: number; renderer?: string; width: number; height: number };
scale = inspected.scale;
const side = Math.round(SIZE * scale);
const raster: Record<string, { p50: number; p95: number }> = {};
for (const [name, json] of Object.entries(ANIMATIONS)) {
  const animation = openLottie(new TextEncoder().encode(JSON.stringify(json)), { app });
  const out = new Uint8Array(side * side * 4);
  const times: number[] = [];
  for (let frame = animation.info.first; frame < animation.info.end; frame++) {
    const start = performance.now();
    animation.render(frame, side, side, "contain", out);
    times.push(performance.now() - start);
  }
  animation.close();
  times.sort((a, b) => a - b);
  raster[name] = { p50: times[Math.floor(times.length * 0.5)]!, p95: times[Math.floor(times.length * 0.95)]! };
}
console.log(`tarve-lottie-bench ${JSON.stringify({ raster, side, scale, renderer, window: [Math.round(width * scale), Math.round(height * scale)] })}`);

// Where a frame's time goes on the JS thread: `present` (the native library drawing the frame and
// handing it to the surface), and the time between two frames drawn by the same animation.
const spans: Record<"present" | "interval", number[]> = { present: [], interval: [] };
let profiling = false;
const present = LottieAnimation.prototype.present;
LottieAnimation.prototype.present = function (this: LottieAnimation, ...args: Parameters<typeof present>) {
  const start = performance.now();
  try {
    return present.apply(this, args);
  } finally {
    if (profiling) spans.present.push(performance.now() - start);
  }
};
const lastDrawn = new Map<number, number>();
function drawn(index: number): void {
  frames++;
  const now = performance.now(), last = lastDrawn.get(index);
  if (profiling && last !== undefined) spans.interval.push(now - last);
  lastDrawn.set(index, now);
}
const summary = (values: number[]) => {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (q: number) => Math.round((sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * q))] ?? 0) * 100) / 100;
  return { count: sorted.length, p50: at(0.5), p95: at(0.95) };
};

const perSecond = (count: number, elapsed: number) => Math.round((count / elapsed) * 10000) / 10;
for (const scenario of SCENARIOS) {
  current = scenario;
  const ticking = scenario.ticks ? setInterval(() => {
    tick++;
    drawn(0);
    app.update();
  }, 1000 / 30) : undefined;
  app.update();
  // Settle: the library and the first frames.
  await wait(1500);
  const presented = (await app.inspect()).frames;
  frames = 0;
  for (const values of Object.values(spans)) values.length = 0;
  lastDrawn.clear();
  await app.stats({ reset: true });
  profiling = true;
  const start = performance.now(), startedAt = Date.now();
  console.log(`tarve-lottie-bench-begin ${JSON.stringify({ scenario: scenario.name, startedAt })}`);
  await wait(SECONDS * 1000);
  const elapsed = performance.now() - start, endedAt = Date.now();
  profiling = false;
  const count = frames;
  const shown = (await app.inspect()).frames - presented;
  const { js, native } = await app.stats();
  const phases = native.phases && Object.fromEntries(Object.entries(native.phases).filter(([, phase]) => phase.count).map(([name, phase]) => [name, { count: phase.count, p50: phase.p50, p95: phase.p95 }]));
  console.log(`tarve-lottie-bench ${JSON.stringify({
    scenario: scenario.name, startedAt, endedAt, seconds: Math.round(elapsed) / 1000,
    framesPerSecond: perSecond(count, elapsed),
    presentedPerSecond: perSecond(shown, performance.now() - start),
    profile: { ...Object.fromEntries(Object.entries(spans).filter(([, values]) => values.length).map(([name, values]) => [name, summary(values)])), native: phases, heapUsedMb: js.heapUsedMb },
  })}`);
  clearInterval(ticking);
}
console.log("tarve-lottie-bench-done");
app.close();
await app.closed;
