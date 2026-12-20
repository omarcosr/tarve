// @tarve/plugin-gamepad: game controllers for Tarve apps.
//
//   import gamepad from "@tarve/plugin-gamepad";
//   const app = createApp(View, { plugins: [gamepad] });
//   const pads = gamepad.client(app);
//   const stop = await pads.subscribe(event => { if (event.type === "input") … });
//   await pads.rumble(0, { strongMagnitude: 1, duration: 300 });
//   const stopNavigation = await pads.focusNavigation(); // D-pad moves focus, LB/RB Tab, A activates
//
// Nothing loads or runs until the first `subscribe` (or `focusNavigation`): then the native
// library (./native) starts the platform's notifications and the app polls the controllers on
// its animation frames, only after a notification said something changed (every frame where the
// platform tells of no input change: Windows). The last unsubscribe stops all of it.
import { resolve } from "node:path";
import { definePlugin, PluginFfiUnsupportedError, type PluginContext } from "@tarve/core";
import { GamepadHub, type GamepadBackend, type GamepadEvent, type GamepadOptions, type NativeGamepads, type RumbleEffect, type RumbleResult, type Gamepad } from "./hub";
import { focusNavigation, type FocusNavigationOptions } from "./navigation";

export { STANDARD_AXES, STANDARD_BUTTONS, applyDeadzone, parseRecord, GamepadHub } from "./hub";
export type { Gamepad, GamepadBackend, GamepadButton, GamepadEvent, GamepadOptions, NativeGamepads, FrameClock, RumbleEffect, RumbleResult, StandardButton } from "./hub";
export { direction, focusNavigation } from "./navigation";
export type { FocusNavigationOptions } from "./navigation";

/** C ABI of native/src/lib.rs. */
export const GAMEPAD_SYMBOLS = {
  gamepad_abi_version: { args: [], returns: "u32" },
  gamepad_watch: { args: ["ptr"], returns: "u32" },
  gamepad_unwatch: { args: [] },
  gamepad_poll: { args: ["buffer", "u32"], returns: "u32" },
  gamepad_name: { args: ["u32", "buffer", "u32"], returns: "i32" },
  gamepad_rumble: { args: ["u32", "f32", "f32", "f32", "f32", "u32"], returns: "i32" },
  gamepad_last_error: { args: ["buffer", "u32"], returns: "i32" },
  gamepad_take_dpad_keys: { args: ["u32", "u32"] },
} as const;

export const GAMEPAD_ABI_VERSION = 1;

export interface GamepadStatus {
  /** A native library for this platform exists: macOS, which Tarve does not publish for, has none. */
  readonly supported: boolean;
  /** What reads the controllers while subscribed; null before the first subscription. */
  readonly backend: GamepadBackend | null;
  readonly error?: string;
}

/** This platform has no controller support (macOS): `subscribe` and `focusNavigation` reject with it. */
export class GamepadUnsupportedError extends Error {
  override readonly name = "GamepadUnsupportedError";
}

const decoder = new TextDecoder();

function text(read: (out: Uint8Array, capacity: number) => number): string {
  let out = new Uint8Array(256);
  let length = read(out, out.length);
  if (length > out.length) {
    out = new Uint8Array(length);
    length = read(out, out.length);
  }
  return length > 0 ? decoder.decode(out.subarray(0, length)) : "";
}

/** The library, opened on first use with the runtime's FFI. */
function nativeGamepads(ctx: PluginContext): NativeGamepads {
  const library = ctx.loadLibrary(GAMEPAD_SYMBOLS);
  const symbols = library.symbols;
  const abi = symbols.gamepad_abi_version();
  if (abi !== GAMEPAD_ABI_VERSION) throw new Error(`@tarve/plugin-gamepad: native ABI ${abi}, expected ${GAMEPAD_ABI_VERSION}`);
  return {
    watch() {
      const backend = symbols.gamepad_watch(ctx.emitAddress());
      if (!backend) throw new Error(`Game controllers: ${text((out, capacity) => symbols.gamepad_last_error(out, capacity)) || "no backend"}`);
      return backend;
    },
    unwatch: () => symbols.gamepad_unwatch(),
    poll: out => symbols.gamepad_poll(out, out.length),
    name: id => text((out, capacity) => Math.max(0, symbols.gamepad_name(id, out, capacity))),
    rumble: (id, strong, weak, left, right, duration) => symbols.gamepad_rumble(id, strong, weak, left, right, duration),
    takeDpadKeys: (id, take) => symbols.gamepad_take_dpad_keys(id, take ? 1 : 0),
  };
}

const gamepad = definePlugin({
  name: "@tarve/plugin-gamepad",
  version: "0.16.0",
  namespace: "gamepad",
  tarvePluginApi: 1,
  root: resolve(import.meta.dirname, ".."),
  setup(ctx) {
    const unsupported = (): string | undefined => {
      if (ctx.target?.startsWith("darwin")) return "Game controllers are not supported on macOS (@tarve/plugin-gamepad ships Windows, Linux and Android libraries)";
      try {
        ctx.resolveLibrary();
        return undefined;
      } catch (error) {
        if (error instanceof PluginFfiUnsupportedError) return error.message;
        throw error;
      }
    };
    let native: NativeGamepads | undefined;
    const open = (): NativeGamepads => {
      if (native) return native;
      const reason = unsupported();
      if (reason) throw new GamepadUnsupportedError(reason);
      return native = nativeGamepads(ctx);
    };
    const hub = new GamepadHub(
      open,
      { request: callback => ctx.app.requestAnimationFrame(callback), cancel: handle => ctx.app.cancelAnimationFrame(handle) },
      listener => ctx.events("gamepad.wake").on(listener),
      // As a browser reports a throwing event listener: the app's onError hears it, the other
      // listeners still run.
      error => queueMicrotask(() => { throw error; }),
    );
    ctx.onClosed(() => {
      // The library closes after this: stop its threads and notifications first.
      if (native) native.unwatch();
    });
    return {
      /**
       * Starts reading controllers (the first subscriber starts the native side) and calls
       * `listener` with `connected` (also for those already connected), `disconnected` and
       * `input` events, at most once per animation frame. Returns the unsubscribe.
       */
      subscribe: (listener: (event: GamepadEvent) => void, options?: GamepadOptions): (() => void) => hub.subscribe(listener, options),
      /** The connected controllers while something subscribes; empty otherwise. */
      getGamepads: (options?: GamepadOptions): Gamepad[] => hub.gamepads(options),
      /** Runs the motors of the controller at `index` (W3C `dual-rumble` and `trigger-rumble` magnitudes). */
      rumble: (index: number, effect?: RumbleEffect): RumbleResult => hub.rumble(index, effect),
      /** Opt-in: the D-pad or left stick moves keyboard focus, LB/RB go along the Tab order, A activates, B cancels. Returns the stop. */
      focusNavigation: (options?: FocusNavigationOptions): (() => void) => focusNavigation(hub, action => ctx.app.navigateFocus(action), options),
      status: (): GamepadStatus => {
        const error = unsupported();
        return error ? { supported: false, backend: null, error } : { supported: true, backend: hub.backend };
      },
    };
  },
});

export default gamepad;
