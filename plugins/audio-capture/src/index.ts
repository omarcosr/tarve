// @tarve/plugin-audio-capture: microphone capture for Tarve apps.
//
//   import audioCapture from "@tarve/plugin-audio-capture";
//   const app = createApp(View, { plugins: [audioCapture] });
//   const mic = audioCapture.client(app);
//   const stream = await mic.open({ sampleRate: 48000, channels: 1, format: "f32" });
//   stream.onLevel(level => { meter = level.peak; app.update(); });
//   stream.start();
//
// The native library (native/) captures on its own audio thread (WASAPI, PulseAudio/PipeWire,
// AAudio), measures the level, records WAV and keeps a bounded queue; JavaScript reads it when the
// library says a batch is ready. Nothing is loaded until the first call.
import { definePlugin, type NativeLibrarySource, type PermissionState, type PluginContext } from "@tarve/core";
import {
  CHANNEL, EVENT_DEVICES, EVENT_ERROR, EVENT_READY, EVENT_RECORD_ERROR, NATIVE_ABI_VERSION, STAT, STATES, SYMBOLS, bytesOf, cString, readText,
} from "./native";
import manifest from "../package.json";

export const PLUGIN_NAME = "@tarve/plugin-audio-capture";
export const PLUGIN_VERSION: string = manifest.version;

export type AudioSampleFormat = "f32" | "i16";

export type AudioCaptureErrorCode =
  /** No backend on this platform (macOS), or the runtime has no FFI. */
  | "unsupported"
  /** The microphone permission is missing (Android RECORD_AUDIO, Windows privacy settings). */
  | "denied"
  | "not-found"
  /** The device is in exclusive use by another app, the stream is already recording, or (Windows) a program holds the recording's file open. */
  | "busy"
  /** The device cannot give the requested rate, channels or sample format. */
  | "format"
  /** The device went away while capturing. */
  | "disconnected"
  /** The audio service is not running (no PulseAudio/PipeWire server). */
  | "unavailable"
  | "closed"
  | "invalid"
  | "failed";

export class AudioCaptureError extends Error {
  override readonly name = "AudioCaptureError";
  constructor(
    readonly code: AudioCaptureErrorCode,
    message: string,
    /** `stopRecording`/`close`: the finished recording, kept here because it could not be put at its path. */
    readonly path?: string,
  ) {
    super(message);
  }
}

interface ErrorJson {
  code: AudioCaptureErrorCode;
  message: string;
  path?: string;
}

const errorOf = ({ code, message, path }: ErrorJson): AudioCaptureError => new AudioCaptureError(code, message, path);

export interface AudioInputDevice {
  /** Pass to `open({ device })`. */
  id: string;
  name: string;
  /** The system's default input. */
  isDefault: boolean;
  /** "monitor": what a playback device plays (PulseAudio/PipeWire monitor sources). */
  kind: "input" | "monitor";
  /** The device's own format, where the system tells it (not on Android). */
  channels?: number;
  sampleRate?: number;
}

export interface AudioCaptureOptions {
  /** A device id from `devices()`; default: the system's default input. */
  device?: string;
  /** Default: the device's rate. Windows and Linux resample to any rate; Android takes what the device gives. */
  sampleRate?: number;
  /** 1-8; default: the device's channel count (Android: 1). */
  channels?: number;
  /** Default "f32" (-1..1); "i16" is 16-bit PCM. */
  format?: AudioSampleFormat;
  /** Frames per batch: frames and levels arrive about this often. Default 10 ms. */
  bufferFrames?: number;
  /**
   * Frames held for a slow consumer; past this the oldest are dropped and counted
   * (`AudioFrames.dropped`). Default 1 s (at least 4 batches), at most 60 s.
   */
  queueFrames?: number;
}

export interface AudioStreamInfo {
  device: { id: string; name: string };
  sampleRate: number;
  channels: number;
  format: AudioSampleFormat;
  bufferFrames: number;
  queueFrames: number;
  /** What the device and system buffers add, by the backend's own report. */
  latencyMs: number;
}

export interface AudioLevel {
  /** Highest absolute sample since the last level, 0..1, over every channel. */
  peak: number;
  /** Root mean square over every channel, 0..1. */
  rms: number;
  channels: { peak: number; rms: number }[];
  /** Frames measured. */
  frames: number;
}

export interface AudioFrames {
  /** Interleaved samples: Float32Array for "f32", Int16Array for "i16". Yours to keep. */
  data: Float32Array | Int16Array;
  frames: number;
  channels: number;
  sampleRate: number;
  /** Frames dropped since the stream opened because the consumer fell behind. */
  dropped: number;
  /** How long the oldest of these frames waited in the queue, ms. */
  waitedMs: number;
}

export type AudioStreamState = (typeof STATES)[number] | "closed";

export interface AudioCaptureStats {
  state: AudioStreamState;
  /** Frames the device delivered while running. */
  captured: number;
  /** Frames dropped because the consumer fell behind. */
  dropped: number;
  /** Frames waiting for the consumer. */
  queued: number;
  /** Times the device reported lost data (Windows, Android). */
  glitches: number;
  /** Device and system buffering, ms. */
  deviceLatencyMs: number;
  recording: { frames: number; dropped: number } | null;
}

export interface AudioRecording {
  frames: number;
  /** Frames captured while recording but not written: the library or the disk fell behind, or the file reached 4 GiB. */
  dropped: number;
  durationMs: number;
}

export interface AudioStream {
  readonly info: AudioStreamInfo;
  readonly state: AudioStreamState;
  /** Starts or resumes capturing. */
  start(): void;
  /** Stops capturing; queued frames are still delivered. */
  pause(): void;
  /** Stops capturing and drops queued frames; `start` starts again. */
  stop(): void;
  /** Releases the device and finishes a recording (failing as `stopRecording` does). */
  close(): void;
  /**
   * Batches of frames. A listener returning a Promise holds the next batch until it settles;
   * meanwhile the library queues up to `queueFrames` and then drops the oldest.
   */
  onFrames(listener: (batch: AudioFrames) => void | Promise<void>): () => void;
  /** The native level meter, once per batch. */
  onLevel(listener: (level: AudioLevel) => void): () => void;
  /** The device failed (`disconnected`…) or a recording could not be written. Without listeners the error goes to the app's onError. */
  onError(listener: (error: AudioCaptureError) => void): () => void;
  /**
   * Writes what is captured from now on to a WAV file (16-bit PCM or 32-bit float, as the stream),
   * which replaces `path` once finished. Throws when `path` could not be replaced: a directory
   * (`invalid`), read-only (`denied`), or (Windows) open in a program that does not let it be
   * replaced (`busy`).
   */
  record(path: string): void;
  /** Throws, with the finished recording's `path`, when it could not be put at its path after all. */
  stopRecording(): AudioRecording;
  stats(): AudioCaptureStats;
}

export interface AudioCapturePluginOptions {
  /**
   * Fake devices instead of the system's: a stereo 48 kHz default and a mono 16 kHz one that
   * `fakePlug` plugs in and out; frames come from `fakePush`. For tests and machines without a microphone.
   */
  fakeDevices?: boolean;
  /** Where the native library is (default: the one `tarve build` embedded, else package.json `tarve.native`). */
  library?: NativeLibrarySource;
}

const NO_FRAMES = new Uint8Array(0);
const SUPPORTED_TARGETS = new Set(["win32-x64", "win32-arm64", "linux-x64", "linux-arm64", "android-arm64", "android-x64"]);
const RECORD_AUDIO = "RECORD_AUDIO";

type Library = ReturnType<typeof loadLibrary>;
const loadLibrary = (ctx: PluginContext, source: NativeLibrarySource | undefined) => ctx.loadLibrary(source, SYMBOLS);

interface StreamEntry {
  id: number;
  info: AudioStreamInfo;
  frameBytes: number;
  /** Where `ac_read` puts frames: empty unless the stream has frames listeners. */
  scratch: Uint8Array;
  stats: Float64Array;
  statBytes: Uint8Array;
  closed: boolean;
  frames: Set<(batch: AudioFrames) => void | Promise<void>>;
  levels: Set<(level: AudioLevel) => void>;
  errors: Set<(error: AudioCaptureError) => void>;
  /** A frames listener's Promise is pending: the next read waits for it. */
  busy: boolean;
  pending: boolean;
}

export function createAudioCapture(options: AudioCapturePluginOptions = {}) {
  return definePlugin({
    name: PLUGIN_NAME,
    version: PLUGIN_VERSION,
    namespace: "audioCapture",
    root: import.meta.dirname,
    setup(ctx) {
      const android = ctx.target?.startsWith("android-") ?? false;
      const supported = ctx.target !== undefined && SUPPORTED_TARGETS.has(ctx.target);
      const streams = new Map<number, StreamEntry>();
      const deviceListeners = new Set<(devices: AudioInputDevice[]) => void>();
      let library: Library | undefined;

      const lib = (): Library["symbols"] => {
        if (library) return library.symbols;
        if (!supported) throw new AudioCaptureError("unsupported", `Audio capture is available on Windows, Linux and Android, not ${ctx.target ?? `${process.platform}-${process.arch}`}`);
        const opened = loadLibrary(ctx, options.library);
        const abi = opened.symbols.ac_abi_version();
        if (abi !== NATIVE_ABI_VERSION) {
          opened.close();
          throw new AudioCaptureError("failed", `${PLUGIN_NAME}: native library ABI ${abi}, expected ${NATIVE_ABI_VERSION}`);
        }
        opened.symbols.ac_fake(options.fakeDevices ? 1 : 0);
        ctx.events(CHANNEL).on(onEvent);
        opened.symbols.ac_init(ctx.emitAddress());
        library = opened;
        return opened.symbols;
      };

      const lastError = (): AudioCaptureError => {
        const json = readText((buffer, capacity) => lib().ac_error(buffer, capacity), 512);
        return errorOf(json ? JSON.parse(json) as ErrorJson : { code: "failed", message: "Audio capture failed" });
      };
      const check = (result: number): number => {
        if (result < 0) throw lastError();
        return result;
      };
      const text = (call: (buffer: Uint8Array, capacity: number) => number, initial: number) =>
        readText((buffer, capacity) => check(call(buffer, capacity)), initial);

      const devices = (): AudioInputDevice[] => JSON.parse(text((buffer, capacity) => lib().ac_devices(buffer, capacity), 4096));

      const permission = async (): Promise<PermissionState> => {
        if (android) return (await ctx.app.checkPermissions([RECORD_AUDIO]))[RECORD_AUDIO] ?? "prompt";
        return lib().ac_permission() === 1 ? "denied" : "granted";
      };

      function deliver(entry: StreamEntry): void {
        const symbols = lib();
        const bytes = symbols.ac_read(entry.id, entry.scratch, entry.scratch.length, entry.statBytes);
        if (bytes < 0) return;
        const stats = entry.stats;
        const channels = stats[STAT.channels]!;
        if (entry.levels.size && stats[STAT.levelFrames]! > 0) {
          const level: AudioLevel = {
            peak: stats[STAT.peak]!,
            rms: stats[STAT.rms]!,
            channels: Array.from({ length: channels }, (_, channel) => ({ peak: stats[STAT.channelPeak + channel]!, rms: stats[STAT.channelRms + channel]! })),
            frames: stats[STAT.levelFrames]!,
          };
          for (const listener of [...entry.levels]) listener(level);
        }
        if (!bytes || !entry.frames.size) return;
        const copy = entry.scratch.slice(0, bytes).buffer;
        const batch: AudioFrames = {
          data: entry.info.format === "f32" ? new Float32Array(copy) : new Int16Array(copy),
          frames: bytes / entry.frameBytes,
          channels: entry.info.channels,
          sampleRate: entry.info.sampleRate,
          dropped: stats[STAT.dropped]!,
          waitedMs: stats[STAT.deliveryLatencyMs]!,
        };
        const waits: Promise<void>[] = [];
        for (const listener of [...entry.frames]) {
          const result = listener(batch);
          if (result && typeof (result as Promise<void>).then === "function") waits.push(result as Promise<void>);
        }
        if (!waits.length) return;
        entry.busy = true;
        void Promise.allSettled(waits).then(results => {
          entry.busy = false;
          if (entry.pending && !entry.closed) {
            entry.pending = false;
            deliver(entry);
          }
          for (const result of results) {
            if (result.status === "rejected") queueMicrotask(() => { throw result.reason; });
          }
        });
      }

      function fail(entry: StreamEntry, error: AudioCaptureError): void {
        if (!entry.errors.size) throw error;
        for (const listener of [...entry.errors]) listener(error);
      }

      function onEvent(data: Uint8Array): void {
        const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
        const kind = view.getUint8(0);
        if (kind === EVENT_DEVICES) {
          if (deviceListeners.size) {
            const list = devices();
            for (const listener of [...deviceListeners]) listener(list);
          }
          return;
        }
        const entry = streams.get(view.getUint32(1, true));
        if (!entry || entry.closed) return;
        if (kind === EVENT_READY) {
          if (entry.busy) entry.pending = true;
          else deliver(entry);
        } else if (kind === EVENT_ERROR || kind === EVENT_RECORD_ERROR) {
          fail(entry, errorOf(JSON.parse(new TextDecoder().decode(data.subarray(5))) as ErrorJson));
        }
      }

      const recording = new Set<number>();
      const statsOf = (entry: StreamEntry): AudioCaptureStats => {
        if (entry.closed) return { state: "closed", captured: 0, dropped: 0, queued: 0, glitches: 0, deviceLatencyMs: entry.info.latencyMs, recording: null };
        check(lib().ac_stats(entry.id, entry.statBytes));
        const stats = entry.stats;
        return {
          state: STATES[stats[STAT.state]!] ?? "failed",
          captured: stats[STAT.captured]!,
          dropped: stats[STAT.dropped]!,
          queued: stats[STAT.queued]!,
          glitches: stats[STAT.glitches]!,
          deviceLatencyMs: stats[STAT.deviceLatencyMs]!,
          recording: recording.has(entry.id) ? { frames: stats[STAT.recorded]!, dropped: stats[STAT.recordDropped]! } : null,
        };
      };

      const entries = new WeakMap<AudioStream, StreamEntry>();
      function makeStream(entry: StreamEntry): AudioStream {
        const live = () => {
          if (entry.closed) throw new AudioCaptureError("closed", "The audio stream is closed");
          return lib();
        };
        const deliverySettings = () => {
          if (entry.closed) return;
          // One read may drain the whole queue.
          if (!entry.frames.size) entry.scratch = NO_FRAMES;
          else if (entry.scratch === NO_FRAMES) entry.scratch = new Uint8Array(entry.info.queueFrames * entry.frameBytes);
          check(lib().ac_deliver(entry.id, entry.frames.size ? 1 : 0, entry.levels.size ? 1 : 0));
        };
        const listen = <T>(set: Set<T>, listener: T, settings: boolean) => {
          if (typeof listener !== "function") throw new TypeError("A listener must be a function");
          set.add(listener);
          if (settings && set.size === 1) deliverySettings();
          return () => {
            if (set.delete(listener) && settings && set.size === 0) deliverySettings();
          };
        };
        const stream: AudioStream = {
          info: entry.info,
          get state() { return entry.closed ? "closed" : statsOf(entry).state; },
          start() { check(live().ac_start(entry.id)); },
          pause() { check(live().ac_pause(entry.id)); },
          stop() { check(live().ac_stop(entry.id)); },
          close() {
            if (entry.closed) return;
            entry.closed = true;
            streams.delete(entry.id);
            recording.delete(entry.id);
            check(lib().ac_close(entry.id));
          },
          onFrames: listener => listen(entry.frames, listener, true),
          onLevel: listener => listen(entry.levels, listener, true),
          onError: listener => listen(entry.errors, listener, false),
          record(path) {
            if (typeof path !== "string" || !path) throw new TypeError("record needs a file path");
            check(live().ac_record(entry.id, cString(path)));
            recording.add(entry.id);
          },
          stopRecording() {
            const result = new Float64Array(2);
            check(live().ac_record_stop(entry.id, bytesOf(result)));
            recording.delete(entry.id);
            return { frames: result[0]!, dropped: result[1]!, durationMs: result[0]! * 1000 / entry.info.sampleRate };
          },
          stats: () => statsOf(entry),
        };
        entries.set(stream, entry);
        return stream;
      }

      const streamOf = (stream: AudioStream): StreamEntry => {
        const entry = entries.get(stream);
        if (!entry || entry.closed) throw new AudioCaptureError("closed", "The audio stream is closed");
        return entry;
      };
      const fakeOnly = () => {
        if (!options.fakeDevices) throw new AudioCaptureError("invalid", "fake* commands need createAudioCapture({ fakeDevices: true })");
        return lib();
      };

      let appClosed = false;
      ctx.onClosed(() => {
        appClosed = true;
        for (const entry of [...streams.values()]) {
          entry.closed = true;
          library?.symbols.ac_close(entry.id);
        }
        streams.clear();
        if (deviceListeners.size) library?.symbols.ac_watch(0);
        deviceListeners.clear();
      });

      return {
        /** The capture backend: "wasapi", "pulse", "aaudio" or "fake". */
        backend: (): string => text((buffer, capacity) => lib().ac_backend(buffer, capacity), 32),
        /** Input devices, the system default marked. */
        devices,
        /** Calls `listener` with the new list when devices are plugged in or out or the default changes; returns its removal. */
        onDevicesChanged(listener: (devices: AudioInputDevice[]) => void): () => void {
          if (typeof listener !== "function") throw new TypeError("onDevicesChanged needs a function");
          if (!deviceListeners.size) check(lib().ac_watch(1));
          deviceListeners.add(listener);
          return () => {
            if (deviceListeners.delete(listener) && !deviceListeners.size && library) library.symbols.ac_watch(0);
          };
        },
        /** "granted", "denied" (Android: the user refused; Windows: the privacy settings block this app) or "prompt" (Android, not asked yet). */
        permission,
        /** Android shows the system prompt; elsewhere the same as `permission`. */
        async requestPermission(): Promise<PermissionState> {
          if (android) return (await ctx.app.requestPermissions([RECORD_AUDIO]))[RECORD_AUDIO] ?? "denied";
          return permission();
        },
        /** Opens an input device (Android asks for the microphone permission first, once). */
        async open(openOptions: AudioCaptureOptions = {}): Promise<AudioStream> {
          // Windows: ac_open checks the privacy settings that apply to this app (packaged or not).
          if (android) {
            let state = await permission();
            if (state === "prompt") state = (await ctx.app.requestPermissions([RECORD_AUDIO]))[RECORD_AUDIO] ?? "denied";
            if (state !== "granted") throw new AudioCaptureError("denied", "Microphone permission denied: the user did not allow RECORD_AUDIO");
          }
          // The app may close while the permission is asked for: nothing would close a stream opened after that.
          if (appClosed) throw new AudioCaptureError("closed", "The app has closed");
          const format = openOptions.format ?? "f32";
          if (format !== "f32" && format !== "i16") throw new AudioCaptureError("format", `format must be "f32" or "i16", not ${String(format)}`);
          const count = (name: "sampleRate" | "channels" | "bufferFrames" | "queueFrames") => {
            const value = openOptions[name];
            if (value === undefined) return 0;
            if (typeof value !== "number" || !Number.isInteger(value) || value <= 0) throw new AudioCaptureError("format", `${name} must be a positive integer`);
            return value;
          };
          const out = new Uint8Array(2048);
          const request = Uint32Array.of(count("sampleRate"), count("channels"), format === "f32" ? 0 : 1, count("bufferFrames"), count("queueFrames"));
          const id = check(lib().ac_open(cString(openOptions.device ?? ""), bytesOf(request), out, out.length));
          const opened = JSON.parse(new TextDecoder().decode(out.subarray(0, out.indexOf(0)))) as AudioStreamInfo & { stream: number };
          const info: AudioStreamInfo = {
            device: opened.device, sampleRate: opened.sampleRate, channels: opened.channels, format: opened.format,
            bufferFrames: opened.bufferFrames, queueFrames: opened.queueFrames, latencyMs: opened.latencyMs,
          };
          const frameBytes = info.channels * (info.format === "f32" ? 4 : 2);
          const stats = new Float64Array(STAT.length);
          const entry: StreamEntry = {
            id, info, frameBytes, scratch: NO_FRAMES, stats, statBytes: bytesOf(stats), closed: false,
            frames: new Set(), levels: new Set(), errors: new Set(), busy: false, pending: false,
          };
          streams.set(id, entry);
          return makeStream(entry);
        },
        /** Fake devices: feeds interleaved frames to a stream as its device would; returns the frames taken (0 unless running). */
        fakePush(stream: AudioStream, data: Float32Array | Int16Array): number {
          const symbols = fakeOnly();
          return check(symbols.ac_fake_push(streamOf(stream).id, bytesOf(data), data.byteLength));
        },
        /** Fake devices: the stream's device is unplugged. */
        fakeFail(stream: AudioStream): void {
          check(fakeOnly().ac_fake_fail(streamOf(stream).id));
        },
        /** Fake devices: plugs the second device in or out. */
        fakePlug(present: boolean): void {
          check(fakeOnly().ac_fake_plug(present ? 1 : 0));
        },
      };
    },
  });
}

/** The plugin with the system's devices. */
const audioCapture = createAudioCapture();
export default audioCapture;
