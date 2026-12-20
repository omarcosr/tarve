import { expect, test } from "bun:test";
import type { AppHandle } from "@tarve/core";
import type { LottieLibrary } from "./native";
import { installApp, openFor } from "./registry";

/** The C ABI in JavaScript: what the registry asks of a library, recorded. */
function fakeLibrary(calls: string[]): LottieLibrary {
  let next = 0;
  const info = new TextEncoder().encode(JSON.stringify({ first: 0, end: 10, fps: 10, width: 4, height: 4, markers: [], animations: [], animation: null, slots: [], warnings: [] }));
  const symbols = {
    tarve_lottie_abi_version: () => { calls.push("abi"); return 2; },
    tarve_lottie_attach: (address: bigint) => { calls.push(`attach ${address}`); return 0; },
    tarve_lottie_open: () => { calls.push("open"); return ++next; },
    tarve_lottie_error: () => 0,
    tarve_lottie_describe: (_id: number, out: Uint8Array) => { out.set(info.subarray(0, out.length)); return info.length; },
    tarve_lottie_set_slots: () => 0,
    tarve_lottie_render: () => 0,
    tarve_lottie_close: (id: number) => { calls.push(`close ${id}`); },
  };
  return { path: "fake", ffi: "bun", symbols, close() {} } as unknown as LottieLibrary;
}

test("the library loads with the first animation, and the app closing closes the animations it left open", () => {
  const calls: string[] = [];
  const app = {} as AppHandle;
  const closed = installApp(app, () => { calls.push("load"); return fakeLibrary(calls); }, () => 42n);
  // Installed, nothing loads: an app that shows no animation pays nothing.
  expect(calls).toEqual([]);
  const first = openFor(app, new Uint8Array([123]), {});
  const second = openFor(app, new Uint8Array([123]), {});
  expect(calls).toEqual(["load", "abi", "open", "open"]);
  first.close();
  closed();
  expect(calls).toEqual(["load", "abi", "open", "open", "close 1", "close 2"]);
  expect(second.closed).toBe(true);
  expect(() => openFor(app, new Uint8Array([123]), {})).toThrow(/not installed/);
});

test("the first animation shown in a surface attaches the library to the app's Tarve library, once", () => {
  const calls: string[] = [];
  const app = {} as AppHandle;
  const closed = installApp(app, () => fakeLibrary(calls), () => 42n);
  openFor(app, new Uint8Array([123]), {});
  openFor(app, new Uint8Array([123]), {}, true);
  openFor(app, new Uint8Array([123]), {}, true);
  expect(calls).toEqual(["abi", "open", "attach 42", "open", "open"]);
  closed();
});

test("a library of another ABI is refused", () => {
  const calls: string[] = [];
  const app = {} as AppHandle;
  const library = fakeLibrary(calls);
  (library.symbols as { tarve_lottie_abi_version: () => number }).tarve_lottie_abi_version = () => 1;
  const closed = installApp(app, () => library, () => 42n);
  expect(() => openFor(app, new Uint8Array([123]), {})).toThrow(/native ABI 1, expected 2/);
  closed();
});
