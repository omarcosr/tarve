import { provideCore } from "./core";
import { evaluateDevtools } from "./evaluate";
import * as kit from "./kit";

/** Names the local socket of a development tool (`@tarve/mcp`) the app connects to (control.ts). */
export const CONTROL_ENV = "TARVE_CONTROL";

export function readControlAddress(env: Record<string, string | undefined> = globalThis.process?.env ?? {}): string | undefined {
  return env[CONTROL_ENV] || undefined;
}

provideCore(kit);
let devtools: typeof import("./entry") | undefined;

/** The inspector and the remote control, loaded and run on first use: an app that uses neither never runs their code. */
export function loadDevtools(): typeof import("./entry") {
  return devtools ??= evaluateDevtools();
}
