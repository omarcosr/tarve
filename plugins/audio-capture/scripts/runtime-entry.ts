// The plugin over fake devices, run under Bun and built as Node.js and txiki.js executables
// (runtime-parity.ts): every runtime must report the same. The report path is the last argument.
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AudioFrames, AudioLevel } from "../src/index.ts";
import { fakeHost } from "../test/fake-host.ts";

const results: Record<string, unknown> = {};
const host = await fakeHost({ fakeDevices: true });
const { client, pump } = host;
const attempt = async (name: string, run: () => unknown) => {
  try {
    results[name] = await run();
  } catch (error) {
    results[name] = `${(error as Error).name}: ${(error as Error).message}`;
  }
};

await attempt("backend", () => client.backend());
await attempt("devices", async () => (await client.devices()).map(device => `${device.id}:${device.isDefault}:${device.channels}:${device.sampleRate}`));
await attempt("hot-plug", async () => {
  const seen: number[] = [];
  const off = await client.onDevicesChanged(list => seen.push(list.length));
  await client.fakePlug(false);
  pump();
  await client.fakePlug(true);
  pump();
  off();
  return seen;
});
await attempt("frames and back-pressure", async () => {
  const stream = await client.open({ device: "fake:usb", format: "i16", bufferFrames: 16, queueFrames: 64 });
  const batches: AudioFrames[] = [];
  let release!: () => void;
  let second!: () => void;
  const secondBatch = new Promise<void>(resolve => { second = resolve; });
  stream.onFrames(batch => {
    batches.push(batch);
    if (batches.length === 1) return new Promise<void>(resolve => { release = resolve; });
    second();
  });
  stream.start();
  const frames = (start: number, count: number) => Int16Array.from({ length: count }, (_, index) => start + index);
  await client.fakePush(stream, frames(0, 16));
  pump();
  // The first batch's consumer is busy meanwhile: the queue keeps the newest 64 frames.
  for (let start = 16; start < 216; start += 20) await client.fakePush(stream, frames(start, 20));
  pump();
  const held = stream.stats();
  release();
  await secondBatch;
  stream.close();
  return { info: stream.info, held, batches: batches.map(batch => [batch.frames, batch.dropped, batch.data[0], batch.data.at(-1), batch.data.constructor.name]) };
});
await attempt("levels", async () => {
  const stream = await client.open({ bufferFrames: 16 });
  const levels: AudioLevel[] = [];
  stream.onLevel(level => levels.push(level));
  stream.start();
  await client.fakePush(stream, Float32Array.from({ length: 32 }, (_, index) => (index % 2 ? 0.25 : -0.5)));
  pump();
  stream.close();
  return levels;
});
await attempt("wav", async () => {
  const path = join(tmpdir(), `tarve-audio-capture-parity-${process.pid}.wav`);
  const stream = await client.open({ format: "f32", channels: 1, bufferFrames: 16 });
  stream.record(path);
  stream.start();
  await client.fakePush(stream, Float32Array.from({ length: 48 }, (_, index) => index / 48));
  const done = stream.stopRecording();
  stream.close();
  const file = readFileSync(path);
  rmSync(path, { force: true });
  return { done, bytes: file.length, header: file.subarray(0, 4).toString(), samples: Array.from(new Float32Array(file.buffer.slice(file.byteOffset + 58, file.byteOffset + 58 + 12))) };
});
await attempt("disconnect", async () => {
  const stream = await client.open();
  const codes: string[] = [];
  stream.onError(error => codes.push(error.code));
  stream.start();
  await client.fakeFail(stream);
  pump();
  return [codes, stream.state];
});
await host.close();
writeFileSync(process.argv.at(-1)!, JSON.stringify(results, null, 2));
