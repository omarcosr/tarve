import { describe, expect, test } from "bun:test";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { createBunHost, createNodeHost, createTxikiHost, HostFfiUnavailableError, replaceRuntimeHost, runtimeHost, selectRuntimeHost, type RuntimeHost } from ".";
import type { RawDefinitions } from "./types";

const LIBC = process.platform === "win32" ? "ucrtbase.dll" : process.platform === "darwin" ? "libSystem.B.dylib" : "libc.so.6";

/** A prelude FFI that records the declarations it was given. */
function fakeTxikiFfi() {
  const opened: RawDefinitions[] = [];
  const calls: unknown[][] = [];
  return {
    opened,
    calls,
    ffi: {
      dlopen(_path: string, definitions: RawDefinitions) {
        opened.push(definitions);
        const symbols = Object.fromEntries(Object.keys(definitions).map(name => [name, (...args: unknown[]) => { calls.push(args); return 0; }]));
        return { symbols, close() {} };
      },
    },
  };
}

const fakeBun = { main: "/app/main.tsx", which: (command: string) => command === "tjs" ? "/bin/tjs" : null, gc() {}, zstdDecompressSync: (bytes: Uint8Array) => bytes };

/** Every adapter, as selection would build it. */
const adapters: Record<string, () => RuntimeHost> = {
  bun: () => createBunHost(fakeBun, "1.3.0"),
  node: () => createNodeHost({ node: "26.10.0" }),
  txiki: () => createTxikiHost(fakeTxikiFfi().ffi, { version: "26.1.0" }),
  quickjs: () => createTxikiHost(fakeTxikiFfi().ffi, {}),
};

describe("selection", () => {
  test("a QuickJS prelude's FFI wins: txiki.js with a tjs version, the Android host without", () => {
    const { ffi } = fakeTxikiFfi();
    expect(selectRuntimeHost({ __tarveTxikiFfi: ffi, tjs: { version: "26.1.0" }, process: { versions: { tjs: "26.1.0" } } }).kind).toBe("txiki");
    expect(selectRuntimeHost({ __tarveTxikiFfi: ffi, tjs: {}, process: { versions: { tarve_android: "1" } } }).kind).toBe("quickjs");
    // Even under Bun's globals: the prelude only exists in a QuickJS bundle.
    expect(selectRuntimeHost({ __tarveTxikiFfi: ffi, Bun: fakeBun, process: { versions: { bun: "1.3.0" } } }).kind).toBe("quickjs");
  });

  test("Bun needs both its version and its global; Node.js is the fallback", () => {
    expect(selectRuntimeHost({ Bun: fakeBun, process: { versions: { bun: "1.3.0", node: "24.3.0" } } }).kind).toBe("bun");
    expect(selectRuntimeHost({ process: { versions: { bun: "1.3.0", node: "24.3.0" } } }).kind).toBe("node");
    expect(selectRuntimeHost({ process: { versions: { node: "26.10.0" } } }).kind).toBe("node");
    expect(selectRuntimeHost({}).kind).toBe("node");
  });

  test("this process is Bun, selected once; tests can swap the host", () => {
    const host = runtimeHost();
    expect(host.kind).toBe("bun");
    expect(host.label).toBe(`Bun ${process.versions.bun}`);
    expect(runtimeHost()).toBe(host);
    const replacement = adapters.txiki!();
    expect(replaceRuntimeHost(replacement)).toBe(host);
    expect(runtimeHost()).toBe(replacement);
    replaceRuntimeHost(host);
    expect(runtimeHost()).toBe(host);
  });
});

describe("contract", () => {
  for (const [name, create] of Object.entries(adapters)) {
    test(`${name} implements every member`, () => {
      const host = create();
      expect(host.kind).toBe(name as RuntimeHost["kind"]);
      expect(typeof host.label).toBe("string");
      expect(typeof host.ffi.open).toBe("function");
      expect(typeof host.which).toBe("function");
      expect(typeof host.blockingFd).toBe("function");
      expect(typeof host.isSingleExecutable).toBe("function");
      expect(typeof host.fullGc).toBe("function");
      // Raw bun:ffi declarations need an FFI that takes them: Bun's and the QuickJS preludes'.
      expect(host.ffi.openRaw === undefined).toBe(name === "node");
      expect(host.ffi.backend).toBe(name === "quickjs" ? "txiki" : name as "bun" | "node" | "txiki");
    });
  }

  test("labels name the runtime and its version", () => {
    expect(adapters.bun!().label).toBe("Bun 1.3.0");
    expect(adapters.node!().label).toBe("Node.js 26.10.0");
    expect(createNodeHost({}).label).toBe("Node.js unknown");
    expect(adapters.txiki!().label).toBe("txiki.js 26.1.0");
    expect(adapters.quickjs!().label).toBe("txiki.js");
  });

  test("Node.js before 26.10 has no FFI, with the reason", () => {
    expect(createNodeHost({ node: "26.9.0" }).ffi).toMatchObject({ backend: undefined, unavailable: "Node.js 26.9.0 has no node:ffi; native plugins need Node.js 26.10+ or Bun" });
    expect(createNodeHost({}).ffi).toMatchObject({ backend: undefined, unavailable: "this JavaScript runtime exposes no FFI" });
    expect(createNodeHost({ node: "27.0.0" }).ffi.backend).toBe("node");
  });

  test("node:ffi that fails to load is HostFfiUnavailableError", () => {
    let thrown: unknown;
    try { createNodeHost({ node: "26.10.0" }).ffi.open(LIBC, { llabs: { args: ["i64"], returns: "i64" } }); } catch (error) { thrown = error; }
    // Bun has no node:ffi; should it gain one, the call succeeds instead.
    if (thrown) {
      expect(thrown).toBeInstanceOf(HostFfiUnavailableError);
      expect((thrown as Error).message).toStartWith("node:ffi is not available in Node.js 26.10.0 (");
    }
  });

  test("txiki.js gets ptr as u64 and 64-bit arguments as numbers; the Android host gets bun:ffi's declarations", () => {
    const txiki = fakeTxikiFfi();
    const library = createTxikiHost(txiki.ffi, { version: "26.1.0" }).ffi.open("lib", { f: { args: ["ptr", "u32", "i64"], returns: "ptr" } });
    expect(txiki.opened[0]).toEqual({ f: { args: ["u64", "u32", "i64"], returns: "u64" } });
    (library.symbols.f as (...args: unknown[]) => unknown)(null, 1, 5n);
    expect(txiki.calls[0]).toEqual([0, 1, 5]);
    const android = fakeTxikiFfi();
    const host = createTxikiHost(android.ffi, {});
    (host.ffi.open("lib", { f: { args: ["ptr"], returns: "ptr" } }).symbols.f as (...args: unknown[]) => unknown)(5n);
    expect(android.opened[0]).toEqual({ f: { args: ["ptr"], returns: "ptr" } });
    expect(android.calls[0]).toEqual([5n]);
    const raw = { g: { args: ["ptr"], returns: "i32" } } as const;
    host.ffi.openRaw!("lib", raw);
    expect(android.opened[1]).toBe(raw);
  });

  test("process helpers: Bun's main and which, Node.js's own executable, none on QuickJS", () => {
    const bun = adapters.bun!();
    expect(bun.mainPath).toBe("/app/main.tsx");
    expect(bun.which("tjs")).toBe("/bin/tjs");
    expect(bun.which("missing")).toBeUndefined();
    expect(bun.isSingleExecutable()).toBe(false);
    const node = adapters.node!();
    expect(node.mainPath).toBeUndefined();
    expect(node.which("node")).toBe(process.execPath);
    expect(node.which("tjs")).toBeUndefined();
    const txiki = adapters.txiki!();
    expect(txiki.mainPath).toBeUndefined();
    expect(txiki.which("tjs")).toBeUndefined();
    expect(txiki.isSingleExecutable()).toBe(false);
    expect(() => txiki.blockingFd(3)).toThrow("not available");
  });

  test("zstd and paced collection are Bun's alone; full collection is null on QuickJS", () => {
    expect(adapters.bun!().zstdDecompressSync).toBeFunction();
    expect(adapters.bun!().pacedGc).toBeFunction();
    expect(adapters.bun!().fullGc()).toBeFunction();
    for (const name of ["node", "txiki", "quickjs"]) {
      expect(adapters[name]!().zstdDecompressSync).toBeUndefined();
      expect(adapters[name]!().pacedGc).toBeUndefined();
    }
    expect(adapters.txiki!().fullGc()).toBeNull();
    expect(adapters.quickjs!().fullGc()).toBeNull();
    expect(createNodeHost({}).fullGc()).toBeNull();
  });
});

describe("the real Bun adapter", () => {
  const host = runtimeHost();

  test("binds a C function through bun:ffi, raw and with FfiSymbols", () => {
    const library = host.ffi.open(LIBC, { abs: { args: ["i32"], returns: "i32" } });
    expect((library.symbols.abs as (value: number) => number)(-7)).toBe(7);
    library.close();
    const raw = host.ffi.openRaw!(LIBC, { abs: { args: ["i32"], returns: "i32" } });
    expect((raw.symbols.abs as (value: number) => number)(-8)).toBe(8);
    raw.close();
  });

  test("main, which, zstd and blocking fd I/O", () => {
    expect(host.mainPath).toBe(Bun.main);
    expect(host.which("bun")).toBe(Bun.which("bun") ?? undefined);
    const bytes = new TextEncoder().encode("tarve");
    expect(host.zstdDecompressSync!(Bun.zstdCompressSync(bytes))).toEqual(bytes);
    expect(typeof host.blockingFd(1).write).toBe("function");
  });
});

// The same module under Node.js: selection, label and node:ffi, as an app on Node gets them.
const node = Bun.which("node");
const nodeVersion = node ? Bun.spawnSync([node, "--version"]).stdout.toString().trim().slice(1).split(".").map(Number) : [];
const hasNodeFfi = (nodeVersion[0] ?? 0) > 26 || (nodeVersion[0] === 26 && (nodeVersion[1] ?? 0) >= 10);
test.skipIf(!hasNodeFfi)("Node.js selects the node adapter and binds through node:ffi", () => {
  const source = `
    const { runtimeHost } = await import(${JSON.stringify(pathToFileURL(join(import.meta.dir, "index.ts")).href)});
    const host = runtimeHost();
    const library = host.ffi.open(${JSON.stringify(LIBC)}, { llabs: { args: ["i64"], returns: "i64" } });
    console.log(JSON.stringify([host.kind, host.label, host.ffi.backend, String(library.symbols.llabs(-5)), host.which("node") === process.execPath, typeof host.fullGc()]));
    library.close();`;
  const result = Bun.spawnSync([node!, "--no-warnings", "--input-type=module", "-e", source]);
  expect(result.stderr.toString()).toBe("");
  expect(JSON.parse(result.stdout.toString())).toEqual(["node", `Node.js ${nodeVersion.join(".")}`, "node", "5", true, "function"]);
});
