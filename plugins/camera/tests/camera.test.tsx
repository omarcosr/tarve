// The plugin over its native library's fake cameras (no hardware): build the library first,
// `bun run --cwd plugins/camera build:native` (the root `bun run test:plugins camera` does).
import { afterEach, beforeAll, describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { Text, Window, createApp, definePlugin, hostPluginTarget, readPluginManifest, type AppHandle, type NativeBridge, type PluginContext } from "@tarve/core";
import camera, { CameraError, createCameraPlugin, type CameraSession } from "../src/index";
import { CAMERA_ABI_VERSION } from "../src/native";
import { jpegInfo, readPng, uprightPixel } from "./images";

const root = `${import.meta.dirname}/..`;
const manifest = readPluginManifest(root)!;
const target = hostPluginTarget();
// Targets the plugin ships a library for run everything against it; others (macOS) must answer `unsupported`.
const library = target && manifest.native[target];
if (library && !existsSync(library)) throw new Error(`build the camera library first (bun run --cwd plugins/camera build:native): ${library} is missing`);

const bridge: NativeBridge = {
  start(_document, onEvent) { onEvent({ type: "ready" }); },
  send() {},
  join() {},
};

const fake = createCameraPlugin({ source: "fake" });
let app: AppHandle;
const opened: number[] = [];
const cam = () => fake.client(app);
const open = async (options: Parameters<ReturnType<typeof cam>["open"]>[0]) => {
  const session = await cam().open(options);
  opened.push(session.session);
  return session;
};

beforeAll(async () => {
  app = createApp(() => <Window title="camera"><Text>camera</Text></Window>, { bridge, plugins: [fake] });
  await app.ready;
});
afterEach(async () => {
  await Promise.all(opened.splice(0).map(session => cam().close(session)));
});

/** Studio-range colors come back within a few steps of the full-range ones. */
const near = (actual: number[], expected: number[]) => actual.every((value, index) => Math.abs(value - expected[index]!) <= 12);

/**
 * What `promise` rejects with. Not `expect(promise).rejects`: up to Bun 1.4.5 it waits in a nested
 * event loop, and on Windows one entered from a pipe read (where async symbols' results arrive)
 * never sees the next read, so the test and every later call hang.
 */
async function rejection(promise: Promise<unknown>): Promise<unknown> {
  try {
    await promise;
  } catch (error) {
    return error;
  }
  throw new Error("expected a rejection");
}

describe.if(!library)(`@tarve/plugin-camera on ${target ?? "this platform"} (no library)`, () => {
  test("every call answers unsupported", async () => {
    await expect(cam().list()).rejects.toMatchObject({ name: "CameraError", code: "unsupported" });
    await expect(cam().open({})).rejects.toMatchObject({ code: "unsupported" });
    await expect(cam().permission()).rejects.toMatchObject({ code: "unsupported" });
  });
});

describe("@tarve/plugin-camera package", () => {
  test("package.json declares the plugin, its libraries and Android's CAMERA permission", () => {
    expect(manifest.name).toBe("@tarve/plugin-camera");
    expect(Object.keys(manifest.native).sort()).toEqual(["android-arm64", "android-x64", "linux-x64", "win32-x64"]);
    expect(manifest.android.permissions).toEqual(["CAMERA"]);
    expect(camera.namespace).toBe("camera");
  });

  test("setup does not load the library: an app that never uses the camera pays nothing", async () => {
    let loads = 0;
    const ctx = {
      name: "@tarve/plugin-camera", target: hostPluginTarget(),
      loadLibrary: () => { loads++; throw new Error("not here"); },
      events: () => ({ on: () => () => {} }),
      onClosed: () => () => {},
    } as unknown as PluginContext;
    const commands = await camera.setup(ctx);
    expect(loads).toBe(0);
    await expect(commands!.list()).rejects.toThrow("not here");
    expect(loads).toBe(1);
  });

  test("on Android a camera streams only while the app is active", async () => {
    type State = "active" | "inactive" | "background";
    const encoder = new TextEncoder();
    const results = new Map<number, Uint8Array>();
    let handles = 0;
    const result = (value: unknown) => { results.set(++handles, encoder.encode(JSON.stringify(value))); return handles; };
    const pauses: [number, number][] = [];
    let sessions = 0;
    const symbols = {
      camera_abi_version: () => CAMERA_ABI_VERSION,
      camera_init: () => 0,
      camera_open: async () => result({ session: ++sessions }),
      camera_pause: async (session: number, paused: number) => { pauses.push([session, paused]); return result({}); },
      camera_close: async () => result({}),
      camera_result_size: (handle: number) => BigInt(results.get(handle)!.byteLength),
      camera_result_take: (handle: number, bytes: Uint8Array) => { bytes.set(results.get(handle)!); results.delete(handle); return BigInt(bytes.byteLength); },
    };
    let state: State = "inactive";
    const listeners = new Set<(state: State) => void>();
    const change = (next: State) => { state = next; for (const listener of listeners) listener(next); };
    let closing!: () => Promise<void>;
    const ctx = {
      name: "@tarve/plugin-camera", target: "android-x64",
      app: { onLifecycleChange(listener: (state: State) => void) { listeners.add(listener); listener(state); return () => { listeners.delete(listener); }; } },
      loadLibrary: () => ({ symbols, close() {} }),
      emitAddress: () => 0n,
      events: () => ({ on: () => () => {} }),
      onClosed: (hook: () => Promise<void>) => { closing = hook; return () => {}; },
    } as unknown as PluginContext;
    const commands = (await createCameraPlugin().setup(ctx))!;

    // A camera opened while the app is not active is paused by the time it opens.
    await commands.open({});
    expect(pauses).toEqual([[1, 1]]);
    change("background");
    change("active");
    change("inactive");
    await commands.open({});
    change("active");
    await closing();
    expect(pauses).toEqual([[1, 1], [1, 0], [1, 1], [2, 1], [1, 0], [2, 0]]);
    expect(listeners.size).toBe(0);
  });

  test("an app that closes while calls are under way waits for none behind a permission prompt, and none reads the closed library", async () => {
    const encoder = new TextEncoder();
    const results = new Map<number, Uint8Array>();
    let handles = 0;
    const result = (value: unknown) => { results.set(++handles, encoder.encode(JSON.stringify(value))); return handles; };
    let unloaded = false;
    const used: string[] = [];
    let answer!: () => void;
    const prompt = new Promise<void>(resolve => { answer = resolve; });
    // As the library's worker runs them: one at a time, in order (native/src/bridge/entry_points.rs).
    let worker: Promise<unknown> = Promise.resolve();
    const queued = (value: unknown, until?: Promise<void>) => () => {
      const call = worker.then(() => until).then(() => result(value));
      worker = call;
      return call;
    };
    const symbols = {
      camera_abi_version: () => CAMERA_ABI_VERSION,
      camera_init: () => 0,
      camera_open: queued({ session: 1 }),
      camera_close: queued({}),
      camera_list: queued({ backend: "fake", recording: false, devices: [] }),
      camera_photo: queued("picture"),
      camera_record_start: queued({}),
      camera_record_stop: queued({}),
      camera_permission: queued({ state: "granted" }, prompt),
      camera_result_size: (handle: number) => { if (unloaded) used.push("size"); return BigInt(results.get(handle)!.byteLength); },
      camera_result_take: (handle: number, bytes: Uint8Array) => { if (unloaded) used.push("take"); bytes.set(results.get(handle)!); return BigInt(bytes.byteLength); },
    };
    let closing!: () => Promise<void>;
    const ctx = {
      name: "@tarve/plugin-camera", target: "linux-x64", app: {},
      loadLibrary: () => ({ symbols, close() {} }),
      emitAddress: () => 0n,
      events: () => ({ on: () => () => {} }),
      onClosed: (hook: () => Promise<void>) => { closing = hook; return () => {}; },
    } as unknown as PluginContext;
    const commands = (await createCameraPlugin().setup(ctx))!;
    const { session } = await commands.open({});
    const pending = [
      commands.requestPermission(), commands.list(), commands.permission(), commands.photo(session),
      commands.startRecording(session, "clip.mp4"), commands.stopRecording(session),
    ].map(call => rejection(call));
    const closed = commands.close(session);

    // The host closes the library once the listener settles (packages/core/src/plugins/index.ts).
    await closing();
    unloaded = true;
    answer();
    for (const error of await Promise.all(pending)) expect(error).toMatchObject({ code: "failed", message: "camera: the app has closed" });
    await closed;
    expect(used).toEqual([]);
  });
});

describe.if(!!library)("@tarve/plugin-camera over the fake cameras", () => {
  test("lists cameras with their facing, mounting and formats", async () => {
    const list = await cam().list();
    expect(list.backend).toBe("fake");
    expect(list.recording).toBe(false);
    expect(list.devices.map(device => [device.id, device.facing, device.orientation])).toEqual([["fake:front", "front", 0], ["fake:back", "back", 90]]);
    expect(list.devices[0]!.formats).toEqual([
      { width: 1920, height: 1080, fps: [30], pixelFormat: "nv12" },
      { width: 1280, height: 720, fps: [30, 15], pixelFormat: "nv12" },
      { width: 640, height: 480, fps: [30], pixelFormat: "nv12" },
    ]);
  });

  test("opens the camera and format closest to the preferences", async () => {
    const back = await open({ facing: "back", width: 1280, height: 720, fps: 15 });
    expect([back.device, back.width, back.height, back.fps, back.facing, back.orientation]).toEqual(["fake:back", 1280, 720, 15, "back", 90]);
    const near720 = await open({ device: "fake:front", width: 1000, height: 700 });
    expect([near720.device, near720.width, near720.height, near720.fps]).toEqual(["fake:front", 1280, 720, 30]);
    expect(await rejection(cam().open({ device: "nope" }))).toMatchObject({ name: "CameraError", code: "notFound" });
  });

  test("facing is a preference: with no camera facing that way the first opens and says how it faces", async () => {
    const other = await open({ facing: "external" });
    expect([other.device, other.facing]).toEqual(["fake:front", "front"]);
  });

  test("an app that closes while a camera opens closes the camera once it is open", async () => {
    let emit: Parameters<NativeBridge["start"]>[1] | undefined;
    const closingBridge: NativeBridge = {
      start(_document, onEvent) { emit = onEvent; onEvent({ type: "ready" }); },
      send(command) { if (command.type === "close") queueMicrotask(() => emit?.({ type: "closed" })); },
      join() {},
    };
    // Its onClosed runs after the camera plugin's, so the camera's cleanup is over by then.
    let cleaned!: () => void;
    const cleanedUp = new Promise<void>(resolve => { cleaned = resolve; });
    const after = definePlugin({ name: "after-camera", version: "1.0.0", setup(ctx) { ctx.onClosed(() => cleaned()); } });
    const plugin = createCameraPlugin({ source: "fake" });
    const closing = createApp(() => <Window title="closing"><Text>closing</Text></Window>, { bridge: closingBridge, plugins: [plugin, after] });
    await closing.ready;
    const opening = plugin.client(closing).open({});
    closing.close();
    const session = await opening;
    await cleanedUp;
    // The library is shared with this file's app, which sees the session gone: no camera runs on.
    expect(await rejection(cam().stats(session.session))).toMatchObject({ code: "notFound" });
  });

  test("a PNG photo stores the sensor's picture with the EXIF turn that stands it upright", async () => {
    const back = await open({ facing: "back", width: 640, height: 480 });
    const png = readPng(await cam().photo(back.session, { format: "png" }));
    // As the sensor took it, mounted at 90°: EXIF 6, turn 90° clockwise to view.
    expect([png.width, png.height, png.orientation]).toEqual([640, 480, 6]);
    // Upright: red, green / blue, white (the bar crosses the white quadrant right of 53%).
    const [w, h] = [480, 640];
    expect(near(uprightPixel(png, 6, w / 4, h / 4), [255, 0, 0])).toBe(true);
    expect(near(uprightPixel(png, 6, (3 * w) / 4, h / 4), [0, 255, 0])).toBe(true);
    expect(near(uprightPixel(png, 6, w / 4, (3 * h) / 4), [0, 0, 255])).toBe(true);
    expect(near(uprightPixel(png, 6, Math.floor(w * 0.52), (3 * h) / 4), [255, 255, 255])).toBe(true);
    expect((await cam().stats(back.session)).frames).toBeGreaterThan(0);
  });

  test("a JPEG photo follows the device's turn and the mirror asked for", async () => {
    const front = await open({ facing: "front", width: 1280, height: 720 });
    const plain = jpegInfo(await cam().photo(front.session, { quality: 80 }));
    expect(plain).toEqual({ width: 1280, height: 720, orientation: 1 });
    expect(jpegInfo(await cam().photo(front.session, { mirror: true })).orientation).toBe(2);
    // Camera2's arithmetic: a front camera sees the device turn the other way (0 - 90 = 270 → EXIF 8).
    await cam().setRotation(front.session, 90);
    expect(jpegInfo(await cam().photo(front.session)).orientation).toBe(8);
    const back = await open({ facing: "back", width: 640, height: 480 });
    await cam().setRotation(back.session, 90);
    // Back camera at 90° on a device turned 90°: 180° (EXIF 3).
    expect(jpegInfo(await cam().photo(back.session)).orientation).toBe(3);
  });

  test("closed sessions and unsupported calls answer with their code", async () => {
    const session: CameraSession = await cam().open({});
    await cam().close(session.session);
    expect(await rejection(cam().stats(session.session))).toMatchObject({ code: "notFound" });
    expect(await rejection(cam().photo(session.session))).toMatchObject({ code: "notFound" });
    await cam().close(session.session);
    const live = await open({});
    const error = await cam().startRecording(live.session, `${import.meta.dirname}/never.mp4`).catch((error: unknown) => error);
    expect(error).toBeInstanceOf(CameraError);
    expect((error as CameraError).code).toBe("unsupported");
    expect(await rejection(cam().preview(live.session, { type: "ready", width: 10, height: 10, scale: 1, handle: "1", handleType: "X11Window" }))).toMatchObject({ code: "unsupported" });
  });

  test("permission on a desktop comes from the camera stack", async () => {
    expect(await cam().permission()).toBe("granted");
    expect(await cam().requestPermission()).toBe("granted");
  });
});
