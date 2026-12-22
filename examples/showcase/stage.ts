import type { AppHandle, VNode } from "@tarve/core";

/** Where the pointer is on the stage, in logical px: the user's, or the effect's own guide while the user is idle. */
export interface StagePointer {
  x: number;
  y: number;
  down: boolean;
  /** True on the one frame the press or the release happened. */
  pressed: boolean;
  released: boolean;
  /** Driven by the effect's `guide`, not by the user. */
  guided: boolean;
}

export interface Frame {
  /** Seconds since the effect was entered. */
  time: number;
  /** Seconds since the last frame, at most 0.05. */
  dt: number;
  width: number;
  height: number;
  /** Size of a design px: 1 at 1280×720, 1.5 at 1920×1080. */
  unit: number;
  /** Device pixels per logical px: what a canvas bitmap is sized by. */
  dpr: number;
  pointer: StagePointer;
}

export interface StageSize { width: number; height: number; unit: number; dpr: number }

export interface Effect {
  id: string;
  title: string;
  caption: string;
  background: string;
  /** Seconds the self-running demo takes to come back to where it started. */
  loop: number;
  /** Fills the stage. Rendered again only by `app.update()` or what it reads from signals. */
  View(size: StageSize): VNode;
  /** The demo's pointer at `time`, in design px of a 1280×720 stage centred in the window. */
  guide(time: number): { x: number; y: number; down?: boolean };
  /** False when the effect draws its own figure at the pointer: the guide's ring then stays hidden. */
  ring?: boolean;
  /** Resets the effect, just before its view mounts. */
  enter?(app: AppHandle): void;
  /** Once per displayed frame while it is on stage. */
  frame?(frame: Frame, app: AppHandle): void;
}
