// A camera app with @tarve/plugin-camera: live preview in a <surface> (the library draws each
// frame straight into it), switch cameras, take JPEG photos (upright through EXIF) and record MP4
// where the platform records. `bun run camera -- --fake` uses the library's fake cameras.
// Build the library first: `bun run --cwd ../plugins/camera build:native`.
import { tmpdir } from "node:os";
import { join } from "node:path";
import { writeFileSync } from "node:fs";
import { Button, Column, Row, Text, Window, createApp, type SurfaceEvent } from "@tarve/core";
import { createCameraPlugin, type CameraDevice, type CameraSession } from "@tarve/plugin-camera";

const camera = createCameraPlugin({ source: process.argv.includes("--fake") ? "fake" : "system" });
let devices: CameraDevice[] = [];
let session: CameraSession | undefined;
let surface: SurfaceEvent | undefined;
let fit: "cover" | "contain" = "cover";
let recording = false;
let status = "Starting…";
let rate = "";
let last = { frames: 0, presented: 0, at: performance.now() };

function CameraApp() {
  return (
    <Window title="Camera" width={760} height={620} minWidth={420} minHeight={420}>
      <Column flex={1} gap={12} padding={16}>
        <surface
          style={{ flex: 1, radius: 12, background: "#111111" }}
          onSurface={event => {
            // The latest size: Fit and a camera switch target the surface as it is now.
            if (event.type === "ready") surface = event;
            else if (event.type === "resize" && surface) surface = { ...surface, width: event.width, height: event.height };
            else if (event.type === "destroyed") surface = undefined;
            if (session) void cam.preview(session.session, event, { fit });
          }}
        />
        <Row gap={8} align="center" style={{ wrap: true }}>
          <Button onClick={takePhoto} disabled={!session}>Photo</Button>
          {session?.recording ? <Button variant="outline" onClick={toggleRecording}>{recording ? "Stop" : "Record"}</Button> : null}
          {devices.length > 1 ? <Button variant="outline" onClick={switchCamera} disabled={recording}>Switch camera</Button> : null}
          <Button variant="outline" onClick={() => { fit = fit === "cover" ? "contain" : "cover"; if (session && surface) void cam.preview(session.session, surface, { fit }); app.update(); }}>
            {fit === "cover" ? "Fit" : "Fill"}
          </Button>
          <Text size={12}>{rate}</Text>
        </Row>
        <Text size={13}>{status}</Text>
      </Column>
    </Window>
  );
}

async function start(device: CameraDevice) {
  if (session) await cam.close(session.session);
  session = await cam.open({ device: device.id, width: 1280, height: 720, fps: 30 });
  last = { frames: 0, presented: 0, at: performance.now() };
  if (surface) await cam.preview(session.session, surface, { fit });
  status = `${session.name}: ${session.width}×${session.height} at ${session.fps} fps (${session.pixelFormat})`;
  app.update();
}

async function takePhoto() {
  if (!session) return;
  try {
    const path = join(tmpdir(), `tarve-photo-${Date.now()}.jpg`);
    writeFileSync(path, await cam.photo(session.session, { quality: 90 }));
    status = `Saved ${path}`;
  } catch (error) {
    status = `Photo failed: ${(error as Error).message}`;
  }
  app.update();
}

async function toggleRecording() {
  if (!session) return;
  try {
    if (recording) {
      // Stopped either way: a recording that failed (`recordError`) rejects here.
      recording = false;
      const clip = await cam.stopRecording(session.session);
      status = `Recorded ${clip.frames} frames (${Math.round(clip.durationMs / 100) / 10} s) to ${clip.path}`;
    } else {
      await cam.startRecording(session.session, join(tmpdir(), `tarve-video-${Date.now()}.mp4`));
      recording = true;
      status = "Recording…";
    }
  } catch (error) {
    status = `Recording failed: ${(error as Error).message}`;
  }
  app.update();
}

async function switchCamera() {
  const at = devices.findIndex(device => device.id === session?.device);
  await start(devices[(at + 1) % devices.length]!).catch(showError);
}

function showError(error: unknown) {
  status = `Camera: ${(error as Error).message}`;
  app.update();
}

const app = createApp(CameraApp, { plugins: [camera] });
const cam = camera.client(app);
await app.ready;
// Phones: the picture stays upright in portrait; desktops answer { supported: false }.
await app.lockOrientation("portrait");
cam.onEvent(event => {
  if ("error" in event) status = `Camera: ${event.error}`;
  else status = event.type === "paused" ? "Paused while the app is away" : `${session?.name}: streaming`;
  app.update();
});
try {
  if ((await cam.requestPermission()) !== "granted") throw new Error("camera access was not granted");
  devices = (await cam.list()).devices;
  if (!devices.length) throw new Error("no camera found");
  await start(devices.find(device => device.facing === "back") ?? devices[0]!);
} catch (error) {
  showError(error);
}
// Frames the camera delivered and the preview showed, once a second.
const meter = setInterval(async () => {
  if (!session) return;
  const stats = await cam.stats(session.session).catch(() => undefined);
  if (!stats) return;
  const seconds = (performance.now() - last.at) / 1000;
  rate = `${Math.round((stats.frames - last.frames) / seconds)} fps camera · ${Math.round((stats.presented - last.presented) / seconds)} fps shown`;
  last = { frames: stats.frames, presented: stats.presented, at: performance.now() };
  app.update();
}, 1000);
await app.closed;
clearInterval(meter);
