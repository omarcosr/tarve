# @tarve/plugin-camera

Cameras for Tarve apps: list them, show a live preview in a `<surface>`, take photos and record
video. A Tarve plugin (`definePlugin`) over a native library in [`native/`](native) that streams
each open camera on a thread of its own and draws its frames straight into the surface: frames
never cross into JavaScript, and a preview allocates nothing per frame (MJPEG webcams on Linux
aside: see [How frames reach the screen](#how-frames-reach-the-screen)).

| | Windows | Linux | Android | macOS |
| --- | --- | --- | --- | --- |
| Capture | Media Foundation (`IMFSourceReader`) | PipeWire camera portal, else V4L2 | Camera2 (NDK) | `unsupported` |
| Preview surface | composition swap chain (GPU conversion) or `TarveFrames` | `TarveGL` or `TarveFrames` | `TarveFrames` | |
| Photos | JPEG, PNG | JPEG, PNG | JPEG, PNG | |
| Recording | H.264 MP4 (`IMFSinkWriter`) | not supported | H.264 MP4 (`MediaCodec` + `MediaMuxer`) | |
| Permission | the Windows camera privacy settings (camera access, and desktop apps' access or an MSIX package's own switch) | the portal's prompt (asked once per process); V4L2: file access | `CAMERA` through `app.requestPermissions` | |

## Install

```sh
bun add @tarve/plugin-camera
```

The native library is built from [`native/`](native) for each target (`package.json`
`tarve.native` lists where): `bun run build:native` in this package for the host, `bun run
build:android` for Android (`cargo ndk`, arm64-v8a and x86_64). `tarve build` embeds it in the
executable or APK of an app that lists the plugin in its `dependencies`, adds the `CAMERA`
permission to the Android manifest and the `webcam` device capability to a Windows package's
manifest (`tarve.windows.deviceCapabilities`). The capability takes effect with the core's support
for plugin device capabilities, which lands with the wave-4 merge, as does `app.onLifecycleChange`
(below); a core without it packages the app without the capability.

## Use

```tsx
import { createApp, Window, type SurfaceEvent } from "@tarve/core";
import camera from "@tarve/plugin-camera";

let session: number | undefined;
let surface: SurfaceEvent | undefined;

const app = createApp(() => (
  <Window title="Camera" width={800} height={600}>
    <surface style={{ flex: 1 }} onSurface={event => {
      if (event.type === "ready") surface = event;
      if (session !== undefined) void cam.preview(session, event);
    }} />
  </Window>
), { plugins: [camera] });
const cam = camera.client(app);
await app.ready;

if (await cam.requestPermission() === "granted") {
  const opened = await cam.open({ facing: "back", width: 1280, height: 720, fps: 30 });
  session = opened.session;
  if (surface) await cam.preview(session, surface);
  const jpeg = await cam.photo(session, { quality: 90 }); // Uint8Array: the file's bytes
}
```

[`examples/camera`](../../examples/camera/camera.tsx) is a complete app (switch cameras, photos,
recording, frame rates): `bun run camera` in `examples/`, or `bun run camera -- --fake` without a camera.

## API

`camera.client(app)` (every call returns a Promise):

| Call | What |
| --- | --- |
| `list()` | `{ backend, recording, devices }`: each device's `id`, `name`, `facing` (`front`, `back`, `external`, `unknown`), `orientation` (clockwise degrees its picture turns to stand upright on the device held naturally) and `formats` (`{ width, height, fps[], pixelFormat }`, largest first). |
| `permission()` / `requestPermission()` | `"granted" \| "prompt" \| "denied"`; the request shows the platform's prompt where it has one. |
| `open({ device?, facing?, width?, height?, fps? })` | Starts a camera (the given one, else the first facing `facing`, else the first: `facing` is a preference, so `back` on a desktop with only a webcam opens the webcam and the session's `facing` says how it faces) in the format closest to the preferences: the size first (smaller than asked costs more than larger), then the frame rate, then the cheapest pixel format to convert. Resolves with the session: its id (`session`) and what the camera actually streams. |
| `preview(session, event, { fit?, mirror? })` | Shows the preview in a `<surface>`: pass each `onSurface` event (`ready`, `resize`, `destroyed`), or `null` to stop. `fit`: `cover` (default), `contain`, `fill`; `mirror` defaults to front cameras only. |
| `setRotation(session, degrees)` | The UI turned 0/90/180/270° clockwise with the device: the preview turns to stay upright and photos are tagged for it (Camera2's arithmetic: front cameras see the turn the other way). Apps that lock portrait never call it. |
| `photo(session, { format?, quality?, mirror?, timeoutMs? })` | The next frame as JPEG (default, quality 92) or PNG bytes, stored as the sensor took it with the EXIF Orientation that stands it upright (and mirrors it with `mirror: true`). |
| `startRecording(session, path, { bitrate? })` / `stopRecording(session)` | H.264 MP4 at `path` (default bitrate 8 Mbit/s at 1080p, by area); stop resolves with `{ path, frames, durationMs, width, height }`. `unsupported` where `list().recording` is false. |
| `stats(session)` | `{ frames, presented, failed, uptimeMs, idleMs, ended }`. |
| `close(session)` | Stops the camera, finishing a recording first. The plugin closes what is open when the app closes. |
| `onEvent(listener)` | `{ type: "ended", session, code, error }` when a camera stops on its own (unplugged, taken by another app), `{ type: "previewError", error }` when its surface cannot show it, `{ type: "recordError", session, error }` when a recording fails while running (`stopRecording` then rejects with the same error and leaves no file), and on Android `{ type: "paused" \| "resumed", session }` (below). Resolves with the listener's removal. |

Failures reject with a `CameraError` whose `code` is `permission`, `notFound`, `busy`,
`unsupported` or `failed`. On macOS, and anywhere the plugin ships no library, every call answers
`unsupported`.

`createCameraPlugin({ source: "fake" })` installs the library's two fake cameras instead (a front
one, and a back one mounted at 90° as phones mount theirs) for tests and demos: four coloured
quadrants as they stand upright with a bar crossing one of them every second.

Nothing loads until the first call: an app that installs the plugin and never uses a camera does
not open the library. A recording that ends without a frame, or whose file cannot be finished,
rejects and leaves no file.

On Android a camera stops while the app is not active: when the core's `app.onLifecycleChange`
reports `inactive` or `background` (another app on top, recents, Home) every open session stops
streaming and frees the camera for other apps (`paused`, once for both; photos fail meanwhile), and
when it reports `active` again the camera opens again into the same preview (`resumed`; a camera
another app holds by then ends the session with `ended` instead). A session opened while the app is
not active starts paused. A recording keeps its file across the pause and goes on after it. On a
core without `app.onLifecycleChange` (before the wave-4 merge) the plugin does not stop the camera
when the app goes to the background.

## How frames reach the screen

The capture thread converts, turns, mirrors and scales each frame in one pass into the surface,
with sample maps kept between frames, so steady streaming allocates nothing:

- **Windows (D3D11 renderer)**: the surface's `ISwapChainPanelNative`. NV12 and YUY2 frames are
  uploaded once into a texture and the GPU's video processor converts and scales them into the
  library's composition swap chain, shown under the UI; turned or other layouts are drawn by the CPU
  into the back buffer.
- **Linux (Vulkan renderer)**: `TarveGL`: the frame is drawn into a texture and blitted into the
  surface's GL framebuffer, which the UI composes on the GPU.
- **Everywhere else** (CPU renderer, Android): `TarveFrames`: the frame is drawn at the surface's
  size and handed to `tarve_surface_present`, which copies it for the UI.

MJPEG webcams on Linux are decoded by zune-jpeg into an RGB buffer kept between frames, but the
decoder takes its input at creation, so each frame makes a new one with its own working rows:
17 allocations, 124 KB in all, per 4:2:2 frame at 1280×720 (measured by the native unit tests on
Linux; the frame itself is 2.7 MB and is never allocated again).

Not zero-copy yet: Media Foundation delivers frames in system memory (no DXGI device manager), and
Android's `AImageReader` frames are CPU-read; a GPU path would need a core surface that takes a
shared D3D11 texture or an `AHardwareBuffer`.

## Tests

- `bun run test:plugins camera` (repository root, after `bun run build:native`): the library, its unit tests (on Windows a recording
  through the system's H.264 encoder) and `tests/camera.test.tsx` over the fake cameras: listing,
  format choice, PNG pixels upright through EXIF, JPEG orientations for mirror and device turns,
  a camera opening while the app closes, errors.
- `bun run test:camera:runtimes`: the same calls under Bun, a Node.js and a txiki.js executable, which must agree.
- `bun run smoke:camera`: the fake back camera's preview on screen (CPU renderer read back with
  `app.capture`, then the GPU renderer's surface), upright and filling the surface.
- `bun run bench:camera [-- --fake] [--width 1280 --height 720 --fps 30]`: CPU and memory of a
  window idle, then with a camera streaming into it.
