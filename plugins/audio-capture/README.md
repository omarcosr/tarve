# @tarve/plugin-audio-capture

Microphone capture for [Tarve](https://github.com/omarcosr/tarve) apps: input devices with the default marked and hot-plug events, PCM frames delivered in batches with back-pressure, a level meter (peak and RMS per channel) computed natively, and WAV recording written natively.

| Platform | Backend |
| --- | --- |
| Windows x64 | WASAPI shared mode, event driven, the capture thread in MMCSS "Pro Audio" |
| Linux x64 | PulseAudio client API (libpulse), so PipeWire desktops (pipewire-pulse) and WSLg too; loaded at run time |
| Android (arm64, x86_64) | AAudio, low-latency shared input stream |
| macOS | not a published Tarve target: every call rejects with `AudioCaptureError` code `"unsupported"` |

Bun, Node.js (26.10+) and txiki.js behave the same: the plugin talks to its library through `ctx.loadLibrary` and receives its notifications through `ctx.events`.

```sh
bun add @tarve/plugin-audio-capture
```

```tsx
import { createApp, Progress, Window } from "@tarve/core";
import audioCapture from "@tarve/plugin-audio-capture";

let peak = 0;
const app = createApp(() => <Window title="Mic"><Progress value={peak * 100} /></Window>, { plugins: [audioCapture] });
const mic = audioCapture.client(app);

const stream = await mic.open({ sampleRate: 48000, channels: 1, format: "f32" });
stream.onLevel(level => { peak = level.peak; app.update(); });
stream.onFrames(batch => {
  // batch.data: Float32Array of interleaved samples (Int16Array for "i16"), yours to keep.
});
stream.start();
```

A complete app with a live meter per channel, a device picker that follows hot-plug, and a WAV button: [examples/level-meter.tsx](examples/level-meter.tsx) (`bun run demo` here; `-- --fake` runs it on fake devices fed a tone).

## API

`audioCapture.client(app)` (or `app.invoke("audioCapture.<command>", …)`):

| Command | |
| --- | --- |
| `devices()` | `AudioInputDevice[]`: `{ id, name, isDefault, kind: "input" \| "monitor", channels?, sampleRate? }`. `monitor` is a PulseAudio/PipeWire monitor source (what a playback device plays). Android lists the one system input, which Android routes to a wired, USB or Bluetooth microphone itself. |
| `onDevicesChanged(listener)` | Called with the new list when an input is plugged in or out or the default changes; resolves to the listener's removal. Changes until the listener's list has been read make one call. Watching starts with the first listener and stops with the last. Android reports a change when a route change disconnects a stream. |
| `permission()` | `"granted"`, `"denied"` or `"prompt"` (Android, not asked yet). Windows answers `"denied"` when the microphone privacy settings block the app. |
| `requestPermission()` | Android: the system prompt through `app.requestPermissions(["RECORD_AUDIO"])`. Elsewhere the same as `permission()`. |
| `open(options?)` | Opens a device and resolves to an `AudioStream` (Android asks for the permission first when it was never answered). |
| `backend()` | `"wasapi"`, `"pulse"`, `"aaudio"` or `"fake"`. |

`open` options (every one optional):

| Option | Default | |
| --- | --- | --- |
| `device` | the system default | an id from `devices()` |
| `sampleRate` | the device's | Windows and Linux convert to any rate from 8000 to 384000; Android takes what the device gives and rejects a rate it cannot open with `"format"` |
| `channels` | the device's (Android: 1) | 1-8 |
| `format` | `"f32"` | `"f32"` (-1..1) or `"i16"` (16-bit PCM) |
| `bufferFrames` | 10 ms | frames per batch: frames and levels arrive about this often |
| `queueFrames` | 1 s (at least 4 batches) | frames held for a slow consumer, at most 60 s |

`AudioStream`:

- `info`: the negotiated `{ device, sampleRate, channels, format, bufferFrames, queueFrames, latencyMs }`; `latencyMs` is the device and system buffering the backend reports.
- `start()`, `pause()` (stops capturing; frames already captured are still delivered, a partial batch included), `stop()` (also drops the queue, but not frames on their way into a recording; `start()` starts again), `close()` (releases the device, finishes a recording). `state`: `"opened" | "running" | "paused" | "stopped" | "failed" | "closed"`.
- `onFrames(listener)`: `{ data, frames, channels, sampleRate, dropped, waitedMs }` per batch; `waitedMs` is how long the oldest frame of the batch waited in the queue.
- `onLevel(listener)`: `{ peak, rms, channels: [{ peak, rms }], frames }` per batch, measured natively over every frame since the last batch.
- `onError(listener)`: an `AudioCaptureError` when the device goes away (`"disconnected"`: unplugged, disabled, or on Android a route change) or a recording cannot be written; the stream is then `"failed"` and stays so. Without a listener it reaches the app's `onError`.
- `record(path)` / `stopRecording()`: WAV of what is captured from `record` on, in the stream's format (16-bit PCM, or 32-bit IEEE float; WAVE_FORMAT_EXTENSIBLE past two channels). The file is written beside `path` as `<name>.<pid>-<id>.tarve-recording` and takes its place when `stopRecording()` (or `close()`) finishes it, so a file already at `path` stays untouched until then. `record` refuses, before writing anything, a `path` it could not replace: a directory (`invalid`), a read-only or otherwise unwritable file (`denied`), or on Windows a file a program holds open without letting it be replaced (`busy`); a stream already recording is `busy` too. If the finished file still cannot take its place, it stays under its temporary name and `stopRecording()` (or `close()`) throws an `AudioCaptureError` whose `path` is that complete file. A WAV file holds at most 4 GiB: past that the recording stops growing, the rest counts as dropped and `onError` reports it once. `stopRecording()` returns `{ frames, dropped, durationMs }`; `dropped` counts the frames captured while recording that did not reach the file (the library or the disk fell behind, or the 4 GiB limit).
- `stats()`: `{ state, captured, dropped, queued, glitches, deviceLatencyMs, recording }`.

A process that ends while recording (a crash, a kill) leaves its `<name>.<pid>-<id>.tarve-recording` beside `path`: the audio up to that moment, under a WAV header whose sizes are still zero. To recover it, let a tool that ignores the header's length read it (`sox --ignore-length -t wav <file> recovered.wav`), or set the sizes yourself: the RIFF size (bytes 4–7, little-endian) to the file's size minus 8, the `data` chunk's size to the bytes after its 8-byte chunk header and, for 32-bit float, the `fact` chunk's value to that size divided by the frame size. The next `record` to the same `path` removes these files of processes that have ended, so recover them before recording there again.

Errors are `AudioCaptureError` with a `code` (and a `path` when a finished recording was kept under its temporary name): `unsupported`, `denied`, `not-found`, `busy`, `format`, `disconnected`, `unavailable` (no PulseAudio/PipeWire server, the Windows audio service stopped), `closed`, `invalid`, `failed`.

### Back-pressure

The device's audio thread only copies frames into a preallocated lock-free ring and wakes the stream's worker thread: it takes no lock, allocates nothing and never waits for JavaScript. The worker measures the levels, feeds the WAV writer and queues frames for JavaScript in a ring of `queueFrames`, sending one "batch ready" notification at a time: the next goes out only after JavaScript has read. A frames listener that returns a Promise holds the next read until it settles. Meanwhile capture never waits: when a ring is full the oldest frames make room and count in `dropped`, so a slow consumer loses audio, never memory. Without frame listeners nothing is queued (and neither the queue nor the buffer JavaScript reads it into is allocated); without frame or level listeners nothing is measured and no notification is sent. The WAV writer has its own preallocated ring (2 s) and thread: a disk that falls behind drops frames from the file (counted in `stopRecording().dropped`) instead of stalling capture.

A device that goes away ends its stream with `disconnected`: WASAPI's session reports it (and a running stream whose device stops signalling for 2 s checks that the device is still there), PulseAudio/PipeWire streams stay on their source instead of moving to another one, and AAudio reports the route change.

### Permissions

- **Android**: the plugin's `tarve.android.permissions` declares `RECORD_AUDIO`, so `tarve build --target android` adds it to the app's manifest; `open()` asks for it through the core permission flow the first time.
- **Windows**: there is no prompt for desktop apps. When Settings > Privacy & security > Microphone turns off microphone access or "Let desktop apps access your microphone", `permission()` answers `"denied"` and `open()` rejects with `denied` and a message naming those switches. An MSIX install (`tarve package --format msix`) declares the `microphone` device capability (the plugin's `tarve.windows.deviceCapabilities`) and answers to its own switch on that page instead of the desktop apps one.
- **Linux**: the sound server decides (Flatpak portals included); a refusal is `denied`.

### Fake devices

`createAudioCapture({ fakeDevices: true })` replaces the system backend: a stereo 48 kHz default and a mono 16 kHz device. `fakePush(stream, samples)` feeds a running stream as its audio thread would, `fakeFail(stream)` unplugs its device and `fakePlug(present)` plugs the second device in or out. The whole native pipeline (queue, levels, WAV) runs as with a real device; see [test/audio-capture.test.ts](test/audio-capture.test.ts).

## Building the library

The library is a standalone Rust `cdylib` ([native/](native)) with a workspace of its own. Published packages carry it for every target; from a checkout:

```sh
bun run build:native                                    # this machine (Windows or Linux)
cargo ndk -t arm64-v8a -t x86_64 -P 26 build --release \
  --manifest-path native/Cargo.toml --target-dir native/target   # Android
```

`tarve build` and `tarve package` embed the library of the target (`package.json` `tarve.native`), Android APKs included.

## Tests

```sh
bun run test:audio-capture                        # from the repository root: cargo tests, the library, bun tests
bun run smoke:audio-capture-runtimes              # the same checks on Bun, a Node.js and a txiki.js executable
bun run smoke:audio-capture-device [--device X]   # a real input: 3 s of capture, latency and CPU, a WAV file
```
