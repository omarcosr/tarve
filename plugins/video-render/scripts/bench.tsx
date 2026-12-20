// Times the example (example/intro-view.tsx, 1280×720 at 30 fps, 150 frames) on this machine:
// drawing alone (the offscreen frames, no encoder), encoding alone (drawn frames fed straight to
// each encoder) and the whole render with each encoder (its render process started included);
// frames per second and the peak resident memory of the process that drew or encoded. Prints one
// JSON line per run.
//   bun plugins/video-render/scripts/bench.tsx [frames] [--scale 2]
import { mkdtempSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Window, store } from "@tarve/core";
import { createHeadlessApp } from "@tarve/headless";
import videoRender, { renderVideo, type VideoClock, type VideoEncoderKind } from "../src/index";
import { Intro, animate } from "../example/intro-view";

const args = process.argv.slice(2);
const frames = Number(args.find(arg => /^\d+$/.test(arg)) ?? 150);
const scaleAt = args.indexOf("--scale");
const scale = scaleAt >= 0 ? Number(args[scaleAt + 1]) : 1;
const FPS = 30;
const directory = mkdtempSync(join(tmpdir(), "tarve-video-bench-"));

let peak = 0;
const sample = () => { peak = Math.max(peak, process.memoryUsage().rss); };
const mib = (bytes: number) => Math.round(bytes / 1048576);
const report = (run: Record<string, unknown>) => console.log(JSON.stringify({ ...run, peakRssMiB: mib(peak) }));

/** Draws the example's frames offscreen as renderVideo steps them, handing each to `use`. */
async function drawFrames(use: (rgba: Uint8Array, frame: number) => void | Promise<void>): Promise<{ width: number; height: number }> {
  const clock = store({ frame: 0, time: 0 });
  const view = { get frame() { return clock.frame; }, get time() { return clock.time; }, frames, fps: FPS } as VideoClock;
  const app = await createHeadlessApp(() => Intro(view), { clock: "stepped", scale });
  try {
    animate(app);
    let size = { width: 0, height: 0 };
    for (let frame = 0; frame < frames; frame++) {
      clock.frame = frame;
      clock.time = frame / FPS;
      await app.advanceMotion(frame === 0 ? 0 : 1000 / FPS);
      await app.settle();
      const image = app.pixels();
      size = { width: image.width, height: image.height };
      await use(image.rgba, frame);
      sample();
    }
    return size;
  } finally {
    app.close();
  }
}

try {
  peak = 0;
  let started = performance.now();
  const kept: Uint8Array[] = [];
  const { width, height } = await drawFrames((rgba, frame) => { if (frame % 10 === 0) kept.push(rgba); });
  report({ run: "draw", width, height, frames, framesPerSecond: +(frames / ((performance.now() - started) / 1000)).toFixed(1) });

  const app = await createHeadlessApp(() => <Window width={8} height={8} />, { plugins: [videoRender] });
  const client = videoRender.client(app);
  const support = await client.encoders();
  for (const entry of support) console.log(JSON.stringify({ encoder: entry.encoder, backend: entry.backend, available: entry.available, reason: entry.reason, version: entry.version, formats: entry.formats }));
  const usable = support.filter(entry => entry.available).flatMap(entry => entry.formats.map(format => ({ encoder: entry.encoder as VideoEncoderKind, ...format })));
  for (const { encoder, container, codec, element } of usable) {
    peak = 0;
    const output = join(directory, `encode-${encoder}.${container}`);
    const writer = await client.openEncoder({ output, width, height, fps: FPS, encoder, container, codec });
    started = performance.now();
    for (let frame = 0; frame < frames; frame++) {
      await writer.write(kept[frame % kept.length]!);
      sample();
    }
    await writer.finish();
    report({ run: "encode", encoder, container, codec, element, frames, framesPerSecond: +(frames / ((performance.now() - started) / 1000)).toFixed(1) });
  }
  app.close();

  // The render process's own peak (it draws and encodes; this process waits).
  for (const { encoder, container, codec, element } of usable) {
    const output = join(directory, `render-${encoder}.${container}`);
    const result = await renderVideo(join(import.meta.dirname, "../example/intro-view.tsx"), { output, fps: FPS, frames, scale, encoder, container, codec });
    peak = result.peakMemoryBytes ?? 0;
    report({ run: "render", encoder, container, codec, element, width: result.width, height: result.height, frames, framesPerSecond: +result.framesPerSecond.toFixed(1), fileKiB: Math.round(statSync(output).size / 1024) });
  }
} finally {
  rmSync(directory, { recursive: true, force: true });
}
