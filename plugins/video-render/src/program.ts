// A video program: the module renderVideo runs in a process of its own, a render process, where the
// video's clock owns the timers, Date and performance.now. Its view runs offscreen in
// @tarve/headless at a fixed size and scale on a stepped clock: every frame moves the clock by
// exactly 1/fps, so timers, transitions, animations, animated images and requestAnimationFrame
// callbacks land on the same frame whatever the machine's speed or load.
import { Window, batch, signal, store, type AppErrorEvent, type ThemeChoice, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import type { HeadlessApp } from "@tarve/headless";
import { fpsFraction } from "./encoders";
import { MESSAGE_PREFIX, renderClock, renderJob } from "./render-process";
import { videoRender } from "./plugin";
import type { RenderJob, RenderMessage, VideoClock, VideoDefinition, VideoEncoder } from "./types";
import type { VirtualClock } from "./virtual-clock";

let defined = false;

/**
 * A video program: `export default defineVideo({ view, onStart })` in the module renderVideo runs.
 * Started by renderVideo, the program renders `definition` and reports to it; imported or run
 * otherwise, this only returns `definition`. Import the plugin before modules that read the time as
 * they load: from that import on, the clock is the video's.
 */
export function defineVideo(definition: VideoDefinition): VideoDefinition {
  if (renderJob && renderClock) {
    const job = renderJob, clock = renderClock;
    if (defined) {
      send({ type: "error", message: "A video program defines one video: defineVideo ran twice" });
    } else {
      defined = true;
      // After the program's module has run.
      void Promise.resolve().then(() => render(definition, job, clock));
    }
  }
  return definition;
}

function send(message: RenderMessage): void {
  console.log(MESSAGE_PREFIX + JSON.stringify(message));
}

function windowed(view: () => VNode, width: number | undefined, height: number | undefined, theme: ThemeChoice | undefined): () => VNode {
  return () => {
    const root = view();
    if (root.type === Window) return root;
    return jsx(Window, { width: width ?? 640, height: height ?? 480, ...(theme ? { theme } : {}), children: root });
  };
}

async function render(definition: VideoDefinition, job: RenderJob, timers: VirtualClock): Promise<void> {
  const { view, onStart, plugins = [], fonts } = definition;
  const { encoding, width, height, scale, frames, theme, assetRoot } = job;
  const [numerator, denominator] = fpsFraction(encoding.fps);
  // A store re-renders only the views that read it; the signals render nothing.
  const now = store({ frame: 0, time: 0 });
  const frameSignal = signal(0), timeSignal = signal(0);
  const clock: VideoClock = {
    get frame() { return now.frame; },
    get time() { return now.time; },
    frameSignal, timeSignal, fps: encoding.fps, frames,
  };
  const root = typeof view === "function" ? () => view(clock) : () => view;
  let failure: string | undefined;
  let frame = 0;
  timers.onError = error => { failure ??= `a timer's callback failed at frame ${frame}: ${error instanceof Error ? error.message : String(error)}`; };
  let peak = 0;
  const sample = () => { peak = Math.max(peak, process.memoryUsage().rss); };
  let app: HeadlessApp | undefined;
  let encoder: VideoEncoder | undefined;
  try {
    const { createHeadlessApp } = await import("@tarve/headless");
    app = await createHeadlessApp(windowed(root, width, height, theme), {
      width, height, scale, fonts, assetRoot, clock: "stepped",
      plugins: [videoRender, ...plugins.filter(plugin => plugin !== videoRender)],
      // A frame of a broken view is no frame: the render fails with the view's error.
      onError: (event: AppErrorEvent) => { failure ??= `the view failed at frame ${frame} (${event.source}): ${event.error.message}`; },
    });
    if (onStart) {
      // The clock stays at 0 until onStart is done: one that awaits a timer never is, and with
      // nothing else to run (no encoder yet) the process ends, which renderVideo reports.
      send({ type: "onStart" });
      await onStart(app, clock);
    }
    const first = app.pixels();
    // Opened before the first frame: the OS encoder starts up on its own thread while it is drawn.
    encoder = await timers.hold(videoRender.client(app).openEncoder({ ...encoding, width: first.width, height: first.height }));
    let clockMs = 0;
    for (; frame < frames; frame++) {
      // Frame k is at k/fps exactly: each step lands on it (a - (a - b) is exact for these ratios).
      const at = frame * 1000 * denominator / numerator;
      // The timers due by then first, each at its time; then the frame: its requestAnimationFrame
      // callbacks and one paint, as a browser runs them.
      await timers.advanceTo(at);
      now.frame = frame;
      now.time = at / 1000;
      batch(() => {
        frameSignal.value = frame;
        timeSignal.value = at / 1000;
      });
      await app.advanceMotion(at - clockMs);
      clockMs += at - clockMs;
      await app.settle();
      if (failure) throw new Error(failure);
      await timers.hold(encoder.write(app.pixels().rgba));
      sample();
      send({ type: "frame", frame: frame + 1 });
    }
    const element = encoder.element;
    await timers.hold(encoder.finish());
    send({
      type: "done",
      result: {
        output: encoding.output, container: encoder.container, codec: encoder.codec, backend: encoder.backend,
        ...(element ? { element } : {}),
        width: encoder.width, height: encoder.height, fps: encoding.fps, frames, duration: frames * denominator / numerator,
        ...(peak ? { peakMemoryBytes: peak } : {}),
      },
    });
  } catch (error) {
    await encoder?.abort();
    send({ type: "error", message: error instanceof Error ? error.message : String(error) });
  } finally {
    app?.close();
  }
}
