import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { androidFfi } from "./ffi";
import { ownSymbols, SYMBOLS } from "../src/threadsafe";

/** native/src/foreign_call.rs's register limits for one architecture: what the host FFI can call. */
function registers(arch: "x86_64" | "aarch64"): { integers: number; floats: number } {
  const source = readFileSync(join(import.meta.dirname, "../../../native/src/foreign_call.rs"), "utf8");
  const integers = source.match(new RegExp(`#\\[cfg\\(target_arch = "${arch}"\\)\\]\\s*pub\\(crate\\) const INTEGER_REGISTERS: usize = (\\d+);`));
  const floats = source.match(/pub\(crate\) const FLOAT_REGISTERS: usize = (\d+);/);
  return { integers: Number(integers![1]), floats: Number(floats![1]) };
}

test("every export the Android shim forwards to the host FFI fits its registers on x86-64 and arm64", () => {
  const forwarded: Record<string, { args: readonly string[] }> = {};
  const host = {
    dlopen(_: string, definitions: Record<string, unknown>) {
      Object.assign(forwarded, definitions);
      return { symbols: {}, close() {} };
    },
  };
  const own = { tarve_ffi_check: () => 0 };
  androidFfi(host, "libtarve_native.so", own).dlopen("libtarve_native.so", ownSymbols("android"));
  expect(Object.keys(forwarded).length).toBeGreaterThan(0);
  for (const arch of ["x86_64", "aarch64"] as const) {
    const limit = registers(arch);
    expect(limit.integers).toBe(arch === "x86_64" ? 6 : 8);
    for (const [name, definition] of Object.entries(forwarded)) {
      const floats = definition.args.filter(kind => kind === "f32" || kind === "f64").length;
      expect({ name, arch, fits: definition.args.length - floats <= limit.integers && floats <= limit.floats })
        .toEqual({ name, arch, fits: true });
    }
  }
  // Windows still binds messageWindow's entry points.
  expect(Object.keys(ownSymbols("win32"))).toEqual(Object.keys(SYMBOLS));
});

test("Tarve's own library binds the exports the bridge shim lacks from the loaded runtime", () => {
  const opened: [string, string[]][] = [];
  const host = {
    dlopen(path: string, definitions: Record<string, unknown>) {
      opened.push([path, Object.keys(definitions)]);
      return { symbols: Object.fromEntries(Object.keys(definitions).map(name => [name, () => `host ${name}`])), close() {} };
    },
  };
  const ffi = androidFfi(host, "libtarve_native.so", { tarve_ffi_check: () => "own check" });
  // threadsafe.ts opens the runtime with every threadsafe and async-call entry point.
  const library = ffi.dlopen("/data/app/lib/arm64/libtarve_native.so", SYMBOLS);
  expect(opened).toEqual([["libtarve_native.so", Object.keys(SYMBOLS).filter(name => name !== "tarve_ffi_check")]]);
  expect(library.symbols.tarve_ffi_check!()).toBe("own check");
  for (const name of ["tarve_ffi_call_async", "tarve_ffi_queue_open", "tarve_ffi_queue_symbol", "tarve_ffi_queue_close", "tarve_threadsafe_poll"]) {
    expect(library.symbols[name]?.()).toBe(`host ${name}`);
  }
  // Only the shim's own symbols: no second open.
  expect(ffi.dlopen("libtarve_native.so", { tarve_ffi_check: { args: ["buffer"], returns: "i32" } }).symbols.tarve_ffi_check!()).toBe("own check");
  expect(opened).toHaveLength(1);
  // A plugin's library goes to the host as declared.
  ffi.dlopen("libplugin.so", { f: {} });
  expect(opened.at(-1)).toEqual(["libplugin.so", ["f"]]);
});
