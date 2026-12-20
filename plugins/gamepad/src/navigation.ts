// The opt-in focus navigation: a controller's D-pad or left stick moves keyboard focus
// (`app.navigateFocus`), repeating while held, LB and RB go to the previous and next control of
// the Tab order, A activates the focused control and B cancels.
import type { FocusNavigation } from "@tarve/core";
import type { Gamepad, GamepadEvent, GamepadHub } from "./hub";

export interface FocusNavigationOptions {
  /** Only this gamepad's index; default every connected one. */
  gamepad?: number;
  /** How far the left stick tilts before it moves focus, 0 to 1 (default 0.5). */
  stickThreshold?: number;
  /** Before a held direction repeats, ms (default 400). */
  repeatDelay?: number;
  /** Between repeats, ms (default 120). */
  repeatInterval?: number;
  /** The button that activates the focused control (default 0, A); `null` for none. */
  activateButton?: number | null;
  /** The button that cancels as Escape does (default 1, B); `null` for none. */
  cancelButton?: number | null;
  /** The button that moves to the previous control of the Tab order, as Shift+Tab (default 4, LB); `null` for none. */
  previousButton?: number | null;
  /** The button that moves to the next control of the Tab order, as Tab (default 5, RB); `null` for none. */
  nextButton?: number | null;
}

type Direction = Extract<FocusNavigation, "up" | "down" | "left" | "right">;

/** Where a standard controller's D-pad or left stick points, if anywhere. */
export function direction(gamepad: Gamepad, stickThreshold: number): Direction | undefined {
  if (gamepad.mapping !== "standard") return undefined;
  const pressed = (index: number) => gamepad.buttons[index]?.pressed === true;
  if (pressed(12)) return "up";
  if (pressed(13)) return "down";
  if (pressed(14)) return "left";
  if (pressed(15)) return "right";
  const [x = 0, y = 0] = gamepad.axes;
  if (Math.max(Math.abs(x), Math.abs(y)) < stickThreshold) return undefined;
  if (Math.abs(x) > Math.abs(y)) return x < 0 ? "left" : "right";
  return y < 0 ? "up" : "down";
}

function nonNegative(name: string, value: number): number {
  if (!(Number.isFinite(value) && value >= 0)) throw new RangeError(`gamepad focusNavigation: ${name} must be a non-negative number, got ${value}`);
  return value;
}

export function focusNavigation(hub: GamepadHub, navigate: (action: FocusNavigation) => void, options: FocusNavigationOptions = {}): () => void {
  const stickThreshold = options.stickThreshold ?? 0.5;
  if (!(stickThreshold > 0 && stickThreshold <= 1)) throw new RangeError(`gamepad focusNavigation: stickThreshold must be in (0, 1], got ${stickThreshold}`);
  const repeatDelay = nonNegative("repeatDelay", options.repeatDelay ?? 400);
  const repeatInterval = nonNegative("repeatInterval", options.repeatInterval ?? 120);
  const activate = options.activateButton === undefined ? 0 : options.activateButton;
  const cancel = options.cancelButton === undefined ? 1 : options.cancelButton;
  const previous = options.previousButton === undefined ? 4 : options.previousButton;
  const next = options.nextButton === undefined ? 5 : options.nextButton;
  /** The direction each pad holds, when it next repeats, and the hold keeping frames coming. */
  const held = new Map<number, { direction: Direction; next: number }>();
  let release: (() => void) | undefined;
  const repeat = (time: number) => {
    for (const hold of held.values()) {
      if (time < hold.next) continue;
      navigate(hold.direction);
      hold.next = Math.max(time, hold.next + repeatInterval);
    }
  };
  const update = (index: number, pointing: Direction | undefined, time: number) => {
    const current = held.get(index);
    if (pointing === current?.direction) return;
    if (pointing) {
      held.set(index, { direction: pointing, next: time + repeatDelay });
      navigate(pointing);
    } else held.delete(index);
    if (held.size && !release) release = hub.hold(repeat);
    if (!held.size && release) {
      release();
      release = undefined;
    }
  };
  const edge = (event: Extract<GamepadEvent, { type: "input" }>, button: number | null) =>
    button !== null && event.gamepad.buttons[button]?.pressed === true && event.previous.buttons[button]?.pressed !== true;
  const unsubscribe = hub.subscribe(event => {
    if (options.gamepad !== undefined && event.gamepad.index !== options.gamepad) return;
    if (event.type === "disconnected") {
      update(event.gamepad.index, undefined, event.gamepad.timestamp);
      return;
    }
    if (event.type !== "input") return;
    update(event.gamepad.index, direction(event.gamepad, stickThreshold), event.gamepad.timestamp);
    if (edge(event, previous)) navigate("previous");
    if (edge(event, next)) navigate("next");
    if (edge(event, activate)) navigate("activate");
    if (edge(event, cancel)) navigate("cancel");
  });
  // One source of moves: the D-pad of a controller this follows does not also reach the app as
  // arrow keys.
  const giveBackDpadKeys = hub.takeDpadKeys(options.gamepad);
  return () => {
    giveBackDpadKeys();
    unsubscribe();
    release?.();
    release = undefined;
    held.clear();
  };
}
