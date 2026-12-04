// Stress test: every ball is a retained view whose position JS recomputes each frame
// (app.requestAnimationFrame, at the display's refresh rate) and sets through signals
// bound to its style (no render, compile or diff), so cost grows with the count until
// the presented frame rate (app.inspect().fps) drops.
// Start count: `bun bounce/bounce.tsx 500`.
import { createApp } from "@tarve/core";
import { BounceView, setCount, showReading, state, step } from "./bounce-view";

setCount(Number(process.argv[2] ?? 100));
const app = createApp(() => <BounceView />);
await app.ready;

let last = performance.now();
let ticks = 0;
const frame = (now: number) => {
  step(Math.min(0.05, Math.max(0, now - last) / 1000));
  last = now;
  ticks++;
  loop = app.requestAnimationFrame(frame);
};
let loop = app.requestAnimationFrame(frame);

let sampled = performance.now();
const meter = setInterval(async () => {
  const now = performance.now();
  state.ups = Math.round(ticks * 1000 / (now - sampled));
  ticks = 0;
  sampled = now;
  const snapshot = await app.inspect().catch(() => undefined);
  if (snapshot) state.fps = snapshot.fps;
  state.history = [...state.history.slice(-39), Math.min(state.fps, state.ups)];
  showReading();
  // Native frame phases (median ms over the last half second): where a frame's time goes.
  const phases = (await app.stats({ reset: true }).catch(() => undefined))?.native.phases;
  const median = phases ? (["apply", "layout", "paint", "present"] as const).map(name => `${name}=${phases[name].p50}`).join(" ") : "";
  console.log(`bounce balls=${state.balls.length} ups=${state.ups} fps=${snapshot ? snapshot.fps : "timeout"} ${median}`);
}, 500);

await app.closed;
app.cancelAnimationFrame(loop);
clearInterval(meter);
