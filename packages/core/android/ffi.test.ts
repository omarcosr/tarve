import { expect, test } from "bun:test";
import { androidFfi } from "./ffi";
import { SYMBOLS } from "../src/threadsafe";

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
