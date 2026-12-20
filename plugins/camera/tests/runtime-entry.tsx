// Runs under Bun, as a Node.js executable and as a txiki.js executable (runtimes.ts): the plugin's
// calls over each runtime's FFI (async symbols, buffers in and out) against the fake cameras,
// reported for comparison. The process must exit on its own once its sessions are closed.
import { writeFileSync } from "node:fs";
import { Text, Window, createApp, type NativeBridge } from "@tarve/core";
import { createCameraPlugin } from "../src/index";
import { jpegInfo, pngInfo } from "./images";

const bridge: NativeBridge = {
  start(_document, onEvent) { onEvent({ type: "ready" }); },
  send() {},
  join() {},
};
const plugin = createCameraPlugin({ source: "fake" });
const app = createApp(() => <Window title="camera"><Text>camera</Text></Window>, { bridge, plugins: [plugin] });
await app.ready;
const cam = plugin.client(app);
const code = (promise: Promise<unknown>) => promise.then(() => "resolved", (error: { code?: string }) => error.code ?? String(error));

const report: Record<string, unknown> = {};
const list = await cam.list();
report.list = { backend: list.backend, recording: list.recording, devices: list.devices.map(device => ({ ...device, formats: device.formats.length })) };
report.permission = await cam.permission();
const back = await cam.open({ facing: "back", width: 640, height: 480, fps: 30 });
report.open = back;
report.png = pngInfo(await cam.photo(back.session, { format: "png" }));
await cam.setRotation(back.session, 270);
report.jpeg = jpegInfo(await cam.photo(back.session, { quality: 50, mirror: true }));
const stats = await cam.stats(back.session);
report.stats = { frames: stats.frames > 0, ended: stats.ended };
report.record = await code(cam.startRecording(back.session, "never.mp4"));
await cam.close(back.session);
report.closed = await code(cam.stats(back.session));
report.photoAfterClose = await code(cam.photo(back.session));

writeFileSync(process.argv.at(-1)!, JSON.stringify(report));
