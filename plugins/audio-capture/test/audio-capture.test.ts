// Needs the host library: `bun run build:native` in plugins/audio-capture.
import { afterEach, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readPluginManifest } from "../../../packages/core/src/plugins/discovery.ts";
import { openPluginLibrary } from "../../../packages/core/src/plugins/ffi.ts";
import audioCapture, { AudioCaptureError, PLUGIN_NAME, PLUGIN_VERSION, type AudioFrames, type AudioLevel } from "../src/index.ts";
import { fakeHost, hostLibrary, type FakeHost } from "./fake-host.ts";

let current: FakeHost | undefined;
const open = async (options: Parameters<typeof fakeHost>[0] = {}) => (current = await fakeHost({ fakeDevices: true, ...options }));
afterEach(async () => {
  await current?.close();
  current = undefined;
});

const thrown = (call: () => unknown): AudioCaptureError => {
  try {
    call();
  } catch (error) {
    return error as AudioCaptureError;
  }
  throw new Error("expected an AudioCaptureError");
};

/** Interleaved f32 frames: `frames` frames of `channels` channels, sample = frame + channel / 10. */
const ramp = (frames: number, channels = 1, start = 0) =>
  Float32Array.from({ length: frames * channels }, (_, index) => (start + Math.floor(index / channels)) / 1000 + (index % channels) / 10);

describe("@tarve/plugin-audio-capture", () => {
  test("package.json declares the plugin, its version and libraries", () => {
    const manifest = readPluginManifest(join(import.meta.dirname, ".."))!;
    expect(manifest.name).toBe(PLUGIN_NAME);
    expect(audioCapture.name).toBe(PLUGIN_NAME);
    expect(manifest.version).toBe(PLUGIN_VERSION);
    expect(Object.keys(manifest.native).sort()).toEqual(["android-arm64", "android-x64", "linux-x64", "win32-x64"]);
    expect(manifest.android.permissions).toEqual(["RECORD_AUDIO"]);
    expect(manifest.windows.deviceCapabilities).toEqual(["microphone"]);
  });

  test("lists the devices with the default marked and reports hot-plug", async () => {
    const { client, pump } = await open();
    expect(await client.backend()).toBe("fake");
    const devices = await client.devices();
    expect(devices.map(device => [device.id, device.isDefault, device.channels, device.sampleRate, device.kind])).toEqual([
      ["fake:mic", true, 2, 48000, "input"],
      ["fake:usb", false, 1, 16000, "input"],
    ]);
    const seen: string[][] = [];
    const off = await client.onDevicesChanged(list => seen.push(list.map(device => device.id)));
    await client.fakePlug(false);
    expect(pump()).toBe(1);
    expect(seen).toEqual([["fake:mic"]]);
    await client.fakePlug(true);
    expect(pump()).toBe(1);
    expect(seen).toEqual([["fake:mic"], ["fake:mic", "fake:usb"]]);
    off();
    await client.fakePlug(false);
    expect(pump()).toBe(0);
  });

  test("changes before the next listing make one notification", async () => {
    const { client, pump } = await open();
    await client.fakePlug(true);
    const seen: string[][] = [];
    const off = await client.onDevicesChanged(list => seen.push(list.map(device => device.id)));
    await client.devices();
    await client.fakePlug(false);
    await client.fakePlug(true);
    await client.fakePlug(false);
    expect(pump()).toBe(1);
    expect(seen).toEqual([["fake:mic"]]);
    await client.fakePlug(true);
    expect(pump()).toBe(1);
    expect(seen).toEqual([["fake:mic"], ["fake:mic", "fake:usb"]]);
    off();
  });

  test("open negotiates the format and rejects what the device cannot give", async () => {
    const { client } = await open();
    const stream = await client.open();
    expect(stream.info).toEqual({ device: { id: "fake:mic", name: "Fake microphone" }, sampleRate: 48000, channels: 2, format: "f32", bufferFrames: 480, queueFrames: 48000, latencyMs: 0 });
    expect(stream.state).toBe("opened");
    const usb = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 160, queueFrames: 640 });
    expect(usb.info).toMatchObject({ sampleRate: 16000, channels: 1, format: "i16", bufferFrames: 160, queueFrames: 640 });
    const error = (await client.open({ device: "nope" }).catch(error => error)) as AudioCaptureError;
    expect(error).toBeInstanceOf(AudioCaptureError);
    expect(error.code).toBe("not-found");
    expect(((await client.open({ channels: 12 }).catch(error => error)) as AudioCaptureError).code).toBe("format");
    expect(((await client.open({ bufferFrames: 1.5 }).catch(error => error)) as AudioCaptureError).code).toBe("format");
    stream.close();
    expect(stream.state).toBe("closed");
    expect(() => stream.start()).toThrow("closed");
  });

  test("frames arrive in batches only while running; stop drops what is queued", async () => {
    const { client, pump } = await open();
    const stream = await client.open({ device: "fake:usb", bufferFrames: 16, queueFrames: 64 });
    const batches: AudioFrames[] = [];
    stream.onFrames(batch => { batches.push(batch); });
    expect(await client.fakePush(stream, ramp(16))).toBe(0);
    stream.start();
    expect(stream.state).toBe("running");
    expect(await client.fakePush(stream, ramp(10))).toBe(10);
    expect(pump()).toBe(0);
    await client.fakePush(stream, ramp(10, 1, 10));
    expect(pump()).toBe(1);
    expect(batches.length).toBe(1);
    expect(batches[0]!.frames).toBe(20);
    expect(Array.from(batches[0]!.data)).toEqual(Array.from(ramp(20)));
    expect(batches[0]!.data).toBeInstanceOf(Float32Array);
    stream.pause();
    expect(await client.fakePush(stream, ramp(16))).toBe(0);
    stream.start();
    await client.fakePush(stream, ramp(8));
    stream.stop();
    expect(stream.stats()).toMatchObject({ state: "stopped", queued: 0, captured: 28 });
    stream.start();
    await client.fakePush(stream, ramp(16, 1, 100));
    pump();
    expect(batches.length).toBe(2);
    expect(Array.from(batches[1]!.data)).toEqual(Array.from(ramp(16, 1, 100)));
  });

  test("pausing delivers the partial batch captured so far", async () => {
    const { client, pump } = await open();
    const stream = await client.open({ device: "fake:usb", bufferFrames: 16, queueFrames: 64 });
    const batches: AudioFrames[] = [];
    stream.onFrames(batch => { batches.push(batch); });
    stream.start();
    await client.fakePush(stream, ramp(6));
    expect(pump()).toBe(0);
    stream.pause();
    expect(pump()).toBe(1);
    expect(batches.map(batch => batch.frames)).toEqual([6]);
    expect(Array.from(batches[0]!.data)).toEqual(Array.from(ramp(6)));
  });

  test("a slow consumer holds the next batch; the bounded queue drops the oldest and counts them", async () => {
    const { client, pump } = await open();
    const stream = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 16, queueFrames: 64 });
    let release!: () => void;
    let secondBatch!: () => void;
    const second = new Promise<void>(resolve => { secondBatch = resolve; });
    const batches: AudioFrames[] = [];
    stream.onFrames(batch => {
      batches.push(batch);
      if (batches.length === 1) return new Promise<void>(resolve => { release = resolve; });
      secondBatch();
    });
    stream.start();
    const frames = (start: number, count: number) => Int16Array.from({ length: count }, (_, index) => start + index);
    await client.fakePush(stream, frames(0, 16));
    pump();
    expect(batches.length).toBe(1);
    // The consumer is busy: 200 frames arrive, the queue keeps the newest 64.
    for (let start = 16; start < 216; start += 20) await client.fakePush(stream, frames(start, 20));
    pump();
    expect(batches.length).toBe(1);
    expect(stream.stats()).toMatchObject({ queued: 64, dropped: 136, captured: 216 });
    release();
    await second;
    expect(batches.length).toBe(2);
    expect(Array.from(batches[1]!.data)).toEqual(Array.from(frames(152, 64)));
    expect(batches[1]!.dropped).toBe(136);
    expect(batches[1]!.data).toBeInstanceOf(Int16Array);
  });

  test("the level meter gives per-channel peak and RMS from the native side", async () => {
    const { client, pump } = await open();
    const stream = await client.open({ bufferFrames: 16 });
    const levels: AudioLevel[] = [];
    stream.onLevel(level => levels.push(level));
    stream.start();
    // Left: a square wave of 0.5, right: 0.25 then -0.25.
    const data = new Float32Array(32);
    for (let frame = 0; frame < 16; frame++) {
      data[frame * 2] = frame % 2 ? -0.5 : 0.5;
      data[frame * 2 + 1] = frame < 8 ? 0.25 : -0.25;
    }
    await client.fakePush(stream, data);
    pump();
    expect(levels.length).toBe(1);
    expect(levels[0]!.frames).toBe(16);
    expect(levels[0]!.channels).toEqual([{ peak: 0.5, rms: 0.5 }, { peak: 0.25, rms: 0.25 }]);
    expect(levels[0]!.peak).toBe(0.5);
    expect(levels[0]!.rms).toBeCloseTo(Math.sqrt((0.25 + 0.0625) / 2), 12);
    // Levels only: no frames are queued for JavaScript.
    expect(stream.stats().queued).toBe(0);
  });

  test("without listeners nothing is queued or sent", async () => {
    const { client, pump } = await open();
    const stream = await client.open({ bufferFrames: 16 });
    stream.start();
    await client.fakePush(stream, ramp(64, 2));
    expect(pump()).toBe(0);
    expect(stream.stats()).toMatchObject({ queued: 0, captured: 64, dropped: 0 });
  });

  test("records a WAV file natively", async () => {
    const { client } = await open();
    const stream = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 16 });
    const path = join(tmpdir(), `tarve-audio-capture-${process.pid}.wav`);
    try {
      stream.record(path);
      stream.start();
      const samples = Int16Array.from({ length: 100 }, (_, index) => index * 300 - 15000);
      await client.fakePush(stream, samples);
      expect(stream.stats().recording).toEqual({ frames: 100, dropped: 0 });
      expect(stream.stopRecording()).toEqual({ frames: 100, dropped: 0, durationMs: 6.25 });
      const file = readFileSync(path);
      const view = new DataView(file.buffer, file.byteOffset, file.byteLength);
      expect(file.subarray(0, 4).toString()).toBe("RIFF");
      expect(view.getUint32(4, true)).toBe(file.length - 8);
      expect(view.getUint16(20, true)).toBe(1);
      expect(view.getUint16(22, true)).toBe(1);
      expect(view.getUint32(24, true)).toBe(16000);
      expect(view.getUint16(34, true)).toBe(16);
      expect(view.getUint32(40, true)).toBe(200);
      expect(Array.from(new Int16Array(file.buffer.slice(file.byteOffset + 44, file.byteOffset + 244)))).toEqual(Array.from(samples));
      expect(() => stream.stopRecording()).toThrow("not recording");
    } finally {
      rmSync(path, { force: true });
    }
  });

  test("a recording replaces its file only when it finishes; a second one is refused untouched", async () => {
    const { client } = await open();
    const stream = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 16 });
    const directory = mkdtempSync(join(tmpdir(), "tarve-audio-capture-"));
    const first = join(directory, "a.wav");
    const second = join(directory, "b.wav");
    writeFileSync(first, "old a");
    writeFileSync(second, "old b");
    try {
      stream.record(first);
      expect(() => stream.record(second)).toThrow("already recording");
      expect(readFileSync(second, "utf8")).toBe("old b");
      stream.start();
      await client.fakePush(stream, new Int16Array(32));
      expect(readFileSync(first, "utf8")).toBe("old a");
      expect(stream.stopRecording()).toMatchObject({ frames: 32, dropped: 0 });
      expect(readFileSync(first).subarray(0, 4).toString()).toBe("RIFF");
      expect(readdirSync(directory).sort()).toEqual(["a.wav", "b.wav"]);
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("a recording refuses up front a file it could not replace", async () => {
    const { client } = await open();
    const stream = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 16 });
    const directory = mkdtempSync(join(tmpdir(), "tarve-audio-capture-"));
    const locked = join(directory, "locked.wav");
    const folder = join(directory, "folder.wav");
    writeFileSync(locked, "old");
    chmodSync(locked, 0o444);
    mkdirSync(folder);
    try {
      expect([thrown(() => stream.record(locked)).code, thrown(() => stream.record(folder)).code]).toEqual(["denied", "invalid"]);
      expect(readFileSync(locked, "utf8")).toBe("old");
      expect(readdirSync(directory).sort()).toEqual(["folder.wav", "locked.wav"]);
    } finally {
      chmodSync(locked, 0o644);
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("a finished recording that cannot take its place is kept, and the error gives its path", async () => {
    const { client } = await open();
    const directory = mkdtempSync(join(tmpdir(), "tarve-audio-capture-"));
    const samples = Int16Array.from({ length: 32 }, (_, index) => index * 100 - 1600);
    const keptBy = async (finish: (stream: Awaited<ReturnType<typeof client.open>>) => unknown, name: string) => {
      const stream = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 16 });
      const path = join(directory, name);
      stream.record(path);
      stream.start();
      await client.fakePush(stream, samples);
      // Something takes the path meanwhile.
      mkdirSync(path);
      const error = thrown(() => finish(stream));
      expect(error).toBeInstanceOf(AudioCaptureError);
      expect(error.message).toContain(error.path!);
      const file = readFileSync(error.path!);
      expect(file.subarray(0, 4).toString()).toBe("RIFF");
      expect(file.readUInt32LE(40)).toBe(samples.byteLength);
      expect(Array.from(new Int16Array(file.buffer.slice(file.byteOffset + 44, file.byteOffset + file.length)))).toEqual(Array.from(samples));
    };
    try {
      await keptBy(stream => stream.stopRecording(), "stopped.wav");
      await keptBy(stream => stream.close(), "closed.wav");
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("recording to a file removes what ended processes left of earlier recordings to it", async () => {
    const { client } = await open();
    const stream = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 16 });
    const directory = mkdtempSync(join(tmpdir(), "tarve-audio-capture-"));
    const ended = spawnSync(process.execPath, ["-e", ""]).pid!;
    expect(ended).toBeGreaterThan(0);
    const leftover = (name: string, pid: number) => `${name}.${pid}-1.tarve-recording`;
    const kept = [leftover("take.wav", process.ppid), leftover("other.wav", ended)];
    for (const name of [leftover("take.wav", ended), ...kept]) writeFileSync(join(directory, name), "RIFF");
    try {
      stream.record(join(directory, "take.wav"));
      stream.stopRecording();
      expect(readdirSync(directory).sort()).toEqual(["take.wav", ...kept].sort());
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("a device that goes away fails the stream with `disconnected`", async () => {
    const { client, pump, reports } = await open();
    const stream = await client.open();
    const errors: AudioCaptureError[] = [];
    const off = stream.onError(error => errors.push(error));
    stream.start();
    await client.fakeFail(stream);
    pump();
    expect(errors.map(error => error.code)).toEqual(["disconnected"]);
    expect(stream.state).toBe("failed");
    expect(() => stream.start()).toThrow("disconnected");
    off();
    const other = await client.open();
    other.start();
    await client.fakeFail(other);
    pump();
    expect(reports.map(report => [report.event, (report.error as AudioCaptureError).code])).toEqual([["event:audioCapture.event", "disconnected"]]);
  });

  test("closing the app closes its streams", async () => {
    const host = await open();
    const probe = openPluginLibrary(hostLibrary(), { ac_test_open_streams: { args: [], returns: "i32" } }, "audio capture probe");
    try {
      const before = probe.symbols.ac_test_open_streams();
      const stream = await host.client.open();
      await host.client.open({ device: "fake:usb" });
      stream.start();
      expect(probe.symbols.ac_test_open_streams()).toBe(before + 2);
      await host.close();
      current = undefined;
      expect(stream.state).toBe("closed");
      expect(probe.symbols.ac_test_open_streams()).toBe(before);
    } finally {
      probe.close();
    }
  });

  test("Android asks for RECORD_AUDIO through the app's permission flow", async () => {
    const library = hostLibrary();
    const granted = await open({ target: "android-arm64", library, permissions: { check: "prompt", request: "granted" } });
    expect(await granted.client.permission()).toBe("prompt");
    const stream = await granted.client.open();
    expect(granted.asked).toEqual([["RECORD_AUDIO"]]);
    stream.close();
    await granted.close();
    const denied = await open({ target: "android-arm64", library, permissions: { check: "denied", request: "denied" } });
    const error = (await denied.client.open().catch(error => error)) as AudioCaptureError;
    expect(error.code).toBe("denied");
    expect(error.message).toContain("RECORD_AUDIO");
  });

  test("Android: an app that closes while the permission is checked opens no stream", async () => {
    const library = hostLibrary();
    const probe = openPluginLibrary(library, { ac_test_open_streams: { args: [], returns: "i32" } }, "audio capture probe");
    try {
      const before = probe.symbols.ac_test_open_streams();
      let answer!: () => void;
      const answered = new Promise<void>(resolve => { answer = resolve; });
      const host = await open({ target: "android-arm64", library, beforeCheck: () => answered });
      // The library is loaded, so its close leaves this open behind.
      await host.client.backend();
      const opening = host.client.open().catch(error => error);
      await host.close();
      current = undefined;
      answer();
      expect(await opening).toMatchObject({ name: "AudioCaptureError", code: "closed" });
      expect(probe.symbols.ac_test_open_streams()).toBe(before);
    } finally {
      probe.close();
    }
  });

  test("macOS answers `unsupported`", async () => {
    const { client } = await open({ target: "darwin-arm64" });
    const error = (await client.devices().catch(error => error)) as AudioCaptureError;
    expect(error).toBeInstanceOf(AudioCaptureError);
    expect(error.code).toBe("unsupported");
    expect(((await client.open().catch(error => error)) as AudioCaptureError).code).toBe("unsupported");
  });

  test("fake commands need fake devices", async () => {
    const { client } = await open({ fakeDevices: false });
    expect(((await client.fakePlug(true).catch(error => error)) as AudioCaptureError).code).toBe("invalid");
  });
});
