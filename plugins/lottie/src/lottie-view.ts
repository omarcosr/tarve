// <Lottie>: an animation shown in a `<surface frames>`. The native library draws each frame
// straight into the surface (`tarve_surface_present`): its pixels never reach JavaScript and no
// tree renders. Playback is timed by the surface's frame requests (`tarve_surface_request_frame`):
// one `frame` event when the frame shown changes next, which the core sends only while the surface
// is on screen in a shown window. Paused, completed or reduced-motion playback asks for none.
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import {
  component, expose, onCleanup, viewport,
  type AppHandle, type RefProp, type Style, type SurfaceEvent,
} from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import type { LottieAnimation, LottieFit, LottieInfo, LottieSlots } from "./native";
import { LottiePlayer, type FrameClock, type LottieDirection, type LottieLoop, type LottieSegment } from "./player";
import { assertSupported, installedApp, openFor } from "./registry";

/** What a `<Lottie>`'s `ref` gets. */
export interface LottieController {
  readonly info: LottieInfo;
  /** The frame showing (the animation's own numbering). */
  readonly frame: number;
  /** 0 (the segment's start) to 1 (its last frame). */
  readonly progress: number;
  readonly playing: boolean;
  /** Loops since playback started. */
  readonly loops: number;
  play(): void;
  pause(): void;
  /** Pauses at the segment's start (its last frame when reversed). */
  stop(): void;
  /** Shows a frame; playing continues from it. */
  seek(frame: number): void;
  /** Shows the frame `progress` (0 to 1) through the segment. */
  seekProgress(progress: number): void;
  setSpeed(speed: number): void;
  setDirection(direction: LottieDirection): void;
  setLoop(loop: LottieLoop): void;
  /** Plays within a segment (`[start, end]` frames or a marker's name), `null` the whole animation. */
  setSegment(segment: LottieSegment | null): void;
  /** Sets every slot's value (colours, numbers…): a slot left out takes the file's again. */
  setSlots(slots: LottieSlots): void;
}

export interface LottieProps {
  /**
   * Bodymovin JSON or a `.lottie` archive: a file path (a JSON file's images load from its
   * folder), the file's bytes, or the parsed JSON. A new value opens it anew.
   */
  src: string | Uint8Array | object;
  /** A `.lottie` archive's animation (its manifest id); its first by default. */
  animation?: string;
  /** Starts playing once shown. */
  autoplay?: boolean;
  /** `true` repeats for ever; a number repeats that many times after the first play. Default false. */
  loop?: LottieLoop;
  /** Default 1. */
  speed?: number;
  /** 1 forwards (default), -1 backwards. */
  direction?: LottieDirection;
  /** Plays within `[start, end]` frames (`end` not shown) or a marker's range. */
  segment?: LottieSegment | null;
  /** How the animation fills the box: `contain` (default), `cover` or `fill`, as CSS `object-fit`. */
  fit?: LottieFit;
  /** The box in CSS px; the animation's own size by default, one side given keeps its aspect ratio. */
  width?: number;
  height?: number;
  /** Slot values (`#rrggbb` colours, numbers, arrays or Lottie properties), by slot id. */
  slots?: LottieSlots;
  /** Under reduced motion it holds this frame (a number or a marker's name); the segment's first by default. */
  reducedMotionFrame?: number | string;
  onLoad?: (info: LottieInfo) => void;
  /** An animation that cannot open or draw; without it, the error is thrown. */
  onError?: (error: Error) => void;
  /** Each frame drawn. */
  onFrame?: (frame: number) => void;
  /** Each time playback goes round again, with the loops so far. */
  onLoop?: (loops: number) => void;
  /** Playback reached the end with no loop left. */
  onComplete?: () => void;
  /** The box's style (it may size it: `flex: 1`, percentages). */
  style?: Style;
  /** The surface's id. */
  id?: string;
  /** What the animation shows, for assistive technology: it is then read as an image. */
  ariaLabel?: string;
  ref?: RefProp<LottieController>;
  /** The app (or `openWindow` window) it is in; the one the plugin is installed in by default. */
  app?: AppHandle;
}

let views = 0;

function sourceOf(src: LottieProps["src"]): { bytes: Uint8Array; directory?: string } {
  if (typeof src === "string") {
    const path = resolve(src);
    return { bytes: readFileSync(path), directory: dirname(path) };
  }
  if (src instanceof Uint8Array) return { bytes: src };
  if (src && typeof src === "object") return { bytes: new TextEncoder().encode(JSON.stringify(src)) };
  throw new TypeError("<Lottie> src is a file path, the file's bytes or its parsed JSON");
}

const sameSegment = (a: LottieSegment | null | undefined, b: LottieSegment | null | undefined) =>
  a === b || (Array.isArray(a) && Array.isArray(b) && a[0] === b[0] && a[1] === b[1]);

/**
 * @internal The clock a `<Lottie>` plays on: `ask(delay)` asks its surface for a `frame` event in
 * `delay` ms, which `frame()` hands to the callback waiting. The core sends a `frame` up to a
 * display frame early, with the others due in that display frame, which shows them all: the
 * callback gets the time it asked for, and the next request is timed from it.
 */
export function surfaceClock(ask: (delay: number) => void, now: () => number = () => performance.now()): FrameClock & { frame(): void } {
  let waiting: ((time: number) => void) | undefined;
  /** When the frame waiting is due. */
  let due = 0;
  /** The time of the frame drawn last, up to a display frame ahead of `now`. */
  let drawnFor = 0;
  const clock = {
    now: () => Math.max(now(), drawnFor),
    request(delay: number, callback: (time: number) => void) {
      waiting = callback;
      due = clock.now() + delay;
      ask(Math.max(0, due - now()));
    },
    cancel() {
      waiting = undefined;
    },
    frame() {
      const callback = waiting;
      waiting = undefined;
      drawnFor = Math.max(now(), due);
      callback?.(drawnFor);
    },
  };
  return clock;
}

/**
 * A Lottie animation (Bodymovin JSON or `.lottie`) in a surface: `autoplay`, `loop`, `speed`,
 * `direction` and `segment` drive it, its `ref` plays, pauses and seeks it. Paused, completed or
 * not shown, it costs no frames; under reduced motion it holds `reducedMotionFrame`.
 */
export const Lottie = component((initial: LottieProps) => {
  assertSupported();
  let props = initial;
  const app = (): AppHandle => props.app ?? installedApp();
  const id = initial.id ?? `tarve-lottie-${++views}`;
  let animation: LottieAnimation | undefined;
  let player: LottiePlayer | undefined;
  /** The surface frames go to (its `TarveFrames` handle and device size), once ready. */
  let surface: { handle: bigint; width: number; height: number } | undefined;
  let slotsKey = JSON.stringify(initial.slots ?? {});
  let disposed = false;

  function fail(error: unknown): void {
    const failure = error instanceof Error ? error : new Error(String(error));
    if (!props.onError) throw failure;
    props.onError(failure);
  }

  /** The surface went (its `ready` or `destroyed` event follows): nothing draws until it is back. */
  function lost(): void {
    surface = undefined;
    activate();
  }

  const clock = surfaceClock(delay => {
    if (surface && animation && !animation.requestFrame(surface.handle, delay)) lost();
  });

  function draw(frame: number): void {
    if (!animation || !surface) return;
    try {
      if (!animation.present(frame, surface.handle, surface.width, surface.height, props.fit ?? "contain")) lost();
    } catch (error) {
      player?.pause();
      fail(error);
    }
  }

  function open(): void {
    player?.dispose();
    animation?.close();
    player = animation = undefined;
    try {
      const { bytes, directory } = sourceOf(props.src);
      animation = openFor(app(), bytes, { animation: props.animation, directory, slots: props.slots }, true);
    } catch (error) {
      fail(error);
      return;
    }
    player = new LottiePlayer(animation.info, clock, {
      draw,
      frame: frame => props.onFrame?.(frame),
      loop: loops => props.onLoop?.(loops),
      complete: () => props.onComplete?.(),
    }, { speed: props.speed, direction: props.direction, loop: props.loop, segment: props.segment, reducedMotionFrame: props.reducedMotionFrame });
    player.setReducedMotion(viewport().reducedMotion);
    if (props.autoplay) player.play();
    activate();
    props.onLoad?.(animation.info);
  }

  /** Frames run once the surface is ready with a size. */
  function activate(): void {
    player?.setActive(!disposed && !!surface && surface.width > 0 && surface.height > 0);
  }

  const onSurface = (event: SurfaceEvent): void => {
    if (event.type === "frame") {
      clock.frame();
      return;
    }
    if (event.type === "ready") {
      surface = undefined;
      if (event.handleType === "TarveFrames" && event.handle) surface = { handle: BigInt(event.handle), width: event.width, height: event.height };
      else fail(new Error(`<Lottie>: a ${event.handleType ?? "handleless"} surface cannot show it`));
    } else if (event.type === "resize") {
      if (surface) surface = { ...surface, width: event.width, height: event.height };
    } else if (event.type === "destroyed") {
      surface = undefined;
    } else {
      fail(new Error(`<Lottie>: the surface is unsupported here${event.message ? `: ${event.message}` : ""}`));
      return;
    }
    activate();
    player?.invalidate();
  };

  const live = (): { animation: LottieAnimation; player: LottiePlayer } => {
    if (!animation || !player) throw new Error("<Lottie>: the animation did not open");
    return { animation, player };
  };
  const controller: LottieController = {
    get info() { return live().animation.info; },
    get frame() { return live().player.frame; },
    get progress() { return live().player.progress; },
    get playing() { return live().player.playing; },
    get loops() { return live().player.loops; },
    play: () => live().player.play(),
    pause: () => live().player.pause(),
    stop: () => live().player.stop(),
    seek: frame => live().player.seek(frame),
    seekProgress: progress => live().player.seekProgress(progress),
    setSpeed: speed => live().player.setSpeed(speed),
    setDirection: direction => live().player.setDirection(direction),
    setLoop: loop => live().player.setLoop(loop),
    setSegment: segment => live().player.setSegment(segment),
    setSlots: slots => {
      const { animation, player } = live();
      animation.setSlots(slots);
      player.invalidate();
    },
  };
  expose(initial.ref, controller);

  open();
  onCleanup(() => {
    disposed = true;
    player?.dispose();
    animation?.close();
  });

  return (next: LottieProps): Child => {
    const previous = props;
    props = next;
    if (next.src !== previous.src || next.animation !== previous.animation) {
      slotsKey = JSON.stringify(next.slots ?? {});
      open();
    } else if (player && animation) {
      if (next.speed !== previous.speed) player.setSpeed(next.speed ?? 1);
      if (next.direction !== previous.direction) player.setDirection(next.direction ?? 1);
      if (next.loop !== previous.loop) player.setLoop(next.loop ?? false);
      if (!sameSegment(next.segment, previous.segment)) player.setSegment(next.segment ?? null);
      if (next.reducedMotionFrame !== previous.reducedMotionFrame) player.setReducedMotionFrame(next.reducedMotionFrame);
      const key = JSON.stringify(next.slots ?? {});
      if (key !== slotsKey) {
        slotsKey = key;
        animation.setSlots(next.slots ?? {});
        player.invalidate();
      }
      if (next.fit !== previous.fit) player.invalidate();
    }
    player?.setReducedMotion(viewport().reducedMotion);
    const info = animation?.info;
    const width = next.width ?? (info ? (next.height !== undefined ? next.height * info.width / info.height : info.width) : 0);
    const height = next.height ?? (info ? (next.width !== undefined ? next.width * info.height / info.width : info.height) : 0);
    return jsx("surface", { id, frames: true, onSurface, ...(next.ariaLabel ? { role: "img", ariaLabel: next.ariaLabel } : {}), style: { width, height, ...next.style } });
  };
});
