import { describe, expect, test } from "bun:test";
import { openPluginLibrary } from "./ffi";
import "./async-call";
import { nativePath } from "../bridge/runtime";

// Async symbols call through tarve_native, as pointerFunction does (see pointer.test.ts).
const hasNative = (() => { try { nativePath(); return true; } catch { return false; } })();
const windows = process.platform === "win32";
const crt = windows ? "ucrtbase.dll" : "libc.so.6";
const text = (value: string) => new TextEncoder().encode(`${value}\0`);

describe.skipIf(!hasNative)("async plugin symbols", () => {
  test("run off the JavaScript thread, which keeps running, and resolve with typed results", async () => {
    const lib = openPluginLibrary(windows ? "kernel32.dll" : crt, windows
      ? { Sleep: { args: ["u32"], async: true } }
      : { usleep: { args: ["u32"], returns: "i32", async: true } } as const);
    const symbols = lib.symbols as Record<string, (ms: number) => Promise<unknown>>;
    let ticks = 0;
    const timer = setInterval(() => ticks++, 10);
    const started = performance.now();
    const sleeping = windows ? symbols.Sleep!(300) : symbols.usleep!(300_000);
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

  test("a missing symbol fails when the library opens", () => {
    expect(() => openPluginLibrary(crt, { no_such_symbol_here: { args: [], async: true } })).toThrow();
  });
});
