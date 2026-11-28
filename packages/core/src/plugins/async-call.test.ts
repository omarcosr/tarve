import { describe, expect, test } from "bun:test";
import { openPluginLibrary, type PluginLibrary } from "./ffi";
import { asyncCallbackOpen, asyncQueue } from "./async-call";
import { nativePath } from "../bridge/runtime";
import { threadsafeNative } from "../threadsafe";

// Async symbols call through tarve_native, as pointerFunction does (see pointer.test.ts).
const hasNative = (() => { try { nativePath(); return true; } catch { return false; } })();
const windows = process.platform === "win32";
const crt = windows ? "ucrtbase.dll" : process.platform === "darwin" ? "libSystem.B.dylib" : "libc.so.6";
const text = (value: string) => new TextEncoder().encode(`${value}\0`);
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

describe.skipIf(!hasNative)("async plugin symbols", () => {
  test("run off the JavaScript thread, which keeps running, and resolve with typed results", async () => {
    // Sleep(ms) on Windows, usleep(µs) elsewhere: both take a u32.
    const lib = openPluginLibrary(windows ? "kernel32.dll" : crt, { [windows ? "Sleep" : "usleep"]: { args: ["u32"], async: true } });
    const sleep = Object.values(lib.symbols)[0]!;
    let ticks = 0;
    const timer = setInterval(() => ticks++, 10);
    const started = performance.now();
    const sleeping = sleep(windows ? 300 : 300_000);
    expect(performance.now() - started).toBeLessThan(100);
    await sleeping;
    clearInterval(timer);
    expect(performance.now() - started).toBeGreaterThanOrEqual(250);
    expect(ticks).toBeGreaterThan(5);
    lib.close();
  });

  test("keep buffers for the call, write into them and return 64-bit values as BigInt", async () => {
    const lib = openPluginLibrary(crt, {
      memset: { args: ["buffer", "i32", "u64"], returns: "ptr", async: true },
      strlen: { args: ["buffer"], returns: "u64", async: true },
      abs: { args: ["i32"], returns: "i32" },
    });
    const bytes = new Uint8Array(6);
    const start = await lib.symbols.memset(bytes.subarray(1), 0x2a, 4n);
    expect(typeof start).toBe("bigint");
    expect([...bytes]).toEqual([0, 0x2a, 0x2a, 0x2a, 0x2a, 0]);
    // Calls in flight finish in order even when their buffers are dropped at once.
    const lengths = await Promise.all(["a", "tarve", "async"].map(value => lib.symbols.strlen(text(value))));
    expect(lengths).toEqual([1n, 5n, 5n]);
    expect(lib.symbols.abs(-3)).toBe(3);
    lib.close();
    await expect(lib.symbols.strlen(text("x"))).rejects.toThrow("closed");
  });

  test("Bun on Android, whose native library is in another process, refuses them naming async symbols", () => {
    const platform = Object.getOwnPropertyDescriptor(process, "platform")!;
    Object.defineProperty(process, "platform", { value: "android" });
    process.env.TARVE_ANDROID_BRIDGE_FD = "3";
    try {
      expect(() => asyncQueue(crt, "plugin")).toThrow("plugin: async symbols needs the QuickJS runtime on Android");
    } finally {
      Object.defineProperty(process, "platform", platform);
      delete process.env.TARVE_ANDROID_BRIDGE_FD;
    }
  });

  test("a missing symbol fails when the library opens", () => {
    expect(() => openPluginLibrary(crt, { no_such_symbol_here: { args: [], async: true } })).toThrow();
  });

  test("an async flag known only at run time types the symbol as either", () => {
    // Type-level only: never called.
    const typed = (lib: PluginLibrary<{ f: { readonly args: readonly []; readonly returns: "void"; readonly async: boolean } }>) => {
      // @ts-expect-error -- it may return a Promise
      const sync: void = lib.symbols.f();
      const either: void | Promise<void> = lib.symbols.f();
      return [sync, either];
    };
    expect(typeof typed).toBe("function");
  });

  test("a call refused before it runs leaves no completion callback keeping the process alive", async () => {
    const lib = openPluginLibrary(crt, { strlen: { args: ["buffer"], returns: "u64", async: true } });
    await tick();
    expect(asyncCallbackOpen()).toBe(false);
    await expect(lib.symbols.strlen(42 as never)).rejects.toThrow("not a TypedArray");
    await tick();
    expect(asyncCallbackOpen()).toBe(false);
    expect(await lib.symbols.strlen(text("ok"))).toBe(2n);
    await tick();
    expect(asyncCallbackOpen()).toBe(false);
    lib.close();
  });

  test("a view of a detached ArrayBuffer is refused with a TypeError, not passed as null", async () => {
    const lib = openPluginLibrary(crt, { memset: { args: ["buffer", "i32", "u64"], returns: "ptr", async: true } });
    const buffer = new ArrayBuffer(8);
    const bytes = new Uint8Array(buffer);
    buffer.transfer();
    const refused = lib.symbols.memset(bytes, 0x2a, 8n);
    await expect(refused).rejects.toThrow(TypeError);
    await expect(lib.symbols.memset(bytes, 0x2a, 8n)).rejects.toThrow("detached");
    lib.close();
  });

  test("a call whose native entry throws once it is queued is not left in flight", async () => {
    const native = threadsafeNative() as Record<string, unknown>;
    const queue = asyncQueue(crt, "test");
    const strlen = queue.bind("strlen", { args: ["buffer"], returns: "u64", async: true });
    const real = native.tarve_ffi_call_async;
    native.tarve_ffi_call_async = () => { throw new Error("native threw"); };
    try {
      await expect(strlen(text("x"))).rejects.toThrow("native threw");
    } finally {
      native.tarve_ffi_call_async = real;
    }
    let unloaded = false;
    queue.close(() => { unloaded = true; });
    expect(unloaded).toBe(true);
    await tick();
    expect(asyncCallbackOpen()).toBe(false);
  });
});
