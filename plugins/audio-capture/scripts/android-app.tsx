// The Android smoke's app (android-smoke.ts builds, installs and drives it): asks for RECORD_AUDIO
// through the core permission flow, captures 2 s from the system microphone with frames, levels and
// a WAV recording, and logs one "tarve-audio-smoke <json>" line (adb logcat -s tarve).
import { readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Column, Text, Window, createApp } from "@tarve/core";
import audioCapture, { type AudioFrames } from "../src/index";

let shown = "Audio capture smoke";
const app = createApp(() => (
  <Window title="Audio capture smoke">
    <Column style={{ padding: 24 }}><Text>{shown}</Text></Column>
  </Window>
), { plugins: [audioCapture] });
await app.ready;
const mic = audioCapture.client(app);
const report: Record<string, unknown> = {};
try {
  report.backend = await mic.backend();
  report.permissionBefore = await mic.permission();
  report.devices = await mic.devices();
  // The idle baseline of the driver's CPU reading.
  console.log("tarve-audio-smoke-idle");
  await new Promise(resolve => setTimeout(resolve, 2000));
  console.log("tarve-audio-smoke-asking");
  const stream = await mic.open({ format: "i16" });
  report.permissionAfter = await mic.permission();
  report.stream = stream.info;
  const batches: AudioFrames[] = [];
  let peak = 0;
  stream.onFrames(batch => { batches.push(batch); });
  stream.onLevel(level => { peak = Math.max(peak, level.peak); });
  const errors: string[] = [];
  stream.onError(error => errors.push(`${error.code}: ${error.message}`));
  const wav = join(tmpdir(), "tarve-audio-smoke.wav");
  stream.record(wav);
  // The driver reads the process's CPU time between these two lines.
  console.log("tarve-audio-smoke-capturing");
  const started = performance.now();
  stream.start();
  await new Promise(resolve => setTimeout(resolve, 2000));
  stream.pause();
  const elapsed = performance.now() - started;
  console.log("tarve-audio-smoke-captured");
  const recording = stream.stopRecording();
  const stats = stream.stats();
  stream.close();
  const header = readFileSync(wav).subarray(0, 12);
  rmSync(wav, { force: true });
  Object.assign(report, {
    seconds: Number((elapsed / 1000).toFixed(3)),
    captured: stats.captured,
    delivered: batches.reduce((sum, batch) => sum + batch.frames, 0),
    batches: batches.length,
    dropped: stats.dropped,
    glitches: stats.glitches,
    deviceLatencyMs: Number(stats.deviceLatencyMs.toFixed(2)),
    queueWaitMedianMs: Number(([...batches.map(batch => batch.waitedMs)].sort((a, b) => a - b)[batches.length >> 1] ?? 0).toFixed(2)),
    peak,
    recording,
    wav: `${header.subarray(0, 4).toString()}/${header.subarray(8, 12).toString()}`,
    errors,
  });
  report.ok = errors.length === 0 && stats.captured > 0 && batches.length > 0 && recording.frames > 0 && report.wav === "RIFF/WAVE" && report.permissionAfter === "granted";
} catch (error) {
  report.ok = false;
  report.error = `${(error as Error).name}: ${(error as Error).message}`;
}
shown = report.ok ? "ok" : `FAIL ${String(report.error ?? "")}`;
app.update();
console.log(`tarve-audio-smoke ${JSON.stringify(report)}`);
