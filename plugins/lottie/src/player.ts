// Playback of an animation on a frame clock (a `<surface>`'s frame requests): the frame advances by
// the time between two callbacks, at the animation's frame rate times `speed`. A callback is asked
// for only when the frame shown changes next, or at once when something changed what shows; paused,
// completed, hidden or reduced-motion playback asks for none.
import type { LottieInfo } from "./native";

/**
 * When playback runs: `request(delay, callback)` calls `callback` once with the time then, `delay`
 * ms from now at the earliest (0: as soon as it can), replacing the callback waiting; `cancel`
 * drops it. `now` is the time callbacks are given.
 */
export interface FrameClock {
  now(): number;
  request(delay: number, callback: (time: number) => void): void;
  cancel(): void;
}

/** `[start, end]` frames (it plays `start` to `end - 1`), or a marker's name. */
export type LottieSegment = readonly [start: number, end: number] | string;
export type LottieDirection = 1 | -1;
/** `true` repeats for ever; a number repeats that many times after the first play. */
export type LottieLoop = boolean | number;

export interface PlayerOptions {
  speed?: number;
  direction?: LottieDirection;
  loop?: LottieLoop;
  segment?: LottieSegment | null;
  /** Under reduced motion: the frame shown (a number or a marker's name); the segment's first by default. */
  reducedMotionFrame?: number | string;
}

export interface PlayerHooks {
  /** Shows `frame`. */
  draw(frame: number): void;
  /** A frame was drawn. */
  frame?(frame: number): void;
  /** Playback went round again: the loops so far. */
  loop?(loops: number): void;
  /** Playback reached the segment's end (its start when reversed) with no loop left. */
  complete?(): void;
}

function checkSpeed(speed: number): number {
  if (!(Number.isFinite(speed) && speed > 0)) throw new RangeError(`@tarve/plugin-lottie: speed must be a positive number (got ${speed}); reverse with direction -1`);
  return speed;
}

function checkDirection(direction: number): LottieDirection {
  if (direction !== 1 && direction !== -1) throw new RangeError(`@tarve/plugin-lottie: direction is 1 or -1 (got ${direction})`);
  return direction;
}

function checkLoop(loop: LottieLoop): LottieLoop {
  if (typeof loop !== "boolean" && !(Number.isInteger(loop) && loop >= 0)) throw new RangeError(`@tarve/plugin-lottie: loop is a boolean or a count of repeats (got ${loop})`);
  return loop;
}

export class LottiePlayer {
  readonly #info: LottieInfo;
  readonly #clock: FrameClock;
  readonly #hooks: PlayerHooks;
  #range: readonly [number, number];
  #speed = 1;
  #direction: LottieDirection = 1;
  #loop: LottieLoop = false;
  #reducedMotionFrame: number | string | undefined;
  #frame: number;
  #loops = 0;
  /** play() was asked for and playback has not completed or been paused since. */
  #wanted = false;
  #completed = false;
  #active = false;
  #reducedMotion = false;
  #disposed = false;
  /** Something changed what shows: the next callback draws even if the frame is the same. */
  #dirty = true;
  #drawn: number | undefined;
  #requested = false;
  /** The time playback last advanced to (or started from). */
  #last: number | undefined;

  constructor(info: LottieInfo, clock: FrameClock, hooks: PlayerHooks, options: PlayerOptions = {}) {
    this.#info = info;
    this.#clock = clock;
    this.#hooks = hooks;
    this.#range = [info.first, info.end];
    if (options.speed !== undefined) this.#speed = checkSpeed(options.speed);
    if (options.direction !== undefined) this.#direction = checkDirection(options.direction);
    if (options.loop !== undefined) this.#loop = checkLoop(options.loop);
    if (options.segment != null) this.#range = this.#resolveSegment(options.segment);
    this.#reducedMotionFrame = options.reducedMotionFrame;
    this.#frame = this.#startFrame();
  }

  /** The frame showing (the animation's own numbering, `info.first` to `info.end - 1`). */
  get frame(): number {
    return this.#frame;
  }

  /** Where the frame is in the segment, 0 (its start) to 1 (its last frame). */
  get progress(): number {
    const [start] = this.#range, last = this.#lastFrame();
    return last === start ? 0 : Math.min(1, Math.max(0, (this.#frame - start) / (last - start)));
  }

  /** It plays (or will once shown); false while paused, stopped, completed or under reduced motion. */
  get playing(): boolean {
    return this.#wanted && !this.#reducedMotion;
  }

  /** Loops since playback started. */
  get loops(): number {
    return this.#loops;
  }

  get speed(): number {
    return this.#speed;
  }

  get direction(): LottieDirection {
    return this.#direction;
  }

  get loop(): LottieLoop {
    return this.#loop;
  }

  /** The frames playback runs through: `[start, end]`, `end` not drawn. */
  get segment(): readonly [number, number] {
    return this.#range;
  }

  play(): void {
    if (this.#disposed) return;
    if (this.#completed) {
      this.#completed = false;
      this.#loops = 0;
      this.#frame = this.#startFrame();
      this.#dirty = true;
    }
    if (this.#wanted) return;
    this.#wanted = true;
    this.#last = undefined;
    if (this.#reducedMotion) this.#showReducedMotionFrame();
    this.#schedule();
  }

  pause(): void {
    this.#settle();
    this.#wanted = false;
    this.#last = undefined;
    if (!this.#dirty) this.#unschedule();
  }

  /** Pauses at the segment's start (its last frame when reversed). */
  stop(): void {
    this.pause();
    this.#completed = false;
    this.#loops = 0;
    this.#show(this.#startFrame());
  }

  /** Shows `frame` (clamped into the segment); playing continues from it. */
  seek(frame: number): void {
    if (!Number.isFinite(frame)) throw new RangeError(`@tarve/plugin-lottie: seek takes a frame number (got ${frame})`);
    this.#settle();
    this.#completed = false;
    this.#show(Math.min(this.#lastFrame(), Math.max(this.#range[0], frame)));
  }

  /** Shows the frame `progress` (0 to 1) through the segment. */
  seekProgress(progress: number): void {
    if (!Number.isFinite(progress)) throw new RangeError(`@tarve/plugin-lottie: seekProgress takes 0 to 1 (got ${progress})`);
    const [start] = this.#range;
    this.seek(start + Math.min(1, Math.max(0, progress)) * (this.#lastFrame() - start));
  }

  setSpeed(speed: number): void {
    const checked = checkSpeed(speed);
    this.#settle();
    this.#speed = checked;
    this.#retime();
  }

  setDirection(direction: LottieDirection): void {
    const checked = checkDirection(direction);
    this.#settle();
    this.#direction = checked;
    this.#retime();
  }

  setLoop(loop: LottieLoop): void {
    this.#loop = checkLoop(loop);
  }

  /** Plays within `segment` from now on (`null`: the whole animation), from its start if the frame is outside it. */
  setSegment(segment: LottieSegment | null): void {
    const range = segment == null ? [this.#info.first, this.#info.end] as const : this.#resolveSegment(segment);
    this.#settle();
    this.#range = range;
    this.#completed = false;
    this.#loops = 0;
    if (this.#frame < range[0] || this.#frame > this.#lastFrame()) this.#show(this.#startFrame());
    else if (this.#reducedMotion) this.#showReducedMotionFrame();
    // The callback waiting was timed by the old bounds, which may have held the frame shown.
    else if (this.#shown() !== this.#drawn) this.#retime();
    else this.#schedule();
  }

  setReducedMotionFrame(frame: number | string | undefined): void {
    if (frame !== undefined) this.#resolveFrame(frame);
    this.#reducedMotionFrame = frame;
    if (this.#reducedMotion && this.#wanted) this.#showReducedMotionFrame();
  }

  /** The system asks for no animation: playback holds the reduced-motion frame until it no longer does. */
  setReducedMotion(reduced: boolean): void {
    if (reduced === this.#reducedMotion) return;
    if (reduced) this.#settle();
    this.#reducedMotion = reduced;
    this.#last = undefined;
    if (reduced && this.#wanted) this.#showReducedMotionFrame();
    if (!reduced) this.#schedule();
  }

  /** Whether it is shown: hidden, it asks for no frames and its playback holds. */
  setActive(active: boolean): void {
    if (active === this.#active) return;
    if (!active) this.#settle();
    this.#active = active;
    this.#last = undefined;
    if (active) this.#schedule();
    else this.#unschedule();
  }

  /** Draws the frame again at the next callback (the drawing surface changed). */
  invalidate(): void {
    this.#dirty = true;
    this.#schedule();
  }

  dispose(): void {
    this.#disposed = true;
    this.#wanted = false;
    this.#unschedule();
  }

  #lastFrame(): number {
    const [start, end] = this.#range;
    return Math.max(start, end - 1);
  }

  #startFrame(): number {
    return this.#direction > 0 ? this.#range[0] : this.#lastFrame();
  }

  #resolveSegment(segment: LottieSegment): readonly [number, number] {
    const { first, end, markers } = this.#info;
    if (typeof segment === "string") {
      const marker = markers.find(candidate => candidate.name === segment);
      if (!marker) throw new RangeError(`@tarve/plugin-lottie: no marker ${JSON.stringify(segment)} (the animation has ${markers.map(entry => JSON.stringify(entry.name)).join(", ") || "none"})`);
      if (!(marker.duration > 0)) throw new RangeError(`@tarve/plugin-lottie: marker ${JSON.stringify(segment)} is a moment, not a segment`);
      return this.#resolveSegment([marker.start, marker.start + marker.duration]);
    }
    const [from, to] = segment;
    if (!Number.isFinite(from) || !Number.isFinite(to)) throw new RangeError(`@tarve/plugin-lottie: a segment is [start, end] frames (got [${from}, ${to}])`);
    const start = Math.max(first, from), stop = Math.min(end, to);
    if (!(start < stop)) throw new RangeError(`@tarve/plugin-lottie: segment [${from}, ${to}] holds no frame of ${first} to ${end}`);
    return [start, stop];
  }

  #resolveFrame(frame: number | string): number {
    if (typeof frame === "string") {
      const marker = this.#info.markers.find(candidate => candidate.name === frame);
      if (!marker) throw new RangeError(`@tarve/plugin-lottie: no marker ${JSON.stringify(frame)}`);
      frame = marker.start;
    }
    if (!Number.isFinite(frame)) throw new RangeError(`@tarve/plugin-lottie: a frame is a number or a marker name (got ${frame})`);
    return Math.min(this.#info.end - 1, Math.max(this.#info.first, frame));
  }

  #showReducedMotionFrame(): void {
    this.#show(this.#reducedMotionFrame === undefined ? this.#range[0] : this.#resolveFrame(this.#reducedMotionFrame));
  }

  #show(frame: number): void {
    this.#frame = frame;
    this.#dirty = true;
    // Playing goes on from `frame` from now, not from the last callback.
    if (this.#last !== undefined) this.#last = this.#clock.now();
    this.#schedule();
  }

  #advancing(): boolean {
    return this.#wanted && !this.#reducedMotion;
  }

  /** The frame shown: each lasts one frame's time from where playback reaches it, either way. */
  #shown(): number {
    const frame = this.#direction > 0 ? Math.floor(this.#frame) : Math.ceil(this.#frame);
    return Math.min(this.#lastFrame(), Math.max(this.#range[0], frame));
  }

  /** Milliseconds until playback reaches the next frame shown, rounded up to a microsecond. */
  #untilNextFrame(): number {
    // Past a bound of the segment the frame shown is held at that bound, as `#shown` clamps it.
    const frames = this.#direction > 0
      ? Math.floor(Math.max(this.#frame, this.#range[0])) + 1 - this.#frame
      : this.#frame - Math.ceil(Math.min(this.#frame, this.#lastFrame())) + 1;
    return Math.ceil((frames / (this.#info.fps * this.#speed)) * 1_000_000) / 1000;
  }

  #schedule(): void {
    if (this.#disposed || !this.#active) return;
    if (this.#dirty) {
      this.#request(0);
    } else if (this.#advancing()) {
      this.#last ??= this.#clock.now();
      this.#request(this.#untilNextFrame());
    }
  }

  #request(delay: number): void {
    this.#requested = true;
    this.#clock.request(delay, time => this.#tick(time));
  }

  #unschedule(): void {
    if (!this.#requested) return;
    this.#requested = false;
    this.#clock.cancel();
  }

  /** Moves the frame on to now at the rate playback had since the last callback, before it changes. */
  #settle(): void {
    if (this.#last === undefined || !this.#advancing()) return;
    const shown = this.#shown(), now = this.#clock.now(), elapsed = now - this.#last;
    this.#last = now;
    const completed = this.#advance(elapsed);
    // Its callback was late: what it would have drawn is drawn at once.
    if (completed || this.#shown() !== shown) this.invalidate();
    if (completed) this.#hooks.complete?.();
  }

  /** The rate changed: the callback waiting was timed by the old one. */
  #retime(): void {
    if (this.#requested && !this.#dirty && this.#advancing()) this.#request(0);
  }

  #tick(time: number): void {
    this.#requested = false;
    let completed = false;
    if (this.#advancing()) {
      const last = this.#last;
      // First: a loop hook that changes the rate counts the time from here.
      this.#last = time;
      if (last !== undefined) completed = this.#advance(time - last);
    }
    const shown = this.#shown();
    if (this.#dirty || shown !== this.#drawn) {
      this.#dirty = false;
      this.#drawn = shown;
      this.#hooks.draw(shown);
      this.#hooks.frame?.(shown);
    }
    if (completed) this.#hooks.complete?.();
    this.#schedule();
  }

  /** Moves the frame on by `elapsed` ms; true when playback completed. */
  #advance(elapsed: number): boolean {
    const [start, end] = this.#range;
    const length = end - start;
    const frame = this.#frame + (elapsed / 1000) * this.#info.fps * this.#speed * this.#direction;
    // The times playback went past the segment's end (its start when reversed): a pass is
    // `length` frames from where it starts, either way.
    const into = this.#direction > 0 ? frame - start : this.#lastFrame() - frame;
    const passed = Math.max(0, Math.floor(into / length));
    if (passed === 0) {
      this.#frame = frame;
      return false;
    }
    const left = this.#loop === true ? Infinity : this.#loop === false ? 0 : Math.max(0, this.#loop - this.#loops);
    if (passed > left) {
      this.#loops += left;
      if (left > 0) this.#hooks.loop?.(this.#loops);
      this.#wanted = false;
      this.#completed = true;
      this.#last = undefined;
      this.#frame = this.#direction > 0 ? this.#lastFrame() : start;
      return true;
    }
    this.#loops += passed;
    this.#frame = this.#direction > 0 ? frame - passed * length : frame + passed * length;
    this.#hooks.loop?.(this.#loops);
    return false;
  }
}
