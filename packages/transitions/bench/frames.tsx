/**
 * Frame times while a shared element flies, on a real window: the transitions example's last
 * photo (in its scrolled list) flies into its page and back, over and over, as the pages
 * cross-fade. Prints the native frame phases core keeps (`app.stats`) and the frames presented
 * per second, and fails when a frame's p95 misses a 60 Hz display's 16.7 ms.
 * `bun packages/transitions/bench/frames.tsx [cycles]` (needs `bun run build:native`).
 */
import { createApp } from "@tarve/core";
import { App, gallery, photos } from "../../../examples/transitions/transitions-view";

const cycles = Number(process.argv[2] ?? 10);
const FLIGHT_MS = 700;
const FRAME_BUDGET_MS = 1000 / 60;
const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

const renderer = process.env.TARVE_RENDERER === "cpu" ? "cpu" : "gpu";
const app = createApp(App, { renderer });
gallery.attach(app);
await app.ready;
let snapshot = await app.inspect();
for (let tries = 0; snapshot.frames === 0 && tries < 500; tries++) {
  await wait(10);
  snapshot = await app.inspect();
}
if (snapshot.frames === 0) throw new Error("the window presented no frame");
app.scrollTo("photo-list", { y: "end" });
await wait(500);
const last = photos.at(-1)!.id;

await app.stats({ reset: true });
const before = await app.inspect();
const started = performance.now();
for (let cycle = 0; cycle < cycles; cycle++) {
  gallery.push("photo", { id: last });
  await wait(FLIGHT_MS);
  gallery.pop();
  await wait(FLIGHT_MS);
}
const elapsed = performance.now() - started;
const after = await app.inspect();
const stats = await app.stats();
app.close();
await app.closed;

const phases = stats.native.phases;
if (!phases) throw new Error("no native frame phases");
const round = (value: number) => Math.round(value * 100) / 100;
const summary = Object.fromEntries((["frame", "layout", "paint", "present", "gpu"] as const)
  .map(name => [name, { p50: round(phases[name].p50), p95: round(phases[name].p95), p99: round(phases[name].p99), max: round(phases[name].max), count: phases[name].count }]));
const result = {
  renderer,
  cycles,
  presentedPerSecond: round((after.frames - before.frames) / (elapsed / 1000)),
  jsRenderP95: round(stats.js.render.p95),
  phases: summary,
};
console.log(JSON.stringify(result, null, 2));
if (phases.frame.p95 > FRAME_BUDGET_MS) {
  console.error(`frame p95 ${round(phases.frame.p95)} ms is over a 60 Hz frame (${round(FRAME_BUDGET_MS)} ms)`);
  process.exit(1);
}
