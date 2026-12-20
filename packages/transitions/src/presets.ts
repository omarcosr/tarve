import type { MotionTransition, MotionValues, Transform } from "@tarve/core";

/** Which way a change goes: deeper (a push, a next step) or back. */
export type TransitionDirection = "forward" | "backward";
/** The axis a slide moves along: the inline one (mirrored right to left) or the block one. */
export type TransitionAxis = "horizontal" | "vertical";

/** Values an entering child starts from and a leaving one goes to: `opacity`, `transform` and the `top`/`right`/`bottom`/`left` offsets. */
export interface TransitionSide {
  enter: MotionValues;
  exit: MotionValues;
}

/** Going forward, and back (default: forward reversed, entering from where forward leaves to). */
export interface CustomTransition {
  forward: TransitionSide;
  backward?: TransitionSide;
}

/**
 * `crossfade`: one fades out as the other fades in. `slide`: the new child pushes the old one
 * out along the axis, from the end going forward and from the start going back.
 * `scale`: the new child grows in from 92% as the old one fades out growing (backward: the
 * reverse). `none`: the new child replaces the old one at once.
 */
export type TransitionType = "crossfade" | "slide" | "scale" | "none" | CustomTransition;

/** A 300 ms spring without bounce: an interrupted change turns around at the speed it moves. */
export const DEFAULT_TIMING: MotionTransition = { duration: 300, easing: { type: "spring", bounce: 0 } };

const PRESETS = {
  crossfade: { enter: { opacity: 0 }, exit: { opacity: 0 } },
  slide: { enter: { transform: { xPercent: 100 } }, exit: { transform: { xPercent: -100 } } },
  slideVertical: { enter: { transform: { yPercent: 100 } }, exit: { transform: { yPercent: -100 } } },
  scale: { enter: { opacity: 0, transform: { scale: 0.92 } }, exit: { opacity: 0, transform: { scale: 1.08 } } },
} as const satisfies Record<string, TransitionSide>;

const NONE: TransitionSide = { enter: {}, exit: {} };
const OFFSETS = ["top", "right", "bottom", "left"] as const;

/** The horizontal mirror image: what moves right moves left. */
function mirror(values: MotionValues): MotionValues {
  const out: MotionValues = { ...values };
  if (values.left !== undefined) out.left = -values.left;
  if (values.right !== undefined) out.right = -values.right;
  if (values.transform !== undefined && typeof values.transform === "object") {
    const transform: Transform = { ...values.transform };
    if (transform.x !== undefined) transform.x = -transform.x;
    if (transform.xPercent !== undefined) transform.xPercent = -transform.xPercent;
    out.transform = transform;
  }
  return out;
}

export interface SideOptions {
  axis?: TransitionAxis;
  /** Right to left: horizontal motion is mirrored (forward comes from the left). */
  rtl?: boolean;
}

/** The enter and exit values of `type` going `direction`; under `rtl` its horizontal motion is mirrored (object transforms and offsets). */
export function transitionSide(type: TransitionType, direction: TransitionDirection, options: SideOptions = {}): TransitionSide {
  if (type === "none") return NONE;
  const forward = typeof type === "object"
    ? type.forward
    : type === "slide" && options.axis === "vertical" ? PRESETS.slideVertical : PRESETS[type];
  const side = direction === "forward"
    ? forward
    : typeof type === "object" && type.backward ? type.backward : { enter: forward.exit, exit: forward.enter };
  return options.rtl ? { enter: mirror(side.enter), exit: mirror(side.exit) } : side;
}

/** What a shown child rests at for the properties `side` moves (a transform left unset rests at none). */
export function restOf(side: TransitionSide): MotionValues {
  const rest: MotionValues = {};
  for (const values of [side.enter, side.exit]) {
    if (values.opacity !== undefined) rest.opacity = 1;
    for (const offset of OFFSETS) if (values[offset] !== undefined) rest[offset] = 0;
  }
  return rest;
}

function identity(transform: Transform | string): boolean {
  if (typeof transform === "string") return transform.trim() === "" || transform.trim() === "none";
  return Object.entries(transform).every(([key, value]) =>
    key === "originX" || key === "originY" || value === (key === "scale" || key === "scaleX" || key === "scaleY" ? 1 : 0));
}

/** The properties a child leaving to `exit` from `rest` moves, whose ends it waits for. */
export function movedBy(exit: MotionValues, rest: MotionValues): Set<string> {
  const moved = new Set<string>();
  if (exit.opacity !== undefined && exit.opacity !== (rest.opacity ?? 1)) moved.add("opacity");
  for (const offset of OFFSETS) if (exit[offset] !== undefined && exit[offset] !== (rest[offset] ?? 0)) moved.add(offset);
  if (exit.transform !== undefined && !identity(exit.transform)) moved.add("transform");
  return moved;
}

/** A timing that moves at all: a zero (or negative) duration applies at once; a physical spring always runs. */
export function moves(timing: MotionTransition): boolean {
  const easing = timing.easing;
  if (typeof easing !== "object") return timing.duration === undefined || timing.duration > 0;
  if (easing.stiffness !== undefined || easing.damping !== undefined || easing.mass !== undefined) return true;
  const duration = easing.duration ?? timing.duration;
  return duration === undefined || duration > 0;
}
