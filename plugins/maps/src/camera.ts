// The map's view (centre and fractional zoom) and how it moves: drags, flings, zoom around a
// point, eased moves. Frames come from a FrameClock (the app's requestAnimationFrame), so tests
// drive every animation with their own times.
import { MAX_LATITUDE, WORLD_SIZE, project, unproject, type LatLng, type Point } from "./projection";

export interface FrameClock {
  request(callback: (time: number) => void): number;
  cancel(handle: number): void;
}

export interface View {
  center: LatLng;
  zoom: number;
}

export interface CameraOptions {
  minZoom: number;
  maxZoom: number;
  clock: FrameClock;
  /** The system asks for no animation: moves land at once and drags do not fling. */
  reducedMotion(): boolean;
  /** The view changed; `moving` while a gesture or an animation goes on. */
  onChange(moving: boolean): void;
}

/** How long a fling glides (its speed falls by e every this many ms), and the speeds it keeps to. */
const FLING_TAU = 325;
const FLING_MIN_SPEED = 20;
const FLING_MAX_SPEED = 4000;
/** A release later than this after the last move is a stop, not a throw. */
const FLING_STALE_MS = 60;
/** Moves within this window before the release give the throw's speed. */
const VELOCITY_WINDOW_MS = 100;
/** A wheel or key zoom closes on its target by e every this many ms. */
const ZOOM_TAU = 70;
const ZOOM_EPSILON = 1e-3;

type Motion =
  | { kind: "fling"; start: number | undefined; vx: number; vy: number; origin: Point }
  | { kind: "zoom"; last: number | undefined; target: number; anchor: Point }
  | { kind: "tween"; start: number | undefined; duration: number; from: View; to: View; anchor?: Point; world?: Point };

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

function easeInOut(t: number): number {
  return t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2;
}

export class Camera {
  /** The centre in world px at zoom 0 (x may leave 0..256: the world repeats east and west). */
  private cx: number;
  private cy: number;
  zoom: number;
  width = 0;
  height = 0;
  minZoom: number;
  maxZoom: number;
  private motion: Motion | undefined;
  private frame: number | undefined;
  private drag: { x: number; y: number; samples: { t: number; x: number; y: number }[] } | undefined;
  private pinch: { zoom: number; x: number; y: number } | undefined;
  private readonly options: CameraOptions;

  constructor(view: View, options: CameraOptions) {
    this.options = options;
    this.minZoom = options.minZoom;
    this.maxZoom = options.maxZoom;
    const point = project(view.center, 0);
    this.cx = point.x;
    this.cy = point.y;
    this.zoom = clamp(view.zoom, this.minZoom, this.maxZoom);
    this.clampCenter();
  }

  get center(): LatLng {
    const { lat, lng } = unproject({ x: this.cx, y: this.cy }, 0);
    return { lat, lng };
  }

  /** The centre in world px at `zoom`. */
  centerAt(zoom: number): Point {
    const scale = 2 ** zoom;
    return { x: this.cx * scale, y: this.cy * scale };
  }

  get view(): View {
    return { center: this.center, zoom: this.zoom };
  }

  get moving(): boolean {
    return this.motion !== undefined || this.drag !== undefined || this.pinch !== undefined;
  }

  get dragging(): boolean {
    return this.drag !== undefined;
  }

  /** Screen point (px from the view's top-left) of a position. */
  toScreen(position: LatLng): Point {
    const world = project(position, this.zoom);
    const center = this.centerAt(this.zoom);
    return { x: world.x - center.x + this.width / 2, y: world.y - center.y + this.height / 2 };
  }

  /** The position under a screen point. */
  toLatLng(point: Point): LatLng {
    const center = this.centerAt(this.zoom);
    return unproject({ x: center.x + point.x - this.width / 2, y: center.y + point.y - this.height / 2 }, this.zoom);
  }

  resize(width: number, height: number): void {
    if (width === this.width && height === this.height) return;
    this.width = width;
    this.height = height;
    this.clampCenter();
    this.options.onChange(this.moving);
  }

  /** Jumps to `view`, stopping any motion. */
  setView(view: Partial<View>): void {
    this.stop();
    this.place(view);
    this.options.onChange(false);
  }

  private place(view: Partial<View>): void {
    if (view.center) {
      const point = project(view.center, 0);
      this.cx = point.x;
      this.cy = point.y;
    }
    if (view.zoom !== undefined) this.zoom = clamp(view.zoom, this.minZoom, this.maxZoom);
    this.clampCenter();
  }

  /** Moves the content by `dx`, `dy` screen px (the map follows a finger). */
  panBy(dx: number, dy: number): void {
    const scale = 2 ** this.zoom;
    this.cx -= dx / scale;
    this.cy -= dy / scale;
    this.clampCenter();
  }

  /** Sets the zoom, keeping the position under screen point `anchor` where it is. */
  zoomAround(zoom: number, anchor: Point): void {
    const next = clamp(zoom, this.minZoom, this.maxZoom);
    const before = 2 ** this.zoom;
    const after = 2 ** next;
    const offsetX = anchor.x - this.width / 2;
    const offsetY = anchor.y - this.height / 2;
    // The anchor's world point (zoom 0) stays under it.
    const ax = this.cx + offsetX / before;
    const ay = this.cy + offsetY / before;
    this.cx = ax - offsetX / after;
    this.cy = ay - offsetY / after;
    this.zoom = next;
    this.clampCenter();
  }

  /** Vertically the world's edge never comes inside the view (unless the view is taller than the world). */
  private clampCenter(): void {
    const scale = 2 ** this.zoom;
    const half = this.height / 2 / scale;
    const top = project({ lat: MAX_LATITUDE, lng: 0 }, 0).y;
    const bottom = WORLD_SIZE - top;
    this.cy = half * 2 >= bottom - top ? WORLD_SIZE / 2 : clamp(this.cy, top + half, bottom - half);
    // Far from the first world, x comes back to it (whole worlds east or west: nothing moves).
    if (Math.abs(this.cx) > WORLD_SIZE * 64) this.cx = ((this.cx % WORLD_SIZE) + WORLD_SIZE) % WORLD_SIZE;
  }

  // Drags ------------------------------------------------------------------------------------

  beginDrag(x: number, y: number, time: number): void {
    this.stop();
    this.drag = { x, y, samples: [{ t: time, x, y }] };
    this.options.onChange(true);
  }

  moveDrag(x: number, y: number, time: number): void {
    const drag = this.drag;
    if (!drag) return;
    this.panBy(x - drag.x, y - drag.y);
    drag.x = x;
    drag.y = y;
    drag.samples.push({ t: time, x, y });
    while (drag.samples.length > 2 && time - drag.samples[0]!.t > VELOCITY_WINDOW_MS) drag.samples.shift();
    this.options.onChange(true);
  }

  /** Ends the drag; a throw glides on (a fling) unless the system asks for no motion. */
  endDrag(time: number): void {
    const drag = this.drag;
    if (!drag) return;
    this.drag = undefined;
    const first = drag.samples[0]!;
    const last = drag.samples[drag.samples.length - 1]!;
    const span = last.t - first.t;
    let vx = span > 0 ? ((last.x - first.x) / span) * 1000 : 0;
    let vy = span > 0 ? ((last.y - first.y) / span) * 1000 : 0;
    const speed = Math.hypot(vx, vy);
    if (speed > FLING_MAX_SPEED) {
      vx *= FLING_MAX_SPEED / speed;
      vy *= FLING_MAX_SPEED / speed;
    }
    if (this.options.reducedMotion() || time - last.t > FLING_STALE_MS || speed < FLING_MIN_SPEED * 5) {
      this.options.onChange(false);
      return;
    }
    this.start({ kind: "fling", start: undefined, vx, vy, origin: { x: this.cx, y: this.cy } });
  }

  cancelDrag(): void {
    if (!this.drag) return;
    this.drag = undefined;
    this.options.onChange(false);
  }

  /** Two fingers came down with their midpoint at `x`, `y`: a drag in progress ends. */
  beginPinch(x: number, y: number): void {
    this.stop();
    this.drag = undefined;
    this.pinch = { zoom: this.zoom, x, y };
    this.options.onChange(true);
  }

  /** `scale` since the pinch began: the zoom follows it around the midpoint, which carries the map. */
  movePinch(scale: number, x: number, y: number): void {
    const pinch = this.pinch;
    if (!pinch || !(scale > 0)) return;
    this.panBy(x - pinch.x, y - pinch.y);
    pinch.x = x;
    pinch.y = y;
    this.zoomAround(pinch.zoom + Math.log2(scale), { x, y });
    this.options.onChange(true);
  }

  endPinch(): void {
    if (!this.pinch) return;
    this.pinch = undefined;
    this.options.onChange(false);
  }

  // Zoom -------------------------------------------------------------------------------------

  /**
   * Zooms by `delta` levels around `anchor` (the wheel, a trackpad, the +/- keys): the zoom
   * closes on its target over a few frames, and further steps add to the target.
   */
  zoomBy(delta: number, anchor: Point): void {
    const base = this.motion?.kind === "zoom" ? this.motion.target : this.zoom;
    const target = clamp(base + delta, this.minZoom, this.maxZoom);
    if (this.options.reducedMotion()) {
      this.stop();
      this.zoomAround(target, anchor);
      this.options.onChange(false);
      return;
    }
    if (this.motion?.kind === "zoom") {
      this.motion.target = target;
      this.motion.anchor = anchor;
      return;
    }
    this.start({ kind: "zoom", last: undefined, target, anchor });
  }

  /** Eases to `view` over `duration` ms (at once under reduced motion). */
  flyTo(view: Partial<View>, duration = 400): void {
    const to: View = { center: view.center ?? this.center, zoom: clamp(view.zoom ?? this.zoom, this.minZoom, this.maxZoom) };
    if (this.options.reducedMotion() || duration <= 0) {
      this.setView(to);
      return;
    }
    this.start({ kind: "tween", start: undefined, duration, from: this.view, to });
  }

  /** Eases the zoom to `zoom` keeping the position under `anchor` in place (the zoom buttons, a double click). */
  zoomTo(zoom: number, anchor: Point, duration = 250): void {
    const target = clamp(zoom, this.minZoom, this.maxZoom);
    if (this.options.reducedMotion() || duration <= 0) {
      this.stop();
      this.zoomAround(target, anchor);
      this.options.onChange(false);
      return;
    }
    const scale = 2 ** this.zoom;
    const world = { x: this.cx + (anchor.x - this.width / 2) / scale, y: this.cy + (anchor.y - this.height / 2) / scale };
    this.start({ kind: "tween", start: undefined, duration, from: this.view, to: { center: this.center, zoom: target }, anchor, world });
  }

  /** Eases the content by `dx`, `dy` screen px (the arrow keys). */
  panByAnimated(dx: number, dy: number, duration = 180): void {
    const scale = 2 ** this.zoom;
    const target = unproject({ x: this.cx - dx / scale, y: this.cy - dy / scale }, 0);
    this.flyTo({ center: target }, duration);
  }

  stop(): void {
    if (this.frame !== undefined) this.options.clock.cancel(this.frame);
    this.frame = undefined;
    const was = this.motion;
    this.motion = undefined;
    if (was) this.options.onChange(this.drag !== undefined);
  }

  private start(motion: Motion): void {
    if (this.frame !== undefined) this.options.clock.cancel(this.frame);
    this.motion = motion;
    this.frame = this.options.clock.request(time => this.step(time));
    this.options.onChange(true);
  }

  private step(time: number): void {
    this.frame = undefined;
    const motion = this.motion;
    if (!motion) return;
    let done = false;
    switch (motion.kind) {
      case "fling": {
        motion.start ??= time;
        const t = time - motion.start;
        const travelled = FLING_TAU * (1 - Math.exp(-t / FLING_TAU)) / 1000;
        const scale = 2 ** this.zoom;
        this.cx = motion.origin.x - (motion.vx * travelled) / scale;
        this.cy = motion.origin.y - (motion.vy * travelled) / scale;
        this.clampCenter();
        done = Math.hypot(motion.vx, motion.vy) * Math.exp(-t / FLING_TAU) < FLING_MIN_SPEED;
        break;
      }
      case "zoom": {
        const dt = motion.last === undefined ? 1000 / 60 : time - motion.last;
        motion.last = time;
        const next = motion.target + (this.zoom - motion.target) * Math.exp(-dt / ZOOM_TAU);
        done = Math.abs(next - motion.target) < ZOOM_EPSILON;
        this.zoomAround(done ? motion.target : next, motion.anchor);
        break;
      }
      case "tween": {
        motion.start ??= time;
        const t = Math.min(1, (time - motion.start) / motion.duration);
        const e = easeInOut(t);
        const zoom = motion.from.zoom + (motion.to.zoom - motion.from.zoom) * e;
        if (motion.anchor && motion.world) {
          const scale = 2 ** zoom;
          this.zoom = clamp(zoom, this.minZoom, this.maxZoom);
          this.cx = motion.world.x - (motion.anchor.x - this.width / 2) / scale;
          this.cy = motion.world.y - (motion.anchor.y - this.height / 2) / scale;
          this.clampCenter();
        } else {
          const a = project(motion.from.center, 0);
          const b = project(motion.to.center, 0);
          this.place({ zoom, center: unproject({ x: a.x + (b.x - a.x) * e, y: a.y + (b.y - a.y) * e }, 0) });
        }
        done = t >= 1;
        break;
      }
    }
    if (done) {
      this.motion = undefined;
      this.options.onChange(this.drag !== undefined);
      return;
    }
    this.options.onChange(true);
    this.frame = this.options.clock.request(next => this.step(next));
  }
}
