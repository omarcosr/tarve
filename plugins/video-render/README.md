# @tarve/plugin-video-render

Render a [Tarve](https://github.com/omarcosr/tarve) view to a video file: offscreen, at a fixed
size, device scale and frame rate, on a clock of its own. Every frame moves time by exactly 1/fps,
however long it takes to draw, so timers, `Date.now()`, `performance.now()`, transitions, keyframe
animations, spinners, animated images and `requestAnimationFrame` loops land on the same frame on
every run, machine and encoder. The frames go to MP4 (H.264) or WebM (VP9, VP8).

```sh
bun add @tarve/plugin-video-render @tarve/headless
```

A video is a module, a *video program*, that defines it:

```tsx
// title.tsx
import { defineVideo } from "@tarve/plugin-video-render";
import { Text, Window, signal } from "@tarve/core";

const shown = signal(false);

export default defineVideo({
  view: (clock) => (
    <Window width={1280} height={720}>
      <Text size={48} style={{ animation: { from: { opacity: 0 }, duration: 800 } }}>
        {clock.time.toFixed(1)} s {shown.value ? "and then some" : ""}
      </Text>
    </Window>
  ),
  // At 2 s of video, on frame 60 at 30 fps, however slow the frames are to draw.
  onStart: () => { setTimeout(() => { shown.value = true; }, 2000); },
});
```

```ts
import { renderVideo } from "@tarve/plugin-video-render";

const result = await renderVideo(new URL("./title.tsx", import.meta.url), { output: "title.mp4", fps: 30, duration: 5 });
console.log(`${result.frames} frames, ${result.framesPerSecond.toFixed(1)} frames/s`);
```

[`example/intro.tsx`](example/intro.tsx) renders a 5 s animated title card (the video program
[`example/intro-view.tsx`](example/intro-view.tsx), 1280×720, 30 fps):
`bun plugins/video-render/example/intro.tsx intro.mp4` (`--ffmpeg`, `--scale 2`).

## How it renders

`renderVideo` runs the video program in a process of its own, a *render process*, on the same
runtime. Importing the plugin there, before the view's modules load, gives that process the
video's clock: `setTimeout`, `setInterval`, `Date` (`Date.now()`, `new Date()`) and
`performance.now()` follow the frames, for the view's code as for the core's own timers (a toast's
duration, say). The app that asks for the video keeps the wall clock: nothing of its own is
replaced, which a clock shared by one process could not promise.

The view runs there in [`@tarve/headless`](../../packages/headless) (the WebAssembly build of
Tarve's native tree and its CPU painter, with the bundled Inter and JetBrains Mono) on its
`"stepped"` clock. For each frame k the render process:

1. moves the clock to k/fps: the timers due by then run in order, each at its own time;
2. sets `clock.frame` and `clock.time` (k and k/fps);
3. advances the motion clock to k/fps exactly: transitions, `animation`, `spin`, the caret and
   animated images (by the time gone by: at 30 fps a 50 fps GIF shows the frame due, skipping
   those between);
4. runs the `requestAnimationFrame` callbacks with the clock's time (ms), then paints once;
5. waits until the app settles (layout feedback, re-renders) and hands the RGBA frame to the encoder.

The encoder runs on a thread of its own, two frames behind at most, so drawing and encoding
overlap. Nothing depends on wall time: the same program gives the same frames on every run.

### The clock

In the render process, time starts at frame 0: `performance.now()` is 0 there and k × 1000/fps
at frame k, `Date.now()` is `date` (the render's option, 2000-01-01T00:00:00Z unless given) plus
the whole milliseconds since, and a `setTimeout(f, 500)` runs before frame 15 at 30 fps is drawn.
A timer of 0 ms runs at once, as between frames; one set by a timer's callback, or by the code that
awaited that timer (`for (;;) await new Promise(resolve => setTimeout(resolve, 0))`), waits 1 ms,
as Node makes every timer wait, so a timer that sets itself again moves on with the clock instead of
holding the render at one time. Between frames, while the app settles, the code that awaited one
gets another at once: the app's turns are the same on every run, and the encoder's take none of
them. `node:timers` and
`node:timers/promises`, and `process.hrtime`, keep the runtime's own clock; read the globals in a
view.

A view that is a function gets the video's clock: `clock.frame` and `clock.time` (seconds) are
store values, so a view that reads them renders again every frame and one that does not, does not.
`clock.frameSignal` and `clock.timeSignal` bind to a node's text or style with no render.
`onStart(app, clock)` runs once the offscreen app is up, before the first frame: start timers and
`app.requestAnimationFrame` loops there (their callbacks get the clock's time in ms). The clock
stays at 0 until onStart is done, so a timer it awaits (but one of 0 ms) never runs: an onStart
that awaits one (`await new Promise(resolve => setTimeout(resolve, 500))`) fails the render with
that reason once the program has nothing else to do. Set the timer without awaiting it; what
follows it runs on its frame.

Import the plugin before modules that read the time as they load: from that import on, the clock
is the video's.

### Video programs on each runtime

The render process runs the program the way the runtime runs apps:

- **Bun** runs the `.tsx` itself: `renderVideo("title.tsx", …)`.
- **Node.js** runs JavaScript: pass the bundle `tarve run --runtime node` makes of the program
  (or the executable `tarve build --runtime node` makes).
- **txiki.js** runs compiled programs only: pass the executable `tarve build --runtime txiki
  title.tsx` makes; a script fails with that reason.

A program that is not a script (`.ts`, `.tsx`, `.js`, `.mjs`…) is started as an executable.
Started outside a render, a program does nothing: `defineVideo` only returns its definition.

## Encoders

| | Windows | Linux | Containers and codecs |
|---|---|---|---|
| `encoder: "os"` (default) | Media Foundation: the system's H.264 encoder transform, a GPU one when there is (NVIDIA, AMD, Intel), else Microsoft's | GStreamer 1.x, loaded at run time: `x264enc` or `openh264enc` for H.264, `vp9enc`/`vp8enc` | MP4 H.264 everywhere; WebM VP9/VP8 on Linux only |
| `encoder: "ffmpeg"` (opt-in) | an `ffmpeg` on PATH (or `ffmpeg: "C:/…/ffmpeg.exe"`) | same | MP4 H.264 (`libx264`, `libopenh264`, on Windows also `h264_mf`), WebM VP9 (`libvpx-vp9`), VP8 (`libvpx`) |

- Every encoder writes BT.709 limited-range YUV 4:2:0, progressive, square pixels, and says so in
  the file (primaries, transfer and matrix, as `ffmpeg -i` shows: `yuv420p(tv, bt709, …)`), with
  no B-frames: frame k is at k/fps in every player and reader (Media Foundation ignores MP4 edit
  lists, GStreamer shifts negative offsets).
- The file is written as `<name>.partial-<pid>.<ext>` beside `output` and renamed to it once
  complete: a render or a process that dies midway leaves nothing under the name asked for.
- Media Foundation writes no WebM: `container: "webm"` with `encoder: "os"` on Windows fails with
  that reason. GStreamer missing on Linux, or present without an H.264 encoder
  (`gstreamer1.0-plugins-bad` has openh264, `-ugly` has x264), fails with what to install, never
  a silent fallback: pass `encoder: "ffmpeg"` to use ffmpeg instead.
- `bitrate` (bits/s) defaults to 0.15 bit per pixel per frame (about 4 Mbit/s at 720p30). Keyframes
  every 2 s.
- The frame size in pixels (`width × scale`, `height × scale`) must be even, at most 4096.
- `fps` takes whole rates and NTSC ones (23.976, 29.97, 59.94 are written as n×1000/1001).

`videoRender.client(app).encoders()` says what this machine has:

```ts
[{ encoder: "os", backend: "media-foundation", available: true, formats: [{ container: "mp4", codec: "h264", element: "NVIDIA H.264 Encoder MFT" }] },
 { encoder: "ffmpeg", backend: "ffmpeg", available: true, version: "7.1", formats: [/* h264, vp9, vp8 */] }]
```

## Audio

Not included: the videos have no audio track. `<video>`/`<audio>` elements are played by the
native runtime's platform media players, which run on real time and are not part of the
WebAssembly tree `@tarve/headless` draws, so their picture and sound are not in the frames either.

## API

```ts
defineVideo(definition: VideoDefinition): VideoDefinition
renderVideo(program: string | URL, options: RenderVideoOptions): Promise<VideoRenderResult>
```

A video program's `export default defineVideo({ … })`:

| Field | |
|---|---|
| `view` | A VNode, or `(clock: VideoClock) => VNode` |
| `onStart(app, clock)` | Once the offscreen app is up, before the first frame: timers, `requestAnimationFrame` loops (the clock stays at 0 until it is done: it cannot await a timer) |
| `plugins` | Plugins the view's app installs (this one is installed already) |
| `fonts` | Extra fonts, as in `@tarve/headless` |

`renderVideo`'s options:

| Option | Default | |
|---|---|---|
| `output` | — | The file; `.mp4` or `.webm` picks the container |
| `fps` | — | Frames per second |
| `duration` / `frames` | — | Length in seconds, or in frames |
| `width`, `height` | the Window's | Logical size (a view that is not a Window gets one, 640×480 by default) |
| `scale` | `1` | Device pixels per logical pixel |
| `container`, `codec` | from `output`; `h264` in MP4, `vp9` in WebM | |
| `encoder` | `"os"` | `"os"` or `"ffmpeg"` |
| `ffmpeg` | `"ffmpeg"` | The executable for `encoder: "ffmpeg"` |
| `bitrate` | 0.15 × w × h × fps | Bits per second |
| `date` | 2000-01-01T00:00:00Z | `Date.now()` at the first frame (ms or a Date); `Date.now()` for the time of rendering |
| `theme`, `assetRoot` | | As in `@tarve/headless` |
| `onProgress({ frame, frames })` | | After each frame is written |
| `signal` | | An `AbortSignal`: ends the render process and deletes the unfinished file |

The result: `output`, `container`, `codec`, `backend`, `element`, `width`/`height` (pixels),
`fps`, `frames`, `duration`, `elapsedMs` and `framesPerSecond` (the whole render's wall time,
the render process's start included), and `peakMemoryBytes` (the render process's, where the
runtime reports it: Bun, Node.js). A view or a timer that throws fails the render with its error;
a failed or aborted render leaves no file. What the program writes to its standard output and
error goes to this process's.

From an app, install the plugin and use its commands (`videoRender.client(app)`):

- `render(program, options)`: `renderVideo`, in its own process; the app is left alone.
- `encoders({ ffmpeg? })`: what each encoder writes here, or why it cannot.
- `openEncoder({ output, width, height, fps, … })`: write RGBA frames yourself (`write(rgba)`,
  `finish()`, `abort()`). The OS encoder opens on its own thread while you draw: when it cannot,
  `write` or `finish` rejects with the reason.
- `readFrames(path, { frames? })`: decode a file's frames to RGBA with the OS decoder
  (Media Foundation, GStreamer): thumbnails, or checking a render.

```tsx
import videoRender from "@tarve/plugin-video-render";
const app = createApp(App, { plugins: [videoRender] });
await videoRender.client(app).render("slide.tsx", { output: "slide.mp4", fps: 30, duration: 3, width: 1920, height: 1080 });
```

## Platforms and runtimes

Windows x64 and Linux x64, on Bun, Node.js 26.10+ (`node:ffi`) and txiki.js (`tjs:ffi`); `tarve
build` embeds the native library. macOS and Android answer `VideoRenderUnsupportedError` (the
encoders are not written there). Installing the plugin costs an app nothing until it renders: the
native library and `@tarve/headless` load on first use, in the render process; outside one,
importing the plugin reads one environment variable.

## Speed

Drawing dominates: the CPU painter draws a 1280×720 frame in about 20 ms, the encoders keep up on
their own thread. With Bun, `scripts/bench.tsx` and the example's 150 frames at 720p30:

| Machine | Drawing alone | Encoding alone | Whole render | Peak resident memory |
|---|---|---|---|---|
| Windows, AMD GPU | 49 frames/s | 241 (Media Foundation, `AMDh264Encoder`) | 40 frames/s (example: 35) | 387 MB |
| Windows, NVIDIA RTX GPU | 47 frames/s | 120 (Media Foundation, its 1–1.5 s startup included), 224 (libx264), 91 (VP9) | 33–39 frames/s | 265 MB (ffmpeg) to 350 MB (Media Foundation) |

The whole render runs at 1.1–1.3× real time; most of the memory is the offscreen app and, with
Media Foundation, the GPU driver loaded into the process.

## Building from the repository

The native library is a standalone Rust crate (`native/`, its own `[workspace]`), built per
target into the paths package.json `tarve.native` lists:

```sh
bun run build:plugin:video-render   # cargo build --release, copied to native/<target>/
bun run test:plugins video-render   # the library, cargo test, bun test plugins/video-render
bun run smoke:plugin:video-render   # the same scenarios on Node.js and txiki.js
bun plugins/video-render/scripts/bench.tsx [frames] [--scale 2]
```

The tests render a film (`test/videos/film.tsx`) of bars, each moved by another clock reader
(keyframes, a transition, `requestAnimationFrame`, the render clock, `Date.now()`, `new Date()`,
`performance.now()`, a 500 ms `setTimeout`, a 100 ms `setInterval`) on frames that each keep the
thread busy longer than they last, decode it, check each frame's time and the bars' widths (the
timeout's bar fills at frame 15 exactly), compare frames with direct captures and check the
file's colour description; through each encoder that is available here, and the explicit error
where one is not. On Node.js and txiki.js (`smoke:plugin:video-render`) the test videos run as the
bundles and executables `tarve` makes of them.
