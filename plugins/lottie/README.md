# @tarve/plugin-lottie

Lottie animations in Tarve apps: Bodymovin JSON and `.lottie` (dotLottie) archives, drawn by
[velato](https://github.com/linebender/velato) into [vello_cpu](https://github.com/linebender/vello)
in the plugin's native library, straight into a `<surface>`, at the animation's own frame rate.

```tsx
import { Window, createApp } from "@tarve/core";
import lottie, { Lottie, type LottieController } from "@tarve/plugin-lottie";

let player: LottieController | undefined;
createApp(() => (
  <Window>
    <Lottie src="./loader.lottie" autoplay loop width={240} ref={handle => { player = handle ?? undefined; }}
      onComplete={() => console.log("done")} />
  </Window>
), { plugins: [lottie] });
```

Platforms: Windows x64, Linux x64, Android (arm64-v8a, x86_64). macOS is not a target: the plugin's
`setup`, `<Lottie>` and `openLottie` throw `LottieUnsupportedError` there.

## `<Lottie>`

| Prop | |
| --- | --- |
| `src` | A file path (a JSON file's images load from its folder), the file's bytes, or the parsed JSON. A new value opens it anew. |
| `animation` | A `.lottie` archive's animation (its manifest id); the first by default. |
| `autoplay` | Starts playing once the box is laid out and shown. |
| `loop` | `true` repeats for ever; a number repeats that many times after the first play. |
| `speed`, `direction` | Rate (default 1) and `1` forwards / `-1` backwards. |
| `segment` | `[start, end]` frames (`end` not shown) or a marker's name. |
| `fit` | `contain` (default), `cover` or `fill`, as CSS `object-fit`. |
| `width`, `height` | The box in CSS px; the animation's size by default, one side keeps the aspect ratio. |
| `slots` | Slot values by slot id (`#rrggbb[aa]` colours, numbers, arrays, Lottie properties): the dynamic colour and value overrides velato supports. |
| `reducedMotionFrame` | Under the system's reduced-motion setting it holds this frame (number or marker); the segment's first by default. |
| `onLoad`, `onFrame`, `onLoop`, `onComplete`, `onError` | Opened (with its `LottieInfo`), each frame drawn, each loop (count so far), end with no loop left, failure (thrown without it). |
| `ref` | A `LottieController`: `play()`, `pause()`, `stop()`, `seek(frame)`, `seekProgress(0..1)`, `setSpeed`, `setDirection`, `setLoop`, `setSegment`, `setSlots`, and `info`, `frame`, `progress`, `playing`, `loops`. |

`style`, `id` (the surface's) and `app` (another window's app) pass through; with `ariaLabel`
assistive technology reads it as an image of that name. It draws at the box's size in device
pixels, up to 16,384 a side (a larger box fails with `onError`, nothing allocated).

Text overrides are not available: velato 0.13 draws no text layers. They are skipped and listed in
`info.warnings`, as is everything else velato does not draw as the file says: camera layers,
fill/tint effects, missing images, stroke dashes (drawn solid), a radial gradient's highlight,
a gradient's opacity, masks other than one add or intersect mask followed by intersect ones,
auto-orient, and rounded corners, merge paths, zig zag, offset path, pucker/bloat and twist.

## Drawing frames yourself

`openLottie(bytes, { app?, animation?, directory?, slots? })` returns a `LottieAnimation`:
`info` (`first`, `end`, `fps`, `width`, `height`, `markers`, `animations`, `animation`, `slots`,
`warnings`), `render(frame, width, height, fit, rgba)` into a straight-alpha RGBA buffer,
`setSlots(slots)` and `close()`. `LottiePlayer` is the playback state machine `<Lottie>` uses, on
any `FrameClock` (`request`/`cancel`).

## How it runs

- The library loads with the app's first animation; an app that shows none loads nothing.
- `<Lottie>` is a `<surface frames>`. The native library rasterizes each frame on the CPU and hands
  it to the surface itself (`tarve_surface_present`, the Tarve library's C ABI, found from the
  plugin's emit address): the pixels never reach JavaScript, and no tree renders per frame. The UI
  composes the surface's last picture in its frame, with the box's clip, radius and opacity.
- Playback asks for the next frame when the frame shown changes next (`tarve_surface_request_frame`
  with that delay: 33 ms for a 30 fps animation at speed 1), not every display frame. The core
  sends that `frame` only while the surface's box was drawn on screen and its window is shown,
  not minimized or covered (on Wayland, where the system doesn't tell an app its window is hidden,
  minimized or covered, only the box being drawn stops it); it does not wake the loop otherwise. It
  also holds it until the last
  picture has been shown: on a device whose frames take longer than the animation's, the plugin
  draws only the frames that reach the screen. Paused, completed, reduced-motion
  and not-yet-laid-out animations ask for nothing and run no timer. A seek, new slots or a new
  size asks for one frame.
- The core sends `frame` at the start of the display frame the delay ends in, with every other
  animation's due in it: they draw together and show together in the next display frame, one
  repaint of their boxes alone (the rest of the window's last frame is reused). The plugin draws
  the frame of the time it asked for, not of when the event came.

### Untrusted files

An animation is checked when it opens and when its slots change; one past a limit is refused
with an error that names it. The limits stand well above 516 real animations surveyed
(LottieFiles' test-files, the assets of airbnb's lottie-android samples and snapshot tests, and
lottie-web's test animations and demos; velato reads 193 of them, the others were counted from
their JSON the same way):

| Limit | Value | Largest surveyed |
| --- | --- | --- |
| Nesting: a precomp in a precomp, a matte whose source has a matte (velato draws them recursively, on the calling thread's stack) | 64 levels | 5 |
| A frame's drawing: layers, masks, effects, paths, and the paths each fill, stroke and trim covers; a precomp's at each use, a repeater's at its largest copy count (an eased count's overshoot included) | 50,000 | 3,583 |
| Images, decoded (4 bytes a pixel, all of an animation's together; each checked from its PNG or JPEG header before decoding) | 128 MiB, 16,384 px a side | 10.5 MB, 1,891 px |
| A `.lottie` archive's entries read, inflated | 128 MiB | 87 KB |

At the drawing limit a frame takes 14 to 16 ms at 32 px and 39 to 61 ms at 256 px on one core
of an Intel Core Ultra 7 255HX; the deepest nesting allowed draws on a 256 KiB stack (the
plugin's tests). An image file of a JSON animation outside its folder (`..`, an absolute path) is
not read: it is left out with a warning, as a missing one is.

### Cost per animation

`bun run bench:plugin:lottie` on a Windows x64 desktop: one 300 px `<Lottie>` per scenario (four
in `busy-x4`; 400 px in the `@400` rows), 5 s each; CPU of every thread of the app process (one
core = 100) from its CPU cycles and from its kernel + user times, and GPU 3D utilisation,
sampled from outside the process. Per frame: rasterizing and handing the picture to the
surface, in the plugin; the core's frame for it (here the core's CPU renderer, a 1320 × 460
window at scale 1). `core-text-30` has no animation: a line of text the app changes 30 times a
second, what any 30 fps update costs.

| Scenario | Animation fps | Frames/s reached | Presented frames/s | CPU % (cycles / times) | Per frame, p50 / p95 ms | Core frame, p50 / p95 ms | GPU 3D % |
| --- | --- | --- | --- | --- | --- | --- | --- |
| no animation | - | 0 | 0 | 0.2 / 0 | - | - | 0 |
| `core-text-30` | - | 29.8 | 29.8 | 4.8 / 3.3 | - | 0.16 / 0.22 | 0 |
| `busy`, paused | 30 | 0 | 0 | 0.2 / 0 | - | - | 0 |
| shapes | 30 | 30 | 30 | 5.5 / 5.9 | 0.18 / 0.20 | 0.60 / 0.79 | 0 |
| gradient-trim | 24 | 24 | 24 | 4.1 / 6.4 | 0.20 / 0.28 | 0.57 / 0.73 | 0 |
| matte-precomp | 20 | 20 | 20 | 4.1 / 6.6 | 0.43 / 0.48 | 0.61 / 0.70 | 0 |
| repeater | 30 | 30 | 30 | 4.9 / 4.4 | 0.25 / 0.32 | 0.55 / 0.67 | 0 |
| busy | 30 | 30 | 30 | 7.2 / 7.1 | 0.93 / 1.27 | 0.56 / 0.72 | 0 |
| busy × 4 | 4 × 30 | 120 | 30 | 21.0 / 20.7 | 0.88 / 1.21 | 2.05 / 2.20 | 1 |
| shapes@400 | 30 | 30.2 | 30 | 6.3 / 6.9 | 0.24 / 0.32 | 0.93 / 1.10 | 0 |
| gradient-trim@400 | 24 | 24 | 24 | 5.2 / 1.1 | 0.28 / 0.38 | 0.94 / 1.09 | 0 |
| matte-precomp@400 | 20 | 20 | 20 | 5.7 / 2 | 0.68 / 1.03 | 0.97 / 1.15 | 0 |
| repeater@400 | 30 | 30 | 30.2 | 6.5 / 6.7 | 0.38 / 0.54 | 0.91 / 1.19 | 0 |
| busy@400 | 30 | 30 | 30 | 9.1 / 7.3 | 1.23 / 1.65 | 0.92 / 1.16 | 0 |

The same run on the core's GPU renderer (D3D11), CPU % by cycles / times, presented frames/s:
no animation 0.1 / 0.7, 0; `core-text-30` 3.4 / 3.4, 30.2; paused 0.1 / 0, 0; shapes 4.4 / 5.3,
30; gradient-trim 3.4 / 0.4, 24; matte-precomp 3.4 / 0, 20; repeater 4.3 / 3.8, 30; busy
6.6 / 5.3, 30; busy × 4 19.6 / 20.5, 30 (GPU 3D 1 %); the `@400` rows 4.5 to 8.2 by cycles at
their animation's fps.

Four 30 fps animations started together draw in the same display frames and show in one
repaint: 30 presented frames a second on both renderers, where they presented 44.9 (CPU
renderer) and 56.6 (D3D11) with each frame sent when due and each picture repainting the whole
window; busy × 4 then took 27.9 and 21.4 % CPU by cycles, now 21.0 and 19.6. A new picture
repaints its surface alone: the rest of the window's last frame is reused.

Rasterizing alone, 300 px, p50 / p95 ms per frame: shapes 0.091 / 0.111, gradient-trim
0.095 / 0.142, matte-precomp 0.334 / 0.459, repeater 0.203 / 0.249, busy 0.814 / 1.162.

A playing animation draws and presents a frame each time its shown frame changes, in the
display frame its time falls in: 33 ms apart at 30 fps, 50 ms at 20, and 33 or 50 ms (41.7 on
average) at 24 fps on this 60 Hz display. It costs about what the core's own 30 fps
text update does; a paused one costs what no animation does. Kernel + user times count in
15.6 ms ticks on Windows, too coarse at these loads (gradient-trim@400's 1.1 against 5.2 by
cycles).

`bun run bench:plugin:lottie:android` on the Android emulator (`sdk_gphone64_x86_64`, on
another Windows x64 machine than the desktop above, the core's Vulkan renderer): the same
scenarios, 300 px boxes at scale 2.625 (788 px pictures) and the `@400` rows at 400 px
pictures (152 px boxes); the app's CPU from `/proc/<pid>/stat`, GPU 3D of the emulator process
(all of the guest's drawing). Interval: between the plugin's presents.

| Scenario | Picture px | Animation fps | Frames/s reached | Presented frames/s | CPU % | Per frame, p50 / p95 ms | Core present, p50 / p95 ms | Interval p50 ms | Emulator GPU 3D % |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| no animation | - | - | 0 | 0 | 0.4 | - | - | - | 0 |
| `core-text-30` | - | - | 30 | 30 | 31.9 | - | 7.9 / 11.4 | 33.4 | 7.3 |
| `busy`, paused | 788 | 30 | 0 | 0 | 1.4 | - | - | - | 0 |
| shapes | 788 | 30 | 19.6 | 15.5 | 80.6 | 1.75 / 3.43 | 48.0 / 61.9 | 59.7 | 3.9 |
| gradient-trim | 788 | 24 | 18.8 | 15.1 | 81.8 | 1.89 / 3.40 | 50.5 / 63.2 | 60.4 | 4.2 |
| matte-precomp | 788 | 20 | 16.4 | 15 | 85.8 | 5.29 / 7.61 | 49.5 / 60.6 | 62.9 | 4 |
| repeater | 788 | 30 | 17.8 | 16.3 | 78.5 | 1.99 / 3.52 | 43.6 / 52.4 | 59.3 | 4.8 |
| busy | 788 | 30 | 19.6 | 18.2 | 86 | 3.11 / 5.45 | 42.3 / 48.3 | 51.3 | 3.4 |
| busy × 4 | 788 | 4 × 30 | 70.4 | 16.2 | 94 | 1.35 / 2.98 | 53.6 / 64.7 | 63.5 | 4.1 |
| shapes@400 | 400 | 30 | 29.8 | 29.1 | 60.1 | 0.51 / 1.06 | 18.0 / 25.8 | 33.5 | 6 |
| gradient-trim@400 | 400 | 24 | 22.8 | 22.5 | 54.2 | 0.66 / 1.52 | 19.4 / 28.8 | 41.5 | 6.9 |
| matte-precomp@400 | 400 | 20 | 20 | 20 | 45.7 | 1.33 / 2.58 | 19.7 / 25.5 | 50.0 | 6.8 |
| repeater@400 | 400 | 30 | 30.2 | 29.9 | 62.2 | 0.85 / 1.77 | 18.1 / 23.7 | 33.4 | 8.9 |
| busy@400 | 400 | 30 | 30 | 29.5 | 68.5 | 2.31 / 4.57 | 19.2 / 25.0 | 33.7 | 7.9 |

Rasterizing alone, 788 px, p50 / p95 ms per frame: shapes 0.68 / 1.44, gradient-trim
0.68 / 1.19, matte-precomp 3.12 / 5.58, repeater 1.41 / 2.48, busy 2.37 / 5.18.

There the core's present of a frame is what costs: 42 to 54 ms (p50) with a 788 px picture,
18 to 20 ms with a 400 px one, 7.9 ms for `core-text-30`, against 1.3 to 5.3 ms for the plugin
(rasterizing and handing the picture over). A build
instrumented for it put 41.7 ms of shapes' 50.7 ms present (p50, 788 px) in the renderer writing
the new picture into its GPU image atlas; writing one 788 px picture into GPU-visible memory on
this emulator took 40 to 42 ms (p50) by every route tried (`write_texture`, a mapped staging
buffer), against 0.24 ms for the same copy into ordinary memory. So 400 px animations play at
or near their own fps (gradient-trim reached 22.8 of its 24 in this run, 24 in an earlier one),
at CPU in proportion to it (2.0 to 2.4 % per frame a second), and
788 px ones show 15 to 18 frames a second, the plugin drawing only the frames that reach the
screen. Not measured on an Android device. A paused animation costs what none does there too.

### Why velato + vello_cpu

Mean milliseconds per frame on one thread, every frame of each fixture, on a Windows x64 laptop
(Intel Core Ultra 7 255HX; `native/examples/bench.rs` for velato, `scripts/compare-renderers.py`
for ThorVG and rlottie through thorvg-python 1.1.4 and rlottie-python 1.3.8):

| Fixture | velato 256 px | ThorVG 256 px | rlottie 256 px | velato 512 px | ThorVG 512 px | rlottie 512 px |
| --- | --- | --- | --- | --- | --- | --- |
| shapes | 0.087 | 0.152 | 0.299 | 0.361 | 0.363 | 0.828 |
| gradient-trim | 0.102 | 0.115 | 0.181 | 0.308 | 0.353 | 0.723 |
| matte-precomp | 0.321 | 0.240 | 0.214 | 1.087 | 0.779 | 1.015 |
| repeater | 0.201 | 0.127 | 0.085 | 0.793 | 0.535 | 0.802 |
| busy | 0.868 | 1.996 | 0.988 | 1.742 | 2.977 | 4.841 |

None is faster on every fixture; velato is fastest on the heaviest one (`busy`: 24 layers of
morphing paths, gradient strokes, trims and a repeater) at both sizes. It is pure Rust on the
vello_cpu version the core uses, so every target builds with cargo alone (ThorVG and rlottie need
a C++ toolchain per target). ThorVG is the more accurate: it matches all of After Effects' frames
below, where velato leaves out the features listed above, each reported in `info.warnings`.
Velato's GPU path (vello) would need a plugin-owned wgpu device: the core does not expose its GPU
device or surfaces to plugins.

## Accuracy

`cargo test --release --manifest-path plugins/lottie/native/Cargo.toml` compares rendered frames
with reference frames (pixels over white, a pixel differing by more than 40/255 in a channel
counts; at most 1% of the pixels may differ). An animation with no warnings must match every
reference, and one with warnings must not, so a warning that stops being true fails too:

- `fixtures/cc0/`: 11 animations from [LottieFiles/test-files](https://github.com/LottieFiles/test-files)
  (CC0 1.0, see `fixtures/cc0/LICENSE`) against the 20 frames After Effects rendered. Seven match
  (13 frames); the other four differ, each by what its warning names. Largest share of differing
  pixels per animation, with ThorVG's and rlottie's (`compare-renderers.py accuracy`):

  | Animation | velato | ThorVG | rlottie | velato's warning |
  | --- | --- | --- | --- | --- |
  | bezier-ease, group-opacity, matte-above, precomp-time-stretch, trim-simultaneously | ≤ 1% | ≤ 0.09% | ≤ 4.17% | |
  | star-round | ≤ 1% | 0% | 22.80% | |
  | stroke-gradient | ≤ 1% | 0.05% | 1.34% | |
  | gradient-radial-highlight | 45.97% | 0% | 0% | highlight of a radial gradient |
  | mask-multiple | 17.12% | 0.09% | 0.12% | masks drawn as an intersection |
  | position-path-auto-orient | 7.42% | 0.41% | 4.38% | auto-orient |
  | stroke-dash | 4.16% | 0% | 2.56% | dashes |
- `fixtures/{shapes,gradient-trim,matte-precomp,repeater,busy}.json` (written for this package,
  Apache-2.0 like it) against ThorVG's frames (`scripts/reference-frames.py`). ThorVG fades a
  repeater's first copy, where the Lottie spec and lottie-web start at the start opacity; `busy`
  keeps its repeater opaque and a test pins the spec's behaviour.

## Development

```sh
bun run build:plugin:lottie     # the host's library into native/<target>/
bun run test:plugins lottie     # the library, fixtures check, native tests, bun test
bun run smoke:plugin:lottie     # the same scenarios on Node.js and txiki.js
bun run lint:plugin:lottie      # clippy
bun run bench:plugin:lottie     # CPU/GPU per animation on a Windows desktop
bun run bench:plugin:lottie:android  # the same on the Android emulator or device on adb
cd plugins/lottie && bun run example
```

Android libraries: `bun plugins/lottie/scripts/build-native.ts android-arm64 android-x64`
(cargo-ndk and the NDK).
