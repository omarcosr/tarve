// Android smoke and cost of @tarve/plugin-camera: Camera2 through the APK's libtarve_plugin_camera.so,
// the CAMERA permission through app.requestPermissions, the back camera's preview in a <surface>
// and a JPEG upright through EXIF. Then the process's CPU time (getrusage, every thread) and
// resident memory (/proc/self/statm) with the window idle, and with the preview streaming.
// Build (from the repository root) and run:
//   bun run --cwd plugins/camera build:android
//   bun packages/core/cli.ts build plugins/camera/tests/android-smoke.tsx --target android-x64 --name CameraSmoke --app-id dev.tarve.camerasmoke --outfile dist/CameraSmoke.apk
//   adb install -r dist/CameraSmoke.apk && adb shell pm grant dev.tarve.camerasmoke android.permission.CAMERA
//   adb shell am start -n dev.tarve.camerasmoke/dev.tarve.TarveActivity
// It logs a "tarve-camera-smoke <json>" line (adb logcat -s tarve): each check `true` or what went
// wrong. Then it waits for the app to go to the background (adb shell input keyevent KEYCODE_HOME:
// it logs "tarve-camera-paused") and to come back (am start again), and logs
// "tarve-camera-lifecycle <json>": the camera stopped while away and streams again after.
import { Column, Text, Window, createApp, openPluginLibrary, store, type SurfaceEvent } from "@tarve/core";
import camera, { type CameraEvent } from "../src/index";
import { jpegInfo } from "./images";

const SECONDS = 20;
const checks: Record<string, unknown> = {};
const ui = store({ phase: "starting" });
let surface: SurfaceEvent | undefined;
let session: number | undefined;
const app = createApp(() => (
  <Window title="Camera smoke">
    <Column style={{ padding: 16, gap: 8, flex: 1 }}>
      <Text>{`Camera plugin on Android: ${ui.phase}`}</Text>
      <surface style={{ width: 300, height: 400 }} onSurface={event => {
        if (event.type === "ready") surface = event;
        if (session !== undefined) void cam.preview(session, event).catch((error: Error) => { checks.preview = error.message; });
      }} />
    </Column>
  </Window>
), { plugins: [camera] });
const cam = camera.client(app);
await app.ready;
await app.lockOrientation("portrait");

const libc = openPluginLibrary("libc.so", {
  getrusage: { args: ["i32", "buffer"], returns: "i32" },
  open: { args: ["buffer", "i32"], returns: "i32" },
  read: { args: ["i32", "buffer", "u64"], returns: "i64" },
  close: { args: ["i32"], returns: "i32" },
  sysconf: { args: ["i32"], returns: "i64" },
});
const usage = new Uint8Array(144);
/** User + system CPU milliseconds of every thread of this process. */
function cpuMs(): number {
  libc.symbols.getrusage(0, usage);
  const view = new DataView(usage.buffer);
  const time = (at: number) => Number(view.getBigInt64(at, true)) * 1000 + Number(view.getBigInt64(at + 8, true)) / 1000;
  return time(0) + time(16);
}
const statm = new Uint8Array(128);
const pageKb = Number(libc.symbols.sysconf(39 /* _SC_PAGESIZE on bionic */)) / 1024;
function rssMb(): number {
  const fd = libc.symbols.open(new TextEncoder().encode("/proc/self/statm\0"), 0);
  const length = Number(libc.symbols.read(fd, statm, BigInt(statm.length)));
  libc.symbols.close(fd);
  const pages = Number(new TextDecoder().decode(statm.subarray(0, length)).split(" ")[1]);
  return Math.round((pages * pageKb) / 102.4) / 10;
}
const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
async function sample(ms: number) {
  const [cpu, start, rssStartMb] = [cpuMs(), performance.now(), rssMb()];
  await wait(ms);
  return { cpuPercent: Math.round(((cpuMs() - cpu) / (performance.now() - start)) * 1000) / 10, rssStartMb, rssEndMb: rssMb() };
}

/** Resolves at the first of the window's frames at which `predicate` holds. */
function atFrame(predicate: () => Promise<boolean>): Promise<void> {
  return new Promise((resolve, reject) => {
    const check = () => { predicate().then(done => done ? resolve() : app.requestAnimationFrame(check), reject); };
    app.requestAnimationFrame(check);
  });
}
const events: CameraEvent[] = [];
const waiting = new Map<CameraEvent["type"], () => void>();
cam.onEvent(event => {
  events.push(event);
  waiting.get(event.type)?.();
});
const next = (type: CameraEvent["type"]) => new Promise<void>(resolve => { waiting.set(type, resolve); });

const measure: Record<string, unknown> = {};
try {
  checks.permission = (await cam.requestPermission()) === "granted" || "not granted";
  const list = await cam.list();
  checks.backend = list.backend === "camera2" || list.backend;
  checks.records = list.recording === true || String(list.recording);
  measure.devices = list.devices.map(device => `${device.id} ${device.facing} ${device.orientation}° ${device.formats.length} formats`);
  ui.phase = "idle";
  await wait(3000);
  measure.idle = await sample(SECONDS * 500);
  const back = list.devices.find(device => device.facing === "back") ?? list.devices[0]!;
  const opened = await cam.open({ device: back.id, width: 1280, height: 720, fps: 30 });
  session = opened.session;
  measure.camera = `${opened.name} ${opened.width}x${opened.height}@${opened.fps} ${opened.pixelFormat}`;
  checks.surface = surface?.handleType === "TarveFrames" || String(surface?.handleType);
  if (surface) await cam.preview(session, surface);
  ui.phase = "streaming";
  await wait(3000);
  const before = await cam.stats(session);
  measure.streaming = await sample(SECONDS * 1000);
  const after = await cam.stats(session);
  const seconds = (after.uptimeMs - before.uptimeMs) / 1000;
  measure.cameraFps = Math.round(((after.frames - before.frames) / seconds) * 10) / 10;
  measure.presentedFps = Math.round(((after.presented - before.presented) / seconds) * 10) / 10;
  checks.presented = after.presented > before.presented || JSON.stringify(after);
  checks.failed = after.failed === 0 || after.failed;
  const photo = jpegInfo(await cam.photo(session));
  // Portrait, not turned: the picture turns by the sensor's mounting (EXIF 1, 6, 3, 8 for 0, 90, 180, 270°).
  const exif = { 0: 1, 90: 6, 180: 3, 270: 8 }[back.orientation];
  checks.photo = (photo.width === opened.width && photo.height === opened.height && photo.orientation === exif) || JSON.stringify({ photo, exif });
  // The app's own cache folder.
  const clipPath = "/data/data/dev.tarve.camerasmoke/cache/smoke.mp4";
  await cam.startRecording(session, clipPath);
  const recordedFrom = (await cam.stats(session)).frames;
  await atFrame(async () => (await cam.stats(session!)).frames >= recordedFrom + 60);
  const clip = await cam.stopRecording(session);
  measure.clip = clip;
  checks.recording = (clip.frames > 30 && clip.durationMs > 1000) || JSON.stringify(clip);
} catch (error) {
  checks.error = `${(error as Error).name}: ${(error as Error).message}`;
}
const failed = Object.entries(checks).filter(([, ok]) => ok !== true);
ui.phase = failed.length ? "FAIL" : "done";
console.log(`tarve-camera-smoke ${JSON.stringify({ ok: failed.length === 0, checks, measure })}`);

if (session !== undefined && failed.length === 0) {
  const lifecycle: Record<string, unknown> = {};
  try {
    await next("paused");
    console.log("tarve-camera-paused");
    const photo = await cam.photo(session).then(() => "a photo was taken", (error: Error) => error.message);
    lifecycle.photoWhilePaused = photo.includes("paused") || photo;
    await next("resumed");
    const before = (await cam.stats(session)).presented;
    await atFrame(async () => (await cam.stats(session!)).presented >= before + 10);
    lifecycle.streamsAgain = true;
    lifecycle.events = events.map(event => event.type).join(",") === "paused,resumed" || JSON.stringify(events);
    await cam.close(session);
  } catch (error) {
    lifecycle.error = `${(error as Error).name}: ${(error as Error).message}`;
  }
  const ok = Object.values(lifecycle).every(value => value === true);
  console.log(`tarve-camera-lifecycle ${JSON.stringify({ ok, lifecycle })}`);
}
