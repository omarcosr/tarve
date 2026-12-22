import { describe, expect, test } from "bun:test";
import { openPluginLibrary, PluginFfiUnsupportedError, type FfiSymbol, type FfiType, type PluginLibrary } from "./ffi";
import { asyncCallbackOpen, asyncQueue } from "./async-call";
import { pointerFunction, type PointerReturnValue } from "./pointer";
import { nativePath } from "../bridge/runtime";
import { threadsafeCallback, threadsafeNative } from "../threadsafe";

// Async symbols call through tarve_native, as pointerFunction does (see pointer.test.ts).
const hasNative = (() => { try { nativePath(); return true; } catch { return false; } })();
const windows = process.platform === "win32";
const crt = windows ? "ucrtbase.dll" : process.platform === "darwin" ? "libSystem.B.dylib" : "libc.so.6";
const text = (value: string) => new TextEncoder().encode(`${value}\0`);
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

/** `name` in `file` by address, the way GetProcAddress, dlsym and COM vtables hand functions out. */
function address(file: string, name: string): bigint {
  if (windows) {
    const kernel32 = openPluginLibrary("kernel32.dll", {
      LoadLibraryA: { args: ["buffer"], returns: "ptr" },
      GetProcAddress: { args: ["ptr", "buffer"], returns: "ptr" },
    });
    try {
      return BigInt(kernel32.symbols.GetProcAddress(kernel32.symbols.LoadLibraryA(text(file)), text(name)));
    } finally {
      kernel32.close();
    }
  }
  const libdl = openPluginLibrary(crt, {
    dlopen: { args: ["buffer", "i32"], returns: "ptr" },
    dlsym: { args: ["ptr", "buffer"], returns: "ptr" },
  });
  try {
    return BigInt(libdl.symbols.dlsym(libdl.symbols.dlopen(text(file), 2), text(name)));
  } finally {
    libdl.close();
  }
}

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

  test("a function bound by address on a library runs on its worker, in order with its async symbols", async () => {
    // Sleep(ms) and GetCurrentThreadId on Windows, usleep(µs) and pthread_self elsewhere.
    const [file, sleepName, threadName] = windows ? ["kernel32.dll", "Sleep", "GetCurrentThreadId"] : [crt, "usleep", "pthread_self"];
    const threadReturns = windows ? "u32" : "ptr";
    const lib = openPluginLibrary(file, { [threadName]: { args: [], returns: threadReturns, async: true } });
    const exportThread = Object.values(lib.symbols)[0]! as () => Promise<unknown>;
    const sleep = lib.pointerFunction(address(file, sleepName), { args: ["u32"], returns: "void", async: true });
    const threadByAddress = lib.pointerFunction(address(file, threadName), { args: [], returns: threadReturns, async: true });
    const jsThread = pointerFunction(address(file, threadName), { args: [], returns: threadReturns })();
    let ticks = 0;
    const timer = setInterval(() => ticks++, 10);
    const order: string[] = [];
    const started = performance.now();
    const sleeping: Promise<void> = sleep(windows ? 300 : 300_000);
    expect(sleeping).toBeInstanceOf(Promise);
    expect(performance.now() - started).toBeLessThan(100);
    const [, onExport, onAddress] = await Promise.all([
      sleeping.then(() => order.push("sleep by address")),
      exportThread().then(thread => { order.push("export"); return thread; }),
      threadByAddress().then(thread => { order.push("thread by address"); return thread; }),
    ]);
    clearInterval(timer);
    expect(performance.now() - started).toBeGreaterThanOrEqual(250);
    expect(ticks).toBeGreaterThan(5);
    expect(order).toEqual(["sleep by address", "export", "thread by address"]);
    expect(String(onAddress)).toBe(String(onExport));
    expect(String(onAddress)).not.toBe(String(jsThread));
    lib.close();
  });

  test("a library without async symbols opens its worker for an async pointer function and closes it", async () => {
    const lib = openPluginLibrary(crt, { abs: { args: ["i32"], returns: "i32" } });
    const strlenAt = address(crt, "strlen");
    const strlen = lib.pointerFunction(strlenAt, { args: ["buffer"], returns: "u64", async: true });
    const syncStrlen: bigint = lib.pointerFunction(strlenAt, { args: ["buffer"], returns: "u64" })(text("ab"));
    expect(syncStrlen).toBe(2n);
    const inFlight = strlen(text("tarve"));
    lib.close();
    expect(await inFlight).toBe(5n);
    await expect(strlen(text("x"))).rejects.toThrow("closed");
    expect(() => lib.pointerFunction(strlenAt, { args: ["buffer"], returns: "u64", async: true })).toThrow("closed");
  });

  test("an async pointer function refused by its address or signature leaves no worker open", async () => {
    const native = threadsafeNative() as unknown as Record<string, (...args: unknown[]) => unknown>;
    const realOpen = native.tarve_ffi_queue_open!;
    const realClose = native.tarve_ffi_queue_close!;
    let open = 0;
    native.tarve_ffi_queue_open = (...args) => {
      const queue = realOpen(...args);
      if (queue) open++;
      return queue;
    };
    native.tarve_ffi_queue_close = (...args) => {
      open--;
      return realClose(...args);
    };
    try {
      const lib = openPluginLibrary(crt, { abs: { args: ["i32"], returns: "i32" } });
      const strlenAt = address(crt, "strlen");
      expect(() => lib.pointerFunction(0n, { args: ["buffer"], returns: "u64", async: true })).toThrow(TypeError);
      expect(() => lib.pointerFunction(strlenAt, { args: Array(5).fill("buffer"), returns: "u64", async: true })).toThrow(PluginFfiUnsupportedError);
      expect(open).toBe(0);
      const strlen = lib.pointerFunction(strlenAt, { args: ["buffer"], returns: "u64", async: true });
      expect(open).toBe(1);
      expect(await strlen(text("ab"))).toBe(2n);
      lib.close();
      expect(open).toBe(0);
    } finally {
      native.tarve_ffi_queue_open = realOpen;
      native.tarve_ffi_queue_close = realClose;
    }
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

  test("a pointer function whose async flag is known only at run time is typed as either", () => {
    // Type-level only: never called.
    const typed = (lib: PluginLibrary<{ abs: { readonly args: readonly ["i32"]; readonly returns: "i32" } }>, signature: FfiSymbol) => {
      const bound = lib.pointerFunction(1n, signature);
      // @ts-expect-error -- it may return a Promise
      const sync: PointerReturnValue<FfiType | undefined> = bound();
      const either: PointerReturnValue<FfiType | undefined> | Promise<unknown> = bound();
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

  test("a call made by a callback that runs as the idle completion callback closes still settles", async () => {
    const lib = openPluginLibrary(crt, { strlen: { args: ["buffer"], returns: "u64", async: true } });
    let made: Promise<unknown> | undefined;
    const notify = threadsafeCallback(() => { made ??= lib.symbols.strlen(text("late")); });
    const ring = pointerFunction(notify.pointer, { args: [], returns: "i32" });
    const native = threadsafeNative() as unknown as Record<string, (...args: unknown[]) => unknown>;
    const close = native.tarve_threadsafe_close!;
    // Native code calls `notify` as the idle completion callback closes: that close runs it.
    native.tarve_threadsafe_close = pointer => { ring(); return close(pointer); };
    try {
      expect(await lib.symbols.strlen(text("ok"))).toBe(2n);
      while (asyncCallbackOpen() && !made) await tick();
    } finally {
      native.tarve_threadsafe_close = close;
    }
    expect(made).toBeDefined();
    expect(await Promise.race([made, new Promise(resolve => setTimeout(resolve, 2000, "never settled"))])).toBe(4n);
    notify.close();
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
