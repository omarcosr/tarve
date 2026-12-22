// Runs the plugin in a plugin host without a window or Tarve runtime: the library's notifications
// go to its test emit function (ac_test_emit_address) and `pump` hands them to the plugin, as the
// runtime's pluginEvent would. Shared by the Bun tests and the runtime parity entry.
import { existsSync } from "node:fs";
import { join } from "node:path";
import { openPluginLibrary } from "../../../packages/core/src/plugins/ffi.ts";
import { createPluginHost, type PluginHost } from "../../../packages/core/src/plugins/index.ts";
import { hostPluginTarget, type PluginTarget } from "../../../packages/core/src/plugins/targets.ts";
import { PLUGIN_NAME, createAudioCapture, type AudioCapturePluginOptions } from "../src/index.ts";

const LIBRARIES: Partial<Record<PluginTarget, string>> = {
  "win32-x64": "native/target/release/tarve_plugin_audio_capture.dll",
  "linux-x64": "native/target/release/libtarve_plugin_audio_capture.so",
};

/** The host's build of the library (`bun run build:native` in plugins/audio-capture), or TARVE_AUDIO_CAPTURE_LIBRARY. */
export function hostLibrary(): string {
  const override = process.env.TARVE_AUDIO_CAPTURE_LIBRARY;
  if (override) return override;
  const relative = LIBRARIES[hostPluginTarget()!];
  if (!relative) throw new Error(`No audio capture library for ${hostPluginTarget()}`);
  const path = join(import.meta.dirname, "..", relative);
  if (!existsSync(path)) throw new Error(`${path} is not built: run \`bun run build:native\` in plugins/audio-capture`);
  return path;
}

const TEST_SYMBOLS = {
  ac_test_emit_address: { args: [], returns: "u64" },
  ac_test_take: { args: ["buffer", "u32"], returns: "i32" },
} as const;

export interface FakeHostOptions extends AudioCapturePluginOptions {
  target?: PluginTarget;
  permissions?: { check: string; request: string };
  /** Runs before the app answers a permission check. */
  beforeCheck?(): Promise<void>;
}

export interface FakeHost {
  host: PluginHost;
  plugin: ReturnType<typeof createAudioCapture>;
  /** What the plugin's commands look like through `plugin.client(app)`. */
  client: ReturnType<ReturnType<typeof createAudioCapture>["client"]>;
  /** Errors the host reported (a listener threw, a stream failed with no onError). */
  reports: { event: string; error: Error }[];
  /** Permission requests the plugin sent through the app. */
  asked: string[][];
  /** Delivers every notification the library sent; returns how many. */
  pump(): number;
  close(): Promise<void>;
}

/** The library `tarve build` embedded in this executable, which the plugin opens first. */
function embeddedLibrary(): string | undefined {
  const registry = (globalThis as Record<symbol, Record<string, Partial<Record<string, () => string>>> | undefined>)[Symbol.for("tarve.pluginNatives")];
  return registry?.[PLUGIN_NAME]?.[hostPluginTarget()!]?.();
}

export async function fakeHost(options: FakeHostOptions = {}): Promise<FakeHost> {
  const embedded = embeddedLibrary();
  const library = options.library ?? embedded ?? hostLibrary();
  // The test functions must come from the very file the plugin opens: they share its state.
  const test = openPluginLibrary(embedded ?? (typeof library === "string" ? library : hostLibrary()), TEST_SYMBOLS, "audio capture test");
  const scratch = new Uint8Array(4096);
  const drain = (deliver: (channel: string, data: Uint8Array) => void): number => {
    let count = 0;
    for (;;) {
      const length = test.symbols.ac_test_take(scratch, scratch.length);
      if (length <= 0) return count;
      const event = scratch.slice(0, length);
      const split = event.indexOf(0);
      deliver(new TextDecoder().decode(event.subarray(0, split)), event.subarray(split + 1));
      count++;
    }
  };
  drain(() => {});
  let close!: () => void;
  const closed = new Promise<void>(resolve => { close = resolve; });
  const reports: FakeHost["reports"] = [];
  const asked: string[][] = [];
  const permissions = options.permissions ?? { check: "granted", request: "granted" };
  const states = (names: readonly string[], state: string) => Object.fromEntries(names.map(name => [name, state]));
  const app = {
    ready: Promise.resolve(),
    closed,
    onOpenUrl: () => () => {},
    onOpenFiles: () => () => {},
    checkPermissions: async (names: readonly string[]) => {
      await options.beforeCheck?.();
      return states(names, permissions.check);
    },
    requestPermissions: async (names: readonly string[]) => { asked.push([...names]); return states(names, permissions.request); },
  };
  const plugin = createAudioCapture({ ...options, library });
  const host = createPluginHost([plugin], {
    app: app as never,
    closed,
    target: options.target ?? hostPluginTarget(),
    request: () => Promise.reject(new Error("no runtime")),
    report: (error, event) => reports.push({ event, error: error as Error }),
    emitAddress: () => BigInt(test.symbols.ac_test_emit_address()),
  });
  await host.ready;
  return {
    host,
    plugin,
    client: plugin.client({ invoke: (command: string, ...args: unknown[]) => host.invoke(command, args) } as never),
    reports,
    asked,
    pump: () => drain((channel, data) => host.event(channel, data)),
    async close() {
      close();
      await host.closed;
      drain(() => {});
      test.close();
    },
  };
}
