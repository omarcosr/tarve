import type { AppHandle, TextFieldHandle } from "./app/types";

const ACTIVE_APP_KEY = Symbol.for("tarve.activeApp");

/**
 * `app.textField(id)` of the app rendering or handling an event now, as `document.getElementById`
 * reaches an element of its page: a component's handler can select or edit its own field.
 */
export function textField(id: string): TextFieldHandle {
  const app = (globalThis as Record<symbol, AppHandle | undefined>)[ACTIVE_APP_KEY];
  if (!app) throw new Error("No Tarve app is running: create one with createApp before calling textField");
  return app.textField(id);
}
