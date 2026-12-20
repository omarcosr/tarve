// A real input device through a real Tarve app (the runtime's pluginEvent path): lists the devices,
// captures 3 s with frames and levels on while recording a WAV file, and reports latency and CPU
// against an idle stretch of the same app. Exits 2 when the machine has no input device.
//   bun plugins/audio-capture/scripts/device-smoke.tsx [--device <id or name part>] [--seconds 3] [--headless]
// --headless needs no Tarve runtime or window (a machine without the native library built): the
// plugin runs in a bare plugin host and its notifications are handed over every 5 ms, which adds
// up to 5 ms to queueWaitMs.
import { readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Text, Window, createApp } from "@tarve/core";
import audioCapture, { type AudioFrames } from "../src/index";
import { fakeHost } from "../test/fake-host";

const argument = (name: string) => {
  const index = process.argv.indexOf(name);
  return index >= 0 ? process.argv[index + 1] : undefined;
};
const seconds = Number(argument("--seconds") ?? 3);
const wanted = argument("--device") ?? process.env.TARVE_AUDIO_DEVICE;
const headless = process.argv.includes("--headless");
let status = "Audio capture smoke";
let mic: ReturnType<typeof audioCapture.client>;
let finish: () => Promise<void>;
if (headless) {
  const host = await fakeHost({ fakeDevices: false });
  const pumping = setInterval(host.pump, 5);
  mic = host.client;
  finish = async () => { clearInterval(pumping); await host.close(); };
} else {
  const app = createApp(() => <Window title="Audio capture smoke" width={360} height={120}><Text>{status}</Text></Window>, { plugins: [audioCapture] });
  await app.ready;
  mic = audioCapture.client(app);
  finish = async () => { app.close(); await app.closed; };
}
const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const cpuPercent = (from: NodeJS.CpuUsage, ms: number) => {
  const used = process.cpuUsage(from);
  return Number(((used.user + used.system) / 1000 / ms * 100).toFixed(2));
};
const percentile = (values: number[], p: number) => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted.length ? Number(sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))]!.toFixed(2)) : 0;
};

const report: Record<string, unknown> = { runtime: `${process.versions.bun ? "bun" : "node"} ${headless ? "headless" : "app"}`, backend: await mic.backend(), permission: await mic.permission() };
const devices = await mic.devices();
report.devices = devices;
const device = wanted
  ? devices.find(candidate => candidate.id === wanted || candidate.name.toLowerCase().includes(wanted.toLowerCase()))
  : devices.find(candidate => candidate.isDefault) ?? devices[0];
if (!device) {
  console.log(JSON.stringify({ ...report, result: "NO-DEVICE" }, null, 2));
  await finish();
  process.exit(2);
}

// The same app idle, as the baseline.
const idleStart = process.cpuUsage();
await wait(seconds * 1000);
report.idleCpuPercent = cpuPercent(idleStart, seconds * 1000);

const stream = await mic.open({ device: device.id });
report.stream = stream.info;
const batches: { at: number; frames: number; waitedMs: number }[] = [];
let peak = 0;
stream.onFrames((batch: AudioFrames) => { batches.push({ at: performance.now(), frames: batch.frames, waitedMs: batch.waitedMs }); });
stream.onLevel(level => {
  peak = Math.max(peak, level.peak);
  status = `peak ${level.peak.toFixed(3)} rms ${level.rms.toFixed(3)}`;
});
const errors: string[] = [];
stream.onError(error => errors.push(`${error.code}: ${error.message}`));
const wav = join(tmpdir(), `tarve-audio-capture-smoke-${process.pid}.wav`);
stream.record(wav);
const captureStart = process.cpuUsage();
const started = performance.now();
stream.start();
await wait(seconds * 1000);
stream.pause();
const elapsed = performance.now() - started;
report.captureCpuPercent = cpuPercent(captureStart, elapsed);
const recording = stream.stopRecording();
const stats = stream.stats();
stream.close();
const delivered = batches.reduce((sum, batch) => sum + batch.frames, 0);
const gaps = batches.slice(1).map((batch, index) => batch.at - batches[index]!.at);
const file = readFileSync(wav);
rmSync(wav, { force: true });
Object.assign(report, {
  seconds: Number((elapsed / 1000).toFixed(3)),
  framesExpected: Math.round(elapsed / 1000 * stream.info.sampleRate),
  framesCaptured: stats.captured,
  framesDelivered: delivered,
  dropped: stats.dropped,
  glitches: stats.glitches,
  batches: batches.length,
  batchFramesMedian: percentile(batches.map(batch => batch.frames), 0.5),
  deviceLatencyMs: Number(stats.deviceLatencyMs.toFixed(2)),
  queueWaitMs: { median: percentile(batches.map(batch => batch.waitedMs), 0.5), p95: percentile(batches.map(batch => batch.waitedMs), 0.95), max: percentile(batches.map(batch => batch.waitedMs), 1) },
  batchIntervalMs: { median: percentile(gaps, 0.5), p95: percentile(gaps, 0.95), max: percentile(gaps, 1) },
  peak: Number(peak.toFixed(4)),
  recording,
  wavBytes: file.length,
  wavHeader: file.subarray(0, 4).toString() + "/" + file.subarray(8, 12).toString(),
  errors,
});
const ok = errors.length === 0 && stats.captured > 0 && delivered > 0 && recording.frames > 0 && report.wavHeader === "RIFF/WAVE";
console.log(JSON.stringify({ ...report, result: ok ? "PASS" : "FAIL" }, null, 2));
await finish();
process.exit(ok ? 0 : 1);
