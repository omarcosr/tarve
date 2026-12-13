// Stress test for the native 3D renderer: N cubes (10,000 by default) in one GPU-instanced
// <instances> node, the grid turned natively by `spin` (no JS per frame). Hover and click pick
// single cubes; −/+ change the count while the meter shows the presented frame rate and the
// median native frame phases (`app.stats()`), so you can push the count until it drops.
// Start count: `bun instancing/instancing.tsx 50000`.
import { createApp } from "@tarve/core";
import { InstancingView, setCount, showReading, state } from "./instancing-view";

setCount(Number(process.argv[2] ?? 10_000));
const app = createApp(() => <InstancingView />);
await app.ready;

const meter = setInterval(async () => {
  const snapshot = await app.inspect().catch(() => undefined);
  if (snapshot) state.fps = snapshot.fps;
  state.history = [...state.history.slice(-39), state.fps];
  // Native frame phases (median ms over the last half second): where a frame's time goes.
  const phases = (await app.stats({ reset: true }).catch(() => undefined))?.native.phases;
  const median = phases ? (["apply", "layout", "scene", "paint", "present"] as const).map(name => `${name} ${phases[name].p50}`).join("  ") : "";
  showReading(median);
  console.log(`instancing cubes=${state.count} fps=${snapshot ? snapshot.fps : "timeout"} ${median}`);
}, 500);

await app.closed;
clearInterval(meter);
