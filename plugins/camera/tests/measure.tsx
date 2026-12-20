// What a live preview costs: the process's CPU time (every thread) and resident memory with the
// window idle, then with a camera streaming into a 640×360 `<surface>`. Prints one JSON line.
// bun plugins/camera/tests/measure.tsx [--fake] [--cpu] [--device <id>] [--width 1280 --height 720 --fps 30] [--seconds 20]
import { createApp, Window, View, type SurfaceEvent } from "@tarve/core";
import { createCameraPlugin } from "../src/index";

const option = (name: string) => { const at = process.argv.indexOf(`--${name}`); return at > 0 ? process.argv[at + 1] : undefined; };
const seconds = Number(option("seconds") ?? 20);
let step = "starting the app";
setTimeout(() => {
  console.error(`[camera measure] timed out ${step}`);
  process.exit(1);
}, (seconds * 1.5 + 60) * 1000).unref();
const plugin = createCameraPlugin({ source: process.argv.includes("--fake") ? "fake" : "system" });
let surface: SurfaceEvent | undefined;
let session: number | undefined;
const app = createApp(() => (
  <Window title="Camera preview cost" width={720} height={440}>
    <View style={{ padding: 40 }}>
      <surface style={{ width: 640, height: 360 }} onSurface={event => {
        if (event.type === "ready") surface = event;
        if (session !== undefined) void cam.preview(session, event);
      }} />
    </View>
  </Window>
), { renderer: process.argv.includes("--cpu") ? "cpu" : "gpu", plugins: [plugin] });
const cam = plugin.client(app);
await app.ready;

const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const rssMb = () => Math.round(process.memoryUsage().rss / 1048576 * 10) / 10;
/** CPU percent of one core over `ms`, and the resident set at its start and end. */
async function sample(ms: number) {
  const cpu = process.cpuUsage();
  const start = performance.now();
  const rssStartMb = rssMb();
  await wait(ms);
  const used = process.cpuUsage(cpu);
  return { cpuPercent: Math.round(((used.user + used.system) / 1000 / (performance.now() - start)) * 1000) / 10, rssStartMb, rssEndMb: rssMb() };
}

// The window settles, then idles.
await wait(2000);
const idle = await sample(seconds * 1000 / 2);
step = "opening the camera";
const list = await cam.list();
console.error(`[camera measure] ${list.backend}: ${list.devices.map(device => `${device.name} (${device.id})`).join(", ") || "no camera"}`);
const opened = await cam.open({ device: option("device"), width: Number(option("width") ?? 1280), height: Number(option("height") ?? 720), fps: Number(option("fps") ?? 30) });
session = opened.session;
step = "streaming";
if (surface) await cam.preview(session, surface);
// Warm-up: device start, first frames, the presenter's buffers.
await wait(3000);
const before = await cam.stats(session);
const streaming = await sample(seconds * 1000);
const after = await cam.stats(session);
const fps = (after.frames - before.frames) / ((after.uptimeMs - before.uptimeMs) / 1000);
const shownFps = (after.presented - before.presented) / ((after.uptimeMs - before.uptimeMs) / 1000);
console.log(JSON.stringify({
  backend: list.backend,
  camera: `${opened.name} ${opened.width}x${opened.height}@${opened.fps} ${opened.pixelFormat}`,
  surface: surface?.handleType,
  idle,
  streaming,
  cameraFps: Math.round(fps * 10) / 10,
  presentedFps: Math.round(shownFps * 10) / 10,
  failed: after.failed,
}));
step = "closing the camera";
await cam.close(session);
step = "closing the app";
app.close();
await app.closed;
process.exit(0);
