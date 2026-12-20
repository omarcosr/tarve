// Live level meter of @tarve/plugin-audio-capture: pick an input, watch its peak and RMS per
// channel, record a WAV file. Build the library first (`bun run build:native` in
// plugins/audio-capture), then: `bun run demo` there (or `tarve run examples/level-meter.tsx`).
// `--fake` uses the fake devices and feeds them a tone.
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Button, Column, Progress, Row, Select, Text, Window, createApp, store } from "@tarve/core";
import audioCapture, { createAudioCapture, type AudioInputDevice, type AudioLevel, type AudioStream } from "../src/index";

const fake = process.argv.includes("--fake");
const plugin = fake ? createAudioCapture({ fakeDevices: true }) : audioCapture;

const ui = store({
  devices: [] as AudioInputDevice[],
  device: "",
  level: undefined as AudioLevel | undefined,
  status: "Opening…",
  recording: "",
  stats: "",
});
let stream: AudioStream | undefined;
let tone: ReturnType<typeof setInterval> | undefined;

const decibels = (value: number) => (value > 0 ? 20 * Math.log10(value) : -Infinity);
/** -60 dB..0 dB as 0..100. */
const meter = (value: number) => Math.max(0, Math.min(100, (decibels(value) + 60) * (100 / 60)));
const label = (value: number) => (value > 0 ? `${decibels(value).toFixed(1)} dB` : "-∞ dB");

function LevelMeter() {
  const level = ui.level;
  return (
    <Window title="Audio level meter" width={520} height={420}>
      <Column padding={24} gap={14} flex={1}>
        <Select
          id="device"
          value={ui.device}
          options={ui.devices.map(device => ({ value: device.id, label: `${device.name}${device.isDefault ? " (default)" : ""}` }))}
          onValueChange={value => { void openDevice(value); }}
        />
        <Text size={12}>{ui.status}</Text>
        {(level?.channels ?? []).map((channel, index) => (
          <Column key={index} gap={4}>
            <Row justify="between">
              <Text size={12}>{`Channel ${index + 1}`}</Text>
              <Text size={12}>{`peak ${label(channel.peak)} · RMS ${label(channel.rms)}`}</Text>
            </Row>
            <Progress label={`Channel ${index + 1} peak`} value={meter(channel.peak)} style={{ height: 6 }} />
            <Progress label={`Channel ${index + 1} RMS`} value={meter(channel.rms)} style={{ height: 10 }} />
          </Column>
        ))}
        <Row gap={10} align="center">
          <Button onClick={toggleRecording}>{ui.recording ? "Stop recording" : "Record WAV"}</Button>
          <Text size={12}>{ui.recording}</Text>
        </Row>
        <Text size={11}>{ui.stats}</Text>
      </Column>
    </Window>
  );
}

const app = createApp(LevelMeter, {
  plugins: [plugin],
  onError: event => { ui.status = `Error (${event.source}): ${event.error.message}`; },
});
const mic = plugin.client(app);

async function openDevice(id: string) {
  stream?.close();
  stream = undefined;
  clearInterval(tone);
  ui.device = id;
  ui.level = undefined;
  try {
    const rate = ui.devices.find(device => device.id === id)?.sampleRate;
    // About 30 level updates a second (the default batch is 10 ms).
    const opened = await mic.open({ device: id, bufferFrames: rate ? Math.round(rate / 30) : undefined });
    stream = opened;
    const { info } = opened;
    ui.status = `${info.device.name}: ${info.sampleRate} Hz · ${info.channels} ch · ${info.format} · latency ${info.latencyMs.toFixed(1)} ms · ${await mic.backend()}`;
    opened.onLevel(level => { ui.level = level; });
    opened.onError(error => { ui.status = `${error.code}: ${error.message}`; });
    opened.start();
    if (fake) {
      const frames = info.bufferFrames;
      let phase = 0;
      tone = setInterval(() => {
        const data = new Float32Array(frames * info.channels);
        for (let frame = 0; frame < frames; frame++, phase++) {
          const value = 0.5 * Math.sin((2 * Math.PI * 440 * phase) / info.sampleRate) * (0.5 + 0.5 * Math.sin(phase / info.sampleRate));
          for (let channel = 0; channel < info.channels; channel++) data[frame * info.channels + channel] = value / (channel + 1);
        }
        void mic.fakePush(opened, data);
      }, (frames * 1000) / info.sampleRate);
    }
  } catch (error) {
    ui.status = `${(error as Error).name}: ${(error as Error).message}`;
  }
}

function toggleRecording() {
  if (!stream) return;
  try {
    if (ui.recording) {
      const done = stream.stopRecording();
      ui.recording = `Saved ${(done.durationMs / 1000).toFixed(1)} s${done.dropped ? ` (${done.dropped} frames dropped)` : ""}`;
    } else {
      const path = join(tmpdir(), `tarve-recording-${Date.now()}.wav`);
      stream.record(path);
      ui.recording = path;
    }
  } catch (error) {
    ui.recording = (error as Error).message;
  }
}

await app.ready;
try {
  ui.devices = await mic.devices();
  await mic.onDevicesChanged(devices => { ui.devices = devices; });
} catch (error) {
  ui.status = `${(error as Error).name}: ${(error as Error).message}`;
}
const initial = ui.devices.find(device => device.isDefault) ?? ui.devices[0];
if (initial) await openDevice(initial.id);
else if (!ui.status.startsWith("AudioCaptureError")) ui.status = "No input device";
const stats = setInterval(() => {
  if (!stream || stream.state === "closed") return;
  const current = stream.stats();
  ui.stats = `${current.state} · captured ${current.captured} · dropped ${current.dropped} · glitches ${current.glitches}`;
}, 500);
await app.closed;
clearInterval(stats);
clearInterval(tone);
