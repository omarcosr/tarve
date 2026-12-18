import type { GlobalHotkeyErrorCode, NativeCommand, NativeEvent } from "../protocol";
import { normalizeHotkey, type HotkeyHandler } from "../hotkeys";

export type { GlobalHotkeyErrorCode } from "../protocol";

export interface GlobalHotkeyOptions {
  /** What the hotkey does: a Wayland desktop shows it in the dialog where the user confirms its keys. Default: the accelerator. */
  description?: string;
}

export interface GlobalHotkeyResult {
  /** The accelerator in its canonical form (`normalizeHotkey`), as `unregisterGlobalHotkey` takes it. */
  accelerator: string;
  /** False where there are no system-wide hotkeys: macOS, Android, a session without a display, a Wayland desktop whose portal has no GlobalShortcuts. */
  supported: boolean;
  /** The hotkey holds its keys: its handler runs on each press, whichever app has focus. */
  registered: boolean;
  /** Why it is not registered (`conflict`: another app holds the keys, or this app registered it already). */
  code?: GlobalHotkeyErrorCode;
  error?: string;
  /** Wayland: the keys the desktop bound it to, as the desktop names them (the user may have picked others). */
  trigger?: string;
}

type GlobalHotkeyCommand = Extract<NativeCommand, { type: "globalHotkey" }>;
type GlobalHotkeyAnswer = Extract<NativeEvent, { type: "globalHotkey" }>;

export interface GlobalHotkeysHost {
  /** Sends a `globalHotkey` command and resolves with its answer. */
  request(command: GlobalHotkeyCommand): Promise<NativeEvent>;
  /** Runs a press's handler, reporting what it throws: whether it returned. */
  run(accelerator: string, handler: HotkeyHandler): boolean;
}

export interface GlobalHotkeys {
  register(accelerator: string, handler: HotkeyHandler, options?: GlobalHotkeyOptions): Promise<GlobalHotkeyResult>;
  unregister(accelerator: string): Promise<void>;
  unregisterAll(): Promise<void>;
  /** Runs the handler of the hotkey pressed: whether one ran. */
  press(event: Extract<NativeEvent, { type: "globalHotkeyPress" }>): boolean;
}

/**
 * The app's system-wide hotkeys (src/global_hotkeys.rs natively): one handler per accelerator, kept
 * once native answers that the hotkey holds its keys. Native runs the commands in order, so a register
 * followed by an unregister of the same accelerator, before the first answer, ends unregistered: the
 * handler is not kept.
 */
export function createGlobalHotkeys(host: GlobalHotkeysHost): GlobalHotkeys {
  const handlers = new Map<string, HotkeyHandler>();
  /** Bumped by each unregister of an accelerator and by unregisterAll: a register answered after one keeps no handler. */
  const unregistered = new Map<string, number>();
  let unregisteredAll = 0;
  const epoch = (accelerator: string) => `${unregisteredAll}:${unregistered.get(accelerator) ?? 0}`;

  async function request(command: Omit<GlobalHotkeyCommand, "type" | "requestId">): Promise<GlobalHotkeyAnswer> {
    const event = await host.request({ type: "globalHotkey", requestId: crypto.randomUUID(), ...command });
    if (event.type !== "globalHotkey") throw new Error("Unexpected native globalHotkey response");
    return event;
  }

  async function unregisterAnswer(command: Omit<GlobalHotkeyCommand, "type" | "requestId">): Promise<void> {
    const answer = await request(command);
    // Where there are none, there is nothing to unregister.
    if (answer.supported && answer.error) throw new Error(`${command.action}: ${answer.error}`);
  }

  return {
    async register(accelerator, handler, options = {}) {
      const name = normalizeHotkey(accelerator);
      if (typeof handler !== "function") throw new TypeError("registerGlobalHotkey needs a handler function");
      if (options.description !== undefined && typeof options.description !== "string") throw new TypeError("registerGlobalHotkey description must be a string");
      const at = epoch(name);
      // An empty description is none: native names the hotkey by its accelerator.
      const answer = await request({ action: "register", accelerator: name, ...(options.description ? { description: options.description } : {}) });
      if (answer.registered && epoch(name) === at) handlers.set(name, handler);
      return {
        accelerator: name,
        supported: answer.supported,
        registered: answer.registered,
        ...(answer.code !== undefined ? { code: answer.code } : {}),
        ...(answer.error !== undefined ? { error: answer.error } : {}),
        ...(answer.trigger !== undefined ? { trigger: answer.trigger } : {}),
      };
    },
    async unregister(accelerator) {
      const name = normalizeHotkey(accelerator);
      handlers.delete(name);
      unregistered.set(name, (unregistered.get(name) ?? 0) + 1);
      await unregisterAnswer({ action: "unregister", accelerator: name });
    },
    async unregisterAll() {
      handlers.clear();
      unregisteredAll++;
      await unregisterAnswer({ action: "unregisterAll" });
    },
    press(event) {
      const handler = handlers.get(event.accelerator);
      return handler !== undefined && host.run(event.accelerator, handler);
    },
  };
}
