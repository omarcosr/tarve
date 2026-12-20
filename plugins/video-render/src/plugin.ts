// @tarve/plugin-video-render: renders a Tarve view to a video file. The view is a video program
// (program.ts) renderVideo runs in a process of its own, where the video's clock owns the timers,
// Date and performance.now: the app that asks for the video keeps its own clock. Each frame goes to
// an encoder: the OS's (Media Foundation H.264 on Windows, GStreamer on Linux) or an ffmpeg on PATH,
// opted into.
import { spawn } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { definePlugin } from "@tarve/core";
import { readVideoFrames, type DecodedFrame, type ReadVideoFramesOptions } from "./decoder";
import { assertSupportedPlatform, encoderSpec, ffmpegSupport, fpsFraction, openFfmpegEncoder, openOsEncoder, osBackend, osSupport, partialPath, VideoRenderUnsupportedError } from "./encoders";
import { NATIVE_ABI_VERSION, VIDEO_RENDER_SYMBOLS, type VideoRenderLibrary } from "./native";
import { MESSAGE_PREFIX, RENDER_JOB_ENV } from "./render-process";
import type { RenderJob, RenderMessage, RenderVideoOptions, VideoEncoder, VideoEncoderOptions, VideoEncoderSupport, VideoRenderResult } from "./types";
import manifest from "../package.json" with { type: "json" };

const videoRender = definePlugin({
  name: manifest.name,
  version: manifest.version,
  namespace: "videoRender",
  tarvePluginApi: 1,
  root: import.meta.dirname,
  setup(ctx) {
    let library: VideoRenderLibrary | undefined;
    // Opened by the first OS encode or decode: an app that never renders pays nothing for it.
    const native = (): VideoRenderLibrary => {
      assertSupportedPlatform();
      if (!library) {
        const opened = ctx.loadLibrary(VIDEO_RENDER_SYMBOLS);
        const abi = opened.symbols.vr_abi_version();
        if (abi !== NATIVE_ABI_VERSION) {
          opened.close();
          throw new Error(`@tarve/plugin-video-render: its native library speaks ABI ${abi}, this code ${NATIVE_ABI_VERSION}; rebuild it (bun run build:plugin:video-render)`);
        }
        library = opened;
      }
      return library;
    };
    return {
      /** The OS encoder and ffmpeg: whether each can encode here, and which containers and codecs. */
      async encoders(options: { ffmpeg?: string } = {}): Promise<VideoEncoderSupport[]> {
        assertSupportedPlatform();
        let os: VideoEncoderSupport;
        try {
          os = osSupport(native());
        } catch (error) {
          // The library could not load (not built for this target, no FFI): no OS encoder.
          os = { encoder: "os", backend: osBackend(), available: false, reason: (error as Error).message, formats: [] };
        }
        return [os, await ffmpegSupport(options.ffmpeg)];
      },
      /** A video file to write RGBA frames to, one `write` per frame. */
      async openEncoder(options: VideoEncoderOptions): Promise<VideoEncoder> {
        assertSupportedPlatform();
        const spec = encoderSpec(options);
        if (spec.encoder === "ffmpeg") return openFfmpegEncoder(spec);
        const library = native();
        const support = osSupport(library);
        if (!support.available) throw new Error(`The OS video encoder (${support.backend}) is not available: ${support.reason}. Pass encoder: "ffmpeg" to use an ffmpeg on PATH.`);
        if (!support.formats.some(format => format.container === spec.container && format.codec === spec.codec)) {
          const formats = support.formats.map(format => `${format.codec} in ${format.container}`).join(", ");
          throw new Error(`${osBackend()} cannot write ${spec.codec} in ${spec.container} here (it writes ${formats}). Pass encoder: "ffmpeg" to use an ffmpeg on PATH.`);
        }
        return openOsEncoder(library, spec);
      },
      /** Decodes a video file's frames (all, or the indexes in `frames`) to RGBA with the OS decoder. */
      readFrames(path: string, options?: ReadVideoFramesOptions): DecodedFrame[] {
        return readVideoFrames(native(), path, options);
      },
      /** `renderVideo` from an app: renders a video program to a file in a process of its own; the app is left alone. */
      render(program: string | URL, options: RenderVideoOptions): Promise<VideoRenderResult> {
        return renderVideo(program, options);
      },
    };
  },
});

export default videoRender;
export { videoRender };

/** Date.now() at the first frame unless the render says: the same on every render. */
const DEFAULT_DATE = Date.UTC(2000, 0, 1);
const SCRIPT = /\.[cm]?[jt]sx?$/i;

/** A file URL's path (node:url is not on every runtime). */
function filePath(url: URL): string {
  if (url.protocol !== "file:") throw new TypeError(`A video program is a file (got ${url.href})`);
  const path = decodeURIComponent(url.pathname);
  if (process.platform !== "win32") return path;
  return (url.host ? `//${url.host}${path}` : path.slice(1)).replaceAll("/", "\\");
}

/** How to start `program`: a script runs on this runtime, anything else is an executable. */
function programCommand(program: string | URL): { path: string; command: string; args: string[] } {
  const path = typeof program === "string" && !program.startsWith("file:") ? program : filePath(new URL(program));
  if (!existsSync(path)) throw new Error(`The video program ${path} does not exist`);
  if (!SCRIPT.test(path)) return { path, command: path, args: [] };
  if (process.versions.tjs) throw new Error(`txiki.js runs compiled programs only: build ${path} with \`tarve build --runtime txiki\` and pass the executable`);
  return { path, command: process.execPath, args: [path] };
}

interface LineSource {
  on(event: "data", listener: (chunk: Uint8Array) => void): unknown;
  once(event: "end", listener: () => void): unknown;
}

/** Calls `onLine` with each line `stream` delivers, and `onEnd` once it ends. */
function readLines(stream: LineSource, onLine: (line: string) => void, onEnd: () => void): void {
  const decoder = new TextDecoder();
  let pending = "";
  stream.on("data", (chunk: Uint8Array) => {
    pending += decoder.decode(chunk, { stream: true });
    for (let end = pending.indexOf("\n"); end >= 0; end = pending.indexOf("\n")) {
      onLine(pending.slice(0, end).replace(/\r$/, ""));
      pending = pending.slice(end + 1);
    }
  });
  stream.once("end", () => {
    pending += decoder.decode();
    if (pending) onLine(pending);
    onEnd();
  });
}

/**
 * Renders the video `program` defines (`defineVideo`) to a file: `program` runs in a process of its
 * own, on this runtime when it is a script (`.tsx` on Bun; a bundle on Node.js) or as the
 * executable `tarve build` made of it. Its view is drawn offscreen at `width × height` logical
 * pixels times `scale`, one frame every 1/fps of the video's clock, for `duration` seconds (or
 * `frames` frames): timers, Date, performance.now, transitions, keyframe animations, animated
 * images and `requestAnimationFrame` callbacks follow it, so every render gives the same frames.
 */
export async function renderVideo(program: string | URL, options: RenderVideoOptions): Promise<VideoRenderResult> {
  assertSupportedPlatform();
  const { width, height, scale, duration, frames: frameCount, theme, assetRoot, date, onProgress, signal: abort, ...encoding } = options;
  fpsFraction(encoding.fps);
  const frames = frameCount ?? (duration !== undefined ? Math.round(duration * encoding.fps) : NaN);
  if (!Number.isInteger(frames) || frames < 1) throw new RangeError(`Give duration (seconds) or frames: at least one frame (got ${frameCount ?? duration})`);
  const start = date === undefined ? DEFAULT_DATE : +date;
  if (!Number.isFinite(start)) throw new RangeError(`date must be a Date or ms since 1970 (got ${String(date)})`);
  if (abort?.aborted) throw abort.reason ?? new Error("The video render was aborted");
  const { path, command, args } = programCommand(program);
  const job: RenderJob = { encoding, width, height, scale, frames, theme, assetRoot, date: start };
  const started = performance.now();
  const child = spawn(command, args, { env: { ...process.env, [RENDER_JOB_ENV]: JSON.stringify(job) }, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  return new Promise<VideoRenderResult>((resolve, reject) => {
    let result: Extract<RenderMessage, { type: "done" }>["result"] | undefined;
    let failure: unknown;
    let exitCode: number | null = null;
    let stderr = "";
    let settled = false;
    let inOnStart = false;
    // The process's exit and the end of its two streams (on some runtimes the exit comes first).
    let open = 3;
    const stop = (error: unknown) => {
      if (result || failure !== undefined) return;
      failure = error;
      child.kill();
    };
    const onAbort = () => stop(abort!.reason ?? new Error("The video render was aborted"));
    abort?.addEventListener("abort", onAbort);
    const settle = (error?: unknown) => {
      if (settled) return;
      settled = true;
      abort?.removeEventListener("abort", onAbort);
      if (result && error === undefined) {
        const elapsedMs = performance.now() - started;
        resolve({ ...result, elapsedMs, framesPerSecond: frames / (elapsedMs / 1000) });
        return;
      }
      // A process ended mid-render leaves its file under a name of its own. An ffmpeg it started
      // can still hold that file for a moment on Windows (it ends with the program's job): then the
      // file stays, under that name.
      try {
        if (child.pid !== undefined) rmSync(partialPath(encoding.output, child.pid), { force: true });
      } catch {}
      if (error === undefined && inOnStart && exitCode === 0) {
        reject(new Error(`The video program ${path} ended in its onStart, which never finished: the video's clock stays at 0 until onStart is done, so a timer onStart awaits never runs. Start timers there without awaiting them; they run on their frame.`));
        return;
      }
      reject(error ?? new Error(`The video program ${path} ended (exit code ${exitCode}) before its video was done${stderr.trim() ? `: ${stderr.trim().slice(-2000)}` : ""}`));
    };
    const ended = () => {
      if (--open === 0) settle(failure);
    };
    child.once("error", (error: Error) => {
      stop(error);
      settle(failure);
    });
    child.once("exit", (code: number | null) => {
      exitCode = code;
      ended();
    });
    const onOutput = (line: string) => {
      if (!line.startsWith(MESSAGE_PREFIX)) {
        console.log(line);
        return;
      }
      const message = JSON.parse(line.slice(MESSAGE_PREFIX.length)) as RenderMessage;
      if (result || failure !== undefined) return;
      if (message.type === "onStart") {
        inOnStart = true;
      } else if (message.type === "frame") {
        inOnStart = false;
        try {
          onProgress?.({ frame: message.frame, frames });
        } catch (error) {
          stop(error);
        }
      } else if (message.type === "done") {
        result = message.result;
        // Its file is complete: whatever the program left running ends with it.
        child.kill();
      } else {
        stop(new Error(message.message));
      }
    };
    const onErrors = (line: string) => {
      console.error(line);
      stderr = (stderr + line + "\n").slice(-4000);
    };
    // No streams: it did not start, and its "error" says why.
    if (child.stdout) readLines(child.stdout, onOutput, ended);
    if (child.stderr) readLines(child.stderr, onErrors, ended);
  });
}

export { VideoRenderUnsupportedError };
