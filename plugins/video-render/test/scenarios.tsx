/**
 * The scenarios every runtime runs: Bun (`bun test`), Node.js (`node --test`) and txiki.js (an
 * executable), from video-render.test.ts and txiki.ts (scripts/runtimes-smoke.ts runs the last
 * two). They use only the package API and plain thrown errors: txiki.js has no `expect`.
 */
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Window, store, type RgbaImage } from "@tarve/core";
import { createHeadlessApp } from "@tarve/headless";
import videoRender, { renderVideo, type VideoContainer, type VideoEncoderKind, type VideoEncoderSupport } from "../src/index";
import { assertSupportedPlatform, encoderSpec, fpsFraction, VideoRenderUnsupportedError } from "../src/encoders";
import { VirtualClock } from "../src/virtual-clock";
import { BARS, FPS, FRAMES, FULL, HEIGHT, STEP, STEPPED_BARS, WIDTH, steppedBars, type Bar } from "./videos/film";

export interface Scenario {
  name: string;
  run(): Promise<void>;
}

function equal(actual: unknown, expected: unknown, what: string): void {
  if (!Object.is(actual, expected)) throw new Error(`${what}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

async function rejects(promise: Promise<unknown>, pattern: RegExp, what: string): Promise<Error> {
  try {
    await promise;
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (pattern.test(message)) return error as Error;
    throw new Error(`${what}: rejected with ${message}, expected ${pattern}`);
  }
  throw new Error(`${what}: did not reject`);
}

function throws(callback: () => unknown, pattern: RegExp, what: string): Error {
  try {
    callback();
  } catch (error) {
    if (pattern.test((error as Error).message)) return error as Error;
    throw new Error(`${what}: threw ${(error as Error).message}, expected ${pattern}`);
  }
  throw new Error(`${what}: did not throw`);
}

/** A scratch directory, removed after `run`. */
async function scratch(run: (directory: string) => Promise<void>): Promise<void> {
  const directory = mkdtempSync(join(tmpdir(), "tarve-video-render-"));
  try {
    await run(directory);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

// ---- The test film (videos/film.tsx) -----------------------------------------------------------

/**
 * The test videos: their source on Bun; on Node.js and txiki.js the bundles and executables
 * scripts/runtimes-smoke.ts builds of them (TARVE_VIDEO_PROGRAMS: name → file).
 */
function program(name: "film" | "broken" | "waiting" | "hopping"): string {
  const built = process.env.TARVE_VIDEO_PROGRAMS;
  if (built) return (JSON.parse(built) as Record<string, string>)[name]!;
  return join(import.meta.dirname, "videos", `${name}.tsx`);
}

/** Frames checked bar by bar: the start, either side of the 500 ms timeout (frame 15), the end. */
const CHECKED = [0, 7, 14, 15, 25, 30];

/** How wide each bar is at `frame`, from the clock it follows. */
function expectedWidth(bar: Bar, frame: number): number {
  const ms = frame * 1000 / FPS;
  if (bar === "timeout") return ms >= 500 ? FULL : 0;
  if (bar === "interval") return Math.floor(ms / 100) * 100 * FULL / 1000;
  if (bar === "dateNow" || bar === "newDate") return Math.floor(ms) * FULL / 1000;
  return STEP * frame;
}

/** Width of the white run along the middle row of each bar. */
function barWidths(image: RgbaImage): Record<Bar, number> {
  const widths = {} as Record<Bar, number>;
  for (const [bar, [top, height]] of Object.entries(BARS) as [Bar, readonly [number, number]][]) {
    const row = top + (height >> 1);
    let white = 0;
    for (let x = 0; x < image.width; x++) {
      const at = (row * image.width + x) * 4;
      if (image.rgba[at]! + image.rgba[at + 1]! + image.rgba[at + 2]! > 3 * 128) white++;
    }
    widths[bar] = white;
  }
  return widths;
}

/**
 * The bars no process clock moves, drawn straight by @tarve/headless in this process, stepped as
 * a render steps them.
 */
async function directFrames(frames: readonly number[]): Promise<Map<number, RgbaImage>> {
  const { bars, start } = steppedBars();
  const clock = store({ frame: 0 });
  const app = await createHeadlessApp(() => <Window width={WIDTH} height={HEIGHT} style={{ background: "#000000" }}>{bars(clock)}</Window>, { clock: "stepped" });
  const images = new Map<number, RgbaImage>();
  try {
    start(app);
    let clockMs = 0;
    for (let frame = 0; frame <= Math.max(...frames); frame++) {
      const at = frame * 1000 / FPS;
      clock.frame = frame;
      await app.advanceMotion(at - clockMs);
      clockMs += at - clockMs;
      await app.settle();
      if (frames.includes(frame)) images.set(frame, app.pixels());
    }
  } finally {
    app.close();
  }
  return images;
}

/** Mean absolute difference per channel, and PSNR (dB), between two RGBA images' rows `top` to `bottom` (alpha left out). */
function difference(a: RgbaImage, b: RgbaImage, top: number, bottom: number): { mean: number; psnr: number } {
  if (a.width !== b.width || a.height !== b.height) throw new Error(`frame sizes differ: ${a.width}x${a.height} and ${b.width}x${b.height}`);
  let sum = 0, squares = 0;
  for (let i = top * a.width * 4; i < bottom * a.width * 4; i += 4) {
    for (let channel = 0; channel < 3; channel++) {
      const delta = a.rgba[i + channel]! - b.rgba[i + channel]!;
      sum += Math.abs(delta);
      squares += delta * delta;
    }
  }
  const samples = (bottom - top) * a.width * 3;
  return { mean: sum / samples, psnr: 10 * Math.log10(255 * 255 / Math.max(squares / samples, 1e-9)) };
}

/** What ffmpeg says of a file's video stream (`Video: h264 …, yuv420p(tv, bt709, progressive), …`). */
function ffmpegDescription(path: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const child = spawn("ffmpeg", ["-hide_banner", "-i", path], { stdio: ["ignore", "ignore", "pipe"], windowsHide: true });
    let stderr = "";
    child.stderr!.setEncoding("utf8");
    child.stderr!.on("data", (chunk: string) => { stderr += chunk; });
    child.once("error", reject);
    child.stderr!.once("end", () => resolve(/Video: .*/.exec(stderr)?.[0] ?? stderr));
  });
}

/** RGBA frames of a video, decoded by ffmpeg (for files the OS cannot decode: WebM on Windows). */
function ffmpegFrames(path: string): Promise<RgbaImage[]> {
  return new Promise((resolve, reject) => {
    const child = spawn("ffmpeg", ["-v", "error", "-i", path, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"], { stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
    const chunks: Uint8Array[] = [];
    let stderr = "";
    child.stdout!.on("data", (chunk: Uint8Array) => chunks.push(chunk));
    child.stderr!.setEncoding("utf8");
    child.stderr!.on("data", (chunk: string) => { stderr += chunk; });
    child.once("error", reject);
    child.once("close", (code: number | null) => {
      if (code !== 0) return reject(new Error(`ffmpeg could not decode ${path}: ${stderr}`));
      const all = new Uint8Array(chunks.reduce((length, chunk) => length + chunk.length, 0));
      let offset = 0;
      for (const chunk of chunks) { all.set(chunk, offset); offset += chunk.length; }
      const size = WIDTH * HEIGHT * 4;
      resolve(Array.from({ length: all.length / size }, (_, index) => ({ width: WIDTH, height: HEIGHT, rgba: all.subarray(index * size, (index + 1) * size) })));
    });
  });
}

/** The plugin's commands outside a render: an offscreen app with only the plugin. */
async function withPlugin<T>(use: (client: ReturnType<typeof videoRender.client>) => Promise<T>): Promise<T> {
  const app = await createHeadlessApp(() => <Window width={8} height={8} />, { plugins: [videoRender] });
  try {
    return await use(videoRender.client(app));
  } finally {
    app.close();
  }
}

let support: Promise<VideoEncoderSupport[]> | undefined;
const encoders = () => (support ??= withPlugin(client => client.encoders()));

/**
 * Renders the film with `encoder` to `container`, decodes it and checks every frame was written
 * at its time; each bar's width, the timeout's at frame 15 exactly, though every frame takes longer
 * to draw than it lasts; the stepped bars against direct captures; and, where ffmpeg can say, that
 * the file declares the BT.709 colour it holds.
 */
async function filmRoundTrip(encoder: VideoEncoderKind, container: VideoContainer): Promise<void> {
  await scratch(async (directory) => {
    const output = join(directory, `film.${container}`);
    const progress: number[] = [];
    const result = await renderVideo(program("film"), { output, fps: FPS, frames: FRAMES, encoder, onProgress: ({ frame }) => progress.push(frame), bitrate: 600_000 });
    equal(result.frames, FRAMES, "frames rendered");
    equal(progress.join(","), Array.from({ length: FRAMES }, (_, index) => index + 1).join(","), "progress");
    equal(`${result.width}x${result.height}`, `${WIDTH}x${HEIGHT}`, "frame size");
    equal(result.container, container, "container");
    equal(result.codec, container === "mp4" ? "h264" : "vp9", "codec");
    equal(result.duration, FRAMES / FPS, "duration");
    if (!existsSync(output)) throw new Error(`${output} was not written`);
    const osDecodes = container === "mp4" || process.platform === "linux";
    const decoded = osDecodes
      ? (await withPlugin(client => client.readFrames(output))).map(frame => ({ ...frame }))
      : (await ffmpegFrames(output)).map((image, index) => ({ ...image, index, time: index / FPS }));
    equal(decoded.length, FRAMES, "decoded frames");
    for (const frame of decoded) {
      if (Math.abs(frame.time - frame.index / FPS) > 0.002) throw new Error(`frame ${frame.index} is at ${frame.time} s, expected ${frame.index / FPS} s`);
    }
    for (const index of CHECKED) {
      const widths = barWidths(decoded[index]!);
      for (const [bar, width] of Object.entries(widths) as [Bar, number][]) {
        const expected = expectedWidth(bar, index);
        if (Math.abs(width - expected) > 1) throw new Error(`frame ${index}: the ${bar} bar is ${width} px wide in the video, expected ${expected} (widths ${JSON.stringify(widths)})`);
      }
    }
    const direct = await directFrames(CHECKED);
    const last = STEPPED_BARS.map(bar => BARS[bar]).sort((a, b) => b[0] - a[0])[0]!;
    for (const index of CHECKED) {
      const { mean, psnr } = difference(decoded[index]!, direct.get(index)!, 0, last[0] + last[1] + 2);
      if (mean > 3 || psnr < 30) throw new Error(`frame ${index} differs from its direct capture: mean ${mean.toFixed(2)}, PSNR ${psnr.toFixed(1)} dB`);
    }
    if ((await encoders()).find(item => item.encoder === "ffmpeg")!.available) {
      const description = await ffmpegDescription(output);
      if (!/yuv420p\(tv, bt709[,)]/.test(description)) throw new Error(`${output} does not declare BT.709 limited range for primaries, transfer and matrix: ${description}`);
    }
  });
}

/** Whether `encoder` writes `container` here, by its own report. */
async function writes(encoder: VideoEncoderKind, container: VideoContainer): Promise<VideoEncoderSupport> {
  const entry = (await encoders()).find(item => item.encoder === encoder)!;
  return { ...entry, available: entry.available && entry.formats.some(format => format.container === container) };
}

/**
 * Where `encoder` writes `container`, the film round trip; where it does not, opening one fails
 * with the reason it gave (never a silent no-op).
 */
async function roundTripOrExplicitError(encoder: VideoEncoderKind, container: VideoContainer): Promise<void> {
  const entry = await writes(encoder, container);
  const format = entry.formats.find(item => item.container === container);
  console.log(`[video-render] ${encoder} ${container}: ${entry.available ? `round trip through ${entry.backend} (${format?.element})` : `explicit error (${entry.reason ?? `no ${container} encoder`})`}`);
  if (entry.available) return filmRoundTrip(encoder, container);
  await scratch(async (directory) => {
    const output = join(directory, `film.${container}`);
    await rejects(withPlugin(client => client.openEncoder({ output, width: WIDTH, height: HEIGHT, fps: FPS, encoder })), /ffmpeg|GStreamer|Media Foundation|cannot write|not available|has no/, `${encoder} ${container} where it is not available`);
    if (existsSync(output)) throw new Error(`${output} was left behind`);
  });
}

const platformScenario: Scenario = {
  name: "macOS and other platforms answer unsupported, not a silent no-op",
  async run() {
    const error = throws(() => assertSupportedPlatform("darwin"), /macOS is not supported/, "macOS");
    equal(error instanceof VideoRenderUnsupportedError, true, "error class");
    throws(() => assertSupportedPlatform("android"), /Android is not supported/, "Android");
    assertSupportedPlatform("win32");
    assertSupportedPlatform("linux");
  },
};

/** Where the plugin renders nothing (macOS): each way in answers why. */
const unsupportedScenarios: Scenario[] = [
  platformScenario,
  {
    name: "here renderVideo and every command answer VideoRenderUnsupportedError",
    async run() {
      const answers: [string, () => Promise<unknown>][] = [
        ["renderVideo", () => renderVideo(program("film"), { output: "never.mp4", fps: FPS, frames: 1 })],
        ["encoders", () => withPlugin(client => client.encoders())],
        ["openEncoder", () => withPlugin(client => client.openEncoder({ output: "never.mp4", width: WIDTH, height: HEIGHT, fps: FPS }))],
        ["readFrames", () => withPlugin(async client => client.readFrames("never.mp4"))],
      ];
      for (const [what, call] of answers) {
        const error = await rejects(call(), /is not supported/, what);
        equal(error instanceof VideoRenderUnsupportedError, true, `${what}'s error class`);
      }
      equal(existsSync("never.mp4"), false, "a file");
    },
  },
];

const supportedScenarios: Scenario[] = [
  {
    name: "the OS encoder reports what it writes: H.264 in MP4 at least",
    async run() {
      const os = (await encoders()).find(item => item.encoder === "os")!;
      equal(os.backend, process.platform === "win32" ? "media-foundation" : "gstreamer", "backend");
      if (!os.available) throw new Error(`the OS encoder is not available here: ${os.reason}`);
      if (!os.formats.some(format => format.container === "mp4" && format.codec === "h264")) throw new Error(`no H.264 in MP4: ${JSON.stringify(os.formats)}`);
    },
  },
  {
    name: "OS encoder, MP4: every frame lands on its time and matches a direct capture",
    run: () => filmRoundTrip("os", "mp4"),
  },
  {
    name: "OS encoder, WebM: written where the OS has VP9 (GStreamer), an explicit error where not (Media Foundation)",
    run: () => roundTripOrExplicitError("os", "webm"),
  },
  {
    name: "ffmpeg, MP4: the same frames through an ffmpeg on PATH, or its explicit absence",
    run: () => roundTripOrExplicitError("ffmpeg", "mp4"),
  },
  {
    name: "ffmpeg, WebM (VP9)",
    run: () => roundTripOrExplicitError("ffmpeg", "webm"),
  },
  {
    name: "ffmpeg ending mid-stream rejects the frame it was given with why, never an unhandled error",
    async run() {
      const entry = await writes("ffmpeg", "mp4");
      if (!entry.available) return roundTripOrExplicitError("ffmpeg", "mp4");
      await scratch(async (directory) => {
        // A folder that is not there: ffmpeg cannot open its output and ends.
        const output = join(directory, "missing", "film.mp4");
        const encoder = await withPlugin(client => client.openEncoder({ output, width: WIDTH, height: HEIGHT, fps: FPS, encoder: "ffmpeg" }));
        const frame = new Uint8Array(WIDTH * HEIGHT * 4);
        await rejects((async () => {
          for (let index = 0; index < 100; index++) await encoder.write(frame);
          await encoder.finish();
        })(), /ffmpeg[^]*missing/, "frames for an ffmpeg that ended");
      });
    },
  },
  {
    name: "a file is written under a name of its own until it is complete: a process killed mid-file leaves nothing under the output's",
    async run() {
      await scratch(async (directory) => {
        const output = join(directory, "written.mp4");
        await withPlugin(async (client) => {
          const encoder = await client.openEncoder({ output, width: WIDTH, height: HEIGHT, fps: FPS });
          const frame = new Uint8Array(WIDTH * HEIGHT * 4);
          for (let index = 0; index < 10; index++) await encoder.write(frame);
          equal(existsSync(output), false, "the output's name while it is written");
          await encoder.finish();
        });
        equal(readdirSync(directory).join(", "), "written.mp4", "files once it is complete");
      });
    },
  },
  {
    name: "a view that throws fails the render with its error and leaves no file",
    async run() {
      await scratch(async (directory) => {
        const output = join(directory, "broken.mp4");
        await rejects(renderVideo(program("broken"), { output, width: 64, height: 64, fps: 10, frames: 6 }), /frame 3.*boom at 3/, "a broken view");
        equal(readdirSync(directory).join(", "), "", "files after a failed render");
      });
    },
  },
  {
    name: "an onStart that awaits a timer fails the render with why: the clock stays at 0 until onStart is done",
    async run() {
      await scratch(async (directory) => {
        const output = join(directory, "waiting.mp4");
        await rejects(renderVideo(program("waiting"), { output, width: 64, height: 64, fps: 10, frames: 3 }), /onStart, which never finished.*a timer onStart awaits never runs/, "an onStart awaiting a timer");
        equal(readdirSync(directory).join(", "), "", "files after a failed render");
      });
    },
  },
  {
    name: "a timer that sets itself again at 0 ms moves the clock on 1 ms a time, the first running at once",
    async run() {
      const clock = new VirtualClock(0, (callback, delay) => setTimeout(callback, delay));
      const runs: number[] = [];
      // Stops at 1000 runs: held at one time, it would run for ever.
      const loop = () => {
        runs.push(clock.now);
        if (runs.length < 1000) clock.add(loop, 0, [], false);
      };
      clock.add(loop, 0, [], false);
      await clock.advanceTo(10);
      equal(`${runs.length} runs at ${runs.slice(0, 12).join(",")}`, "11 runs at 0,1,2,3,4,5,6,7,8,9,10", "a 0 ms timer set again from its callback");
    },
  },
  {
    name: "a 0 ms timer awaited again and again moves the clock on 1 ms a time, however long the encoder takes",
    async run() {
      const clock = new VirtualClock(0, (callback, delay) => setTimeout(callback, delay));
      const hops: number[] = [];
      // Stops at 100 hops: held at one time, it would run for ever.
      void (async () => {
        while (hops.length < 100) {
          await new Promise(resolve => clock.add(resolve, 0, [], false));
          hops.push(clock.now);
        }
      })();
      // An encoder's wait: turns of the event loop, none of them the clock's.
      await clock.hold((async () => {
        for (let turn = 0; turn < 5; turn++) await new Promise(resolve => setTimeout(resolve, 0));
      })());
      await clock.advanceTo(10);
      equal(`${hops.length} hops at ${hops.slice(0, 12).join(",")}`, "11 hops at 0,1,2,3,4,5,6,7,8,9,10", "a 0 ms timer awaited again and again");
    },
  },
  {
    name: "an onStart that loops on an awaited 0 ms timer renders to the end, the loop 1 ms a hop",
    async run() {
      await scratch(async (directory) => {
        const output = join(directory, "hopping.mp4");
        const result = await renderVideo(program("hopping"), { output, width: 64, height: 64, fps: 10, frames: 3 });
        equal(result.frames, 3, "frames rendered");
      });
    },
  },
  {
    name: "aborting ends the render process and leaves no file, finished or not",
    async run() {
      await scratch(async (directory) => {
        const output = join(directory, "aborted.mp4");
        const controller = new AbortController();
        await rejects(renderVideo(program("film"), {
          output, fps: FPS, frames: 50, signal: controller.signal,
          onProgress: ({ frame }) => { if (frame === 5) controller.abort(new Error("stop here")); },
        }), /stop here/, "an aborted render");
        equal(readdirSync(directory).join(", "), "", "files after an abort");
      });
    },
  },
  {
    name: "options are checked before anything runs: sizes, containers, codecs, frame rates and the program",
    async run() {
      throws(() => encoderSpec({ output: "a.mp4", width: 101, height: 64, fps: 30 }), /even/, "an odd width");
      throws(() => encoderSpec({ output: "a.webm", width: 64, height: 64, fps: 30, codec: "h264" }), /H\.264 goes in MP4/, "H.264 in WebM");
      throws(() => encoderSpec({ output: "a.mov", width: 64, height: 64, fps: 30 }), /\.mp4 or \.webm/, "an unknown extension");
      equal(encoderSpec({ output: "a.webm", width: 64, height: 64, fps: 30 }).codec, "vp9", "WebM's default codec");
      equal(fpsFraction(29.97).join("/"), "30000/1001", "NTSC 29.97");
      equal(fpsFraction(24).join("/"), "24/1", "whole rates");
      await rejects(renderVideo(program("film"), { output: "never.mp4", fps: 30 }), /duration.*frames/, "no length");
      await rejects(renderVideo(join(tmpdir(), "no-such-video.tsx"), { output: "never.mp4", fps: 30, frames: 1 }), /does not exist/, "no program");
      equal(existsSync("never.mp4"), false, "a file for a render that never ran");
    },
  },
  platformScenario,
];

export const scenarios: Scenario[] = process.platform === "win32" || process.platform === "linux" ? supportedScenarios : unsupportedScenarios;
