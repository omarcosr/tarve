// The encoders frames go to: the OS's (Media Foundation on Windows, GStreamer on Linux) through
// the plugin's native library, or an ffmpeg process the frames are piped to.
import { spawn } from "node:child_process";
import { renameSync, rmSync } from "node:fs";
import { extname } from "node:path";
import { CODEC_CODES, CONTAINER_CODES, cString, errorBuffer, readCString, readSized, type VideoRenderLibrary } from "./native";
import type { VideoBackend, VideoCodec, VideoContainer, VideoEncoder, VideoEncoderKind, VideoEncoderOptions, VideoEncoderSupport, VideoFormat } from "./types";

/** This platform has no video renderer: only Windows and Linux do. */
export class VideoRenderUnsupportedError extends Error {
  override readonly name = "VideoRenderUnsupportedError";
}

const PLATFORM_NAMES: Record<string, string> = { darwin: "macOS", android: "Android" };

/** Throws VideoRenderUnsupportedError off Windows and Linux. */
export function assertSupportedPlatform(platform: string = process.platform): void {
  if (platform === "win32" || platform === "linux") return;
  throw new VideoRenderUnsupportedError(`@tarve/plugin-video-render renders on Windows and Linux; ${PLATFORM_NAMES[platform] ?? platform} is not supported.`);
}

/** The OS encoder's backend on this platform. */
export function osBackend(): VideoBackend {
  return process.platform === "win32" ? "media-foundation" : "gstreamer";
}

/** Validated encoder options, with the frame rate as a fraction. */
export interface EncoderSpec {
  output: string;
  width: number;
  height: number;
  fps: number;
  fpsNumerator: number;
  fpsDenominator: number;
  container: VideoContainer;
  codec: VideoCodec;
  bitrate: number;
  encoder: VideoEncoderKind;
  ffmpeg: string;
}

const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a);

/** `fps` as numerator/denominator: whole rates over 1, NTSC rates (23.976, 29.97, 59.94) as n×1000/1001, others over 1000. */
export function fpsFraction(fps: number): [number, number] {
  if (!Number.isFinite(fps) || fps < 1 || fps > 1000) throw new RangeError(`fps must be from 1 to 1000 (got ${fps})`);
  if (Number.isInteger(fps)) return [fps, 1];
  // 29.97 is 30000/1001 written to two places: within 0.005 of it.
  const whole = Math.round(fps * 1001 / 1000);
  if (Math.abs(fps - whole * 1000 / 1001) < 0.005) return [whole * 1000, 1001];
  const numerator = Math.round(fps * 1000), divisor = gcd(numerator, 1000);
  return [numerator / divisor, 1000 / divisor];
}

function containerOf(output: string): VideoContainer {
  const extension = extname(output).toLowerCase();
  if (extension === ".mp4" || extension === ".m4v") return "mp4";
  if (extension === ".webm") return "webm";
  throw new TypeError(`Cannot tell the video format of ${output} from its extension: name it .mp4 or .webm, or pass container`);
}

export function encoderSpec(options: VideoEncoderOptions): EncoderSpec {
  const { output } = options;
  if (typeof output !== "string" || !output) throw new TypeError("output must be the path of the video file to write");
  const container = options.container ?? containerOf(output);
  if (container !== "mp4" && container !== "webm") throw new TypeError(`container must be mp4 or webm (got ${String(container)})`);
  const codec = options.codec ?? (container === "mp4" ? "h264" : "vp9");
  if (!(codec in CODEC_CODES)) throw new TypeError(`codec must be h264, vp9 or vp8 (got ${String(codec)})`);
  if ((container === "mp4") !== (codec === "h264")) throw new TypeError(`${codec} does not go in ${container}: H.264 goes in MP4, VP9 and VP8 in WebM`);
  const { width, height } = options;
  for (const [name, value] of [["width", width], ["height", height]] as const) {
    if (!Number.isInteger(value) || value < 2 || value > 4096) throw new RangeError(`The frame ${name} must be a whole number of pixels from 2 to 4096 (got ${value})`);
    if (value % 2) throw new RangeError(`The frame ${name} must be even (4:2:0 video halves it for colour); got ${value} pixels. Pick a size that is even once multiplied by scale.`);
  }
  const [fpsNumerator, fpsDenominator] = fpsFraction(options.fps);
  const bitrate = options.bitrate ?? Math.max(100_000, Math.round(width * height * options.fps * 0.15));
  if (!Number.isInteger(bitrate) || bitrate < 1000 || bitrate > 0xffffffff) throw new RangeError(`bitrate must be whole bits per second from 1000 (got ${bitrate})`);
  const encoder = options.encoder ?? "os";
  if (encoder !== "os" && encoder !== "ffmpeg") throw new TypeError(`encoder must be "os" or "ffmpeg" (got ${String(encoder)})`);
  return { output, width, height, fps: options.fps, fpsNumerator, fpsDenominator, container, codec, bitrate, encoder, ffmpeg: options.ffmpeg ?? "ffmpeg" };
}

/**
 * Where process `pid` writes `output` until it is complete (then renamed to `output`): a process
 * killed mid-file leaves it under this name, never under the one asked for.
 */
export function partialPath(output: string, pid: number): string {
  const extension = extname(output);
  return `${output.slice(0, output.length - extension.length)}.partial-${pid}${extension}`;
}

function checkFrame(rgba: Uint8Array, width: number, height: number): void {
  if (!(rgba instanceof Uint8Array) || rgba.length !== width * height * 4) {
    throw new TypeError(`A frame is ${width}×${height}×4 bytes of RGBA (got ${rgba instanceof Uint8Array ? rgba.length : typeof rgba})`);
  }
}

// ---- OS encoders --------------------------------------------------------------------------

interface NativeProbe { backend: VideoBackend; version?: string; error?: string; formats?: VideoFormat[] }

export function osSupport(library: VideoRenderLibrary): VideoEncoderSupport {
  const probe = JSON.parse(readSized((buffer, capacity) => library.symbols.vr_probe(buffer, capacity))) as NativeProbe;
  const formats = probe.formats ?? [];
  return {
    encoder: "os",
    backend: probe.backend,
    available: !probe.error && formats.length > 0,
    ...(probe.error ? { reason: probe.error } : formats.length ? {} : { reason: `${probe.backend} has no video encoder here` }),
    ...(probe.version ? { version: probe.version } : {}),
    formats,
  };
}

export function openOsEncoder(library: VideoRenderLibrary, spec: EncoderSpec): VideoEncoder {
  const { symbols } = library;
  const error = errorBuffer();
  const partial = partialPath(spec.output, process.pid);
  const handle = symbols.vr_encoder_open(cString(partial), CONTAINER_CODES[spec.container], CODEC_CODES[spec.codec], spec.width, spec.height,
    spec.fpsNumerator, spec.fpsDenominator, spec.bitrate, error, error.length);
  const backend = osBackend();
  if (!handle) throw new Error(`${backend} could not open ${spec.output}: ${readCString(error)}`);
  let open = true;
  let element: string | undefined;
  const failure = () => new Error(`${backend}: ${readSized((buffer, capacity) => symbols.vr_encoder_error(handle, buffer, capacity))}`);
  return {
    backend, container: spec.container, codec: spec.codec, width: spec.width, height: spec.height,
    get element() {
      if (element === undefined && open) {
        const buffer = new Uint8Array(256);
        const length = symbols.vr_encoder_element(handle, buffer, buffer.length);
        // -1: it did not open (the next write says why); a longer name than fits is cut.
        element = length < 0 ? "" : new TextDecoder().decode(buffer.subarray(0, Math.min(length, buffer.length)));
      }
      return element || undefined;
    },
    async write(rgba) {
      if (!open) throw new Error("The video encoder is closed");
      checkFrame(rgba, spec.width, spec.height);
      if (symbols.vr_encoder_write(handle, rgba, rgba.length) !== 0) throw failure();
    },
    async finish() {
      if (!open) throw new Error("The video encoder is closed");
      open = false;
      const message = errorBuffer();
      if (symbols.vr_encoder_finish(handle, message, message.length) !== 0) {
        rmSync(partial, { force: true });
        throw new Error(`${backend} could not finish ${spec.output}: ${readCString(message)}`);
      }
      renameSync(partial, spec.output);
    },
    async abort() {
      if (!open) return;
      open = false;
      symbols.vr_encoder_abort(handle);
      rmSync(partial, { force: true });
    },
  };
}

// ---- ffmpeg ----------------------------------------------------------------------------

/** ffmpeg's encoders for each codec, most preferred first (software ones: any build, any GPU). */
const FFMPEG_ENCODERS: Record<VideoCodec, string[]> = {
  h264: ["libx264", "libopenh264", ...(process.platform === "win32" ? ["h264_mf"] : [])],
  vp9: ["libvpx-vp9"],
  vp8: ["libvpx"],
};

interface Captured { code: number; stdout: string; stderr: string }

function capture(command: string, args: string[]): Promise<Captured> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
    let stdout = "", stderr = "";
    child.once("error", reject);
    child.once("close", (code: number | null) => resolve({ code: code ?? 1, stdout, stderr }));
    // txiki.js's child_process gives a child that could not start no stdio, only the "error".
    child.stdout?.setEncoding("utf8");
    child.stderr?.setEncoding("utf8");
    child.stdout?.on("data", (chunk: string) => { stdout += chunk; });
    child.stderr?.on("data", (chunk: string) => { stderr += chunk; });
  });
}

const ffmpegProbes = new Map<string, Promise<VideoEncoderSupport>>();

/** What the ffmpeg executable `ffmpeg` encodes (asked once per executable). */
export function ffmpegSupport(ffmpeg = "ffmpeg"): Promise<VideoEncoderSupport> {
  let probe = ffmpegProbes.get(ffmpeg);
  if (!probe) {
    probe = (async (): Promise<VideoEncoderSupport> => {
      const unavailable = (reason: string): VideoEncoderSupport => ({ encoder: "ffmpeg", backend: "ffmpeg", available: false, reason, formats: [] });
      let listed: Captured;
      try {
        listed = await capture(ffmpeg, ["-hide_banner", "-encoders"]);
      } catch (error) {
        return unavailable(`ffmpeg could not start (${ffmpeg}): ${(error as Error).message}. Install ffmpeg and put it on PATH, or pass its path as ffmpeg.`);
      }
      if (listed.code !== 0) return unavailable(`${ffmpeg} -encoders exited with ${listed.code}: ${listed.stderr.trim().slice(-500)}`);
      const names = new Set([...listed.stdout.matchAll(/^\s*V[\w.]{5}\s+(\S+)/gm)].map(match => match[1]!));
      const formats: VideoFormat[] = [];
      for (const codec of ["h264", "vp9", "vp8"] as const) {
        const element = FFMPEG_ENCODERS[codec].find(name => names.has(name));
        if (element) formats.push({ container: codec === "h264" ? "mp4" : "webm", codec, element });
      }
      const version = (await capture(ffmpeg, ["-hide_banner", "-version"]).catch(() => undefined))?.stdout.match(/ffmpeg version (\S+)/)?.[1];
      return {
        encoder: "ffmpeg", backend: "ffmpeg", available: formats.length > 0,
        ...(formats.length ? {} : { reason: `${ffmpeg} has none of the encoders ${Object.values(FFMPEG_ENCODERS).flat().join(", ")}` }),
        ...(version ? { version } : {}),
        formats,
      };
    })();
    ffmpegProbes.set(ffmpeg, probe);
  }
  return probe;
}

function ffmpegArguments(spec: EncoderSpec, element: string, output: string): string[] {
  const rate = `${spec.fpsNumerator}/${spec.fpsDenominator}`;
  const bitrate = String(spec.bitrate);
  // No B-frames: every reader then finds frame k at k/fps (with them, Media Foundation skips the
  // MP4 edit list and GStreamer shifts negative offsets, both a few frames late), as the OS encoders write.
  const codec = element === "libx264" ? ["-c:v", "libx264", "-preset", "medium", "-bf", "0"]
    : element === "libvpx-vp9" ? ["-c:v", "libvpx-vp9", "-deadline", "good", "-cpu-used", "4", "-row-mt", "1"]
    : element === "libvpx" ? ["-c:v", "libvpx", "-deadline", "good", "-cpu-used", "4"]
    : ["-c:v", element];
  return [
    "-hide_banner", "-loglevel", "error", "-nostdin", "-y",
    "-f", "rawvideo", "-pix_fmt", "rgba", "-s", `${spec.width}x${spec.height}`, "-framerate", rate, "-i", "pipe:0",
    ...codec, "-b:v", bitrate, "-maxrate", String(Math.round(spec.bitrate * 1.5)), "-bufsize", String(spec.bitrate * 2),
    // The same BT.709 limited-range YUV 4:2:0 the OS encoders get. The encoder takes the frames'
    // colour description, so setparams gives them all of it (the -color_* options lose to it).
    "-vf", "scale=out_color_matrix=bt709:out_range=tv,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv", "-pix_fmt", "yuv420p",
    ...(spec.container === "mp4" ? ["-movflags", "+faststart", "-f", "mp4"] : ["-f", "webm"]),
    output,
  ];
}

export async function openFfmpegEncoder(spec: EncoderSpec): Promise<VideoEncoder> {
  const support = await ffmpegSupport(spec.ffmpeg);
  if (!support.available) throw new Error(support.reason);
  const element = support.formats.find(format => format.codec === spec.codec)?.element;
  if (!element) throw new Error(`${spec.ffmpeg} has no ${spec.codec} encoder (it needs one of ${FFMPEG_ENCODERS[spec.codec].join(", ")})`);
  const partial = partialPath(spec.output, process.pid);
  const child = spawn(spec.ffmpeg, ffmpegArguments(spec, element, partial), { stdio: ["pipe", "ignore", "pipe"], windowsHide: true });
  let stderr = "";
  const exited = new Promise<number>((resolve) => {
    child.once("error", (error: Error) => { stderr += error.message; resolve(-1); });
    child.once("close", (code: number | null) => resolve(code ?? -1));
  });
  child.stderr?.setEncoding("utf8");
  child.stderr?.on("data", (chunk: string) => { stderr = (stderr + chunk).slice(-4000); });
  // ffmpeg ending mid-stream breaks the pipe: the write waiting on it rejects with why it ended.
  child.stdin?.on("error", () => {});
  let exitCode: number | undefined;
  void exited.then(code => { exitCode = code; });
  const failed = (what: string) => new Error(`ffmpeg ${what}${exitCode !== undefined ? ` (exit ${exitCode})` : ""}: ${stderr.trim() || "no message"}`);
  let open = true;
  return {
    backend: "ffmpeg", container: spec.container, codec: spec.codec, element, width: spec.width, height: spec.height,
    write(rgba) {
      if (!open) return Promise.reject(new Error("The video encoder is closed"));
      checkFrame(rgba, spec.width, spec.height);
      if (exitCode !== undefined) return Promise.reject(failed("stopped"));
      // Resolves once the pipe took the frame: ffmpeg's pace holds the renderer back. A broken
      // pipe waits for ffmpeg's exit, whose output says why.
      return new Promise((resolve, reject) => {
        child.stdin!.write(rgba, (error?: Error | null) => {
          if (!error) return resolve();
          void exited.then(() => reject(failed(`did not take a frame (${error.message})`)));
        });
      });
    },
    async finish() {
      if (!open) throw new Error("The video encoder is closed");
      open = false;
      child.stdin?.end();
      if (await exited !== 0) {
        rmSync(partial, { force: true });
        throw failed(`could not finish ${spec.output}`);
      }
      renameSync(partial, spec.output);
    },
    async abort() {
      if (!open) return;
      open = false;
      child.kill();
      await exited;
      rmSync(partial, { force: true });
    },
  };
}
