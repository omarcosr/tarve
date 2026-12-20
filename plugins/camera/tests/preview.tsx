// The live preview on screen: the fake back camera (mounted at 90°, as phones mount theirs) drawn
// by the library's capture thread straight into a `<surface>`, upright and filling it. `--cpu`
// (default) runs the CPU renderer, whose surfaces take `TarveFrames` pictures, and reads the
// window back with app.capture; `--gpu` the GPU renderer: Windows' composition swap chain
// (`ISwapChainPanelNative`, read from the screen, so the window comes to the front) or Linux's
// `TarveGL` images.
// bun plugins/camera/tests/preview.tsx [--gpu]
import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { createApp, Window, View, type SurfaceEvent } from "@tarve/core";
import { createCameraPlugin, type CameraEvent } from "../src/index";
import { readPng } from "../../../scripts/video-layers/png";

const gpu = process.argv.includes("--gpu");
const root = resolve(import.meta.dirname, "../../..");
const work = join(root, "work", "camera-preview");
mkdirSync(work, { recursive: true });
const expectedHandle = gpu ? (process.platform === "win32" ? "ISwapChainPanelNative" : "TarveGL") : "TarveFrames";

let step = "starting the app";
function fail(message: string): never {
  console.error(`[camera preview ${gpu ? "gpu" : "cpu"}] FAIL ${step}: ${message}`);
  process.exit(1);
}
setTimeout(() => fail("timed out"), 60_000).unref();

const plugin = createCameraPlugin({ source: "fake" });
let session: number | undefined;
let surface: SurfaceEvent | undefined;
let surfaceReady!: (event: SurfaceEvent) => void;
const ready = new Promise<SurfaceEvent>(resolve => { surfaceReady = resolve; });
const app = createApp(() => (
  <Window title="Camera preview smoke" width={400} height={420} style={{ background: "#808080" }}>
    <View style={{ margin: { left: 40, top: 40 } }}>
      <surface
        id="preview"
        style={{ width: 240, height: 320 }}
        onSurface={event => {
          if (event.type === "ready" || event.type === "resize") surface = event.type === "resize" && surface ? { ...surface, width: event.width, height: event.height } : event;
          if (event.type === "ready") surfaceReady(event);
          if (session !== undefined) cam.preview(session, event).catch(error => fail(String(error)));
        }}
      />
    </View>
  </Window>
), { renderer: gpu ? "gpu" : "cpu", debug: true, plugins: [plugin], onError: event => fail(event.error.message) });
const cam = plugin.client(app);
// Any camera event (an ended camera, a preview the surface refused) fails the smoke at once.
await cam.onEvent((event: CameraEvent) => fail(JSON.stringify(event)));
await app.ready;

/** Resolves at the first of the window's frames at which `predicate` holds (frames come while it waits). */
function atFrame(predicate: () => Promise<boolean>): Promise<void> {
  return new Promise((resolve, reject) => {
    const check = () => { predicate().then(done => done ? resolve() : app.requestAnimationFrame(check), reject); };
    app.requestAnimationFrame(check);
  });
}

step = "waiting for the surface";
assert.equal((await ready).handleType, expectedHandle, `the surface presents through ${surface!.handleType}`);
// 640×480 turned upright is 480×640: the 240×320 surface's aspect, so cover shows all of it.
step = "opening the camera";
const opened = await cam.open({ facing: "back", width: 640, height: 480 });
session = opened.session;
step = "starting the preview";
await cam.preview(session, surface!);
step = "waiting for 5 presented frames";
await atFrame(async () => (await cam.stats(opened.session)).presented >= 5);

step = "reading the screen";
const scale = (await app.inspect()).scale;
const shot = join(work, gpu ? "gpu.png" : "cpu.png");
if (gpu && process.platform === "win32") {
  const screen = spawnSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(root, "scripts/video-layers/screen.ps1"), "-ProcessId", String(process.pid), "-Out", shot], { encoding: "utf8" });
  assert.equal(screen.status, 0, screen.stderr);
} else {
  await app.capture(shot);
}
const png = readPng(shot);
const at = (x: number, y: number) => png.pixel(Math.round((40 + x) * scale), Math.round((40 + y) * scale));
const near = (actual: readonly number[], expected: readonly number[]) => actual.every((value, index) => Math.abs(value - expected[index]!) <= 40);
// Upright quadrants: red, green / blue, white (the moving bar stays right of 53% of the width).
for (const [x, y, rgb, name] of [[60, 80, [255, 0, 0], "top left"], [180, 80, [0, 255, 0], "top right"], [60, 240, [0, 0, 255], "bottom left"], [123, 240, [255, 255, 255], "bottom right"]] as const) {
  assert.ok(near(at(x, y), rgb), `${name} at ${x},${y} is ${at(x, y)}, expected ${rgb}`);
}
assert.ok(near(at(-20, 160), [128, 128, 128]), `outside the surface shows the window (${at(-20, 160)})`);
const stats = await cam.stats(opened.session);
assert.equal(stats.failed, 0, "no picture was refused");
step = "closing the camera";
await cam.close(opened.session);
step = "closing the app";
app.close();
await app.closed;
console.log(`[camera preview ${gpu ? "gpu" : "cpu"}] PASS: ${expectedHandle}, ${stats.presented}/${stats.frames} frames presented`);
process.exit(0);
