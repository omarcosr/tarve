// Makes the link-order keys again (packages/core/rust-link.ts): native/link-order.keys, what
// tarve_native.dll runs up to a TS app's first frame, and packages/core/rust-app-link-order.keys,
// what a Rust app runs up to its own. Builds the library and two Rust apps (the rust template's
// counter and scripts/link-order-screen.rs) with rust-lld and a map, runs each app (for the library
// examples/counter and scripts/link-order-screen.tsx under Bun) under a debugger that notes every
// function the first time it runs, until the app traces its first frame (TARVE_TRACE=1), and writes
// the keys of the functions' names in that order. Run at release time on Windows x64, when the code
// of the first frames changed (scripts/native.ts warns once under 70% of the keys match).
//   bun scripts/link-order.ts [--library] [--apps]   (both by default)
import { dlopen, ptr, type Pointer } from "bun:ffi";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { linkOrderKey } from "../packages/core/rust-link";
import { LINK_ORDER_KEYS } from "../packages/core/native-features";

const root = resolve(import.meta.dir, "..");
const work = join(root, "work/link-order");
export const APP_LINK_ORDER_KEYS = join(root, "packages/core/rust-app-link-order.keys");

/** A module's .text, its preferred base, and where its functions start (.pdata) as RVAs. */
function moduleLayout(file: string) {
  const data = readFileSync(file);
  const pe = data.readUInt32LE(0x3c);
  const sections = data.readUInt16LE(pe + 6), optional = pe + 24, optionalSize = data.readUInt16LE(pe + 20);
  const imageBase = Number(data.readBigUInt64LE(optional + 24));
  const exceptions = data.readUInt32LE(optional + 112 + 3 * 8), exceptionsSize = data.readUInt32LE(optional + 112 + 3 * 8 + 4);
  const table = Array.from({ length: sections }, (_, i) => {
    const at = optional + optionalSize + i * 40;
    return { name: data.toString("latin1", at, at + 8).replace(/\0+$/, ""), size: data.readUInt32LE(at + 8), rva: data.readUInt32LE(at + 12), rawSize: data.readUInt32LE(at + 16), raw: data.readUInt32LE(at + 20) };
  });
  const text = table.find(section => section.name === ".text")!;
  const fileOffset = (rva: number) => {
    const section = table.find(s => rva >= s.rva && rva < s.rva + Math.max(s.size, s.rawSize))!;
    return section.raw + rva - section.rva;
  };
  const starts = new Set<number>();
  for (let i = 0, at = fileOffset(exceptions); i < exceptionsSize / 12; i++) {
    const begin = data.readUInt32LE(at + 12 * i);
    if (begin >= text.rva && begin < text.rva + text.size) starts.add(begin);
  }
  return { textRva: text.rva, textSize: text.size, imageBase, starts };
}

/** The names a lld-link /map gives the addresses of .text, by RVA. */
function mapNames(map: string, imageBase: number, textRva: number, textSize: number): Map<number, string[]> {
  const names = new Map<number, string[]>();
  for (const line of readFileSync(map, "utf8").split(/\r?\n/)) {
    const match = /^\s*[0-9a-fA-F]{4}:[0-9a-fA-F]{8}\s+(\S+)\s+([0-9a-fA-F]{16})\b/.exec(line);
    if (!match) continue;
    const rva = Number.parseInt(match[2]!, 16) - imageBase;
    if (rva < textRva || rva >= textRva + textSize) continue;
    const list = names.get(rva);
    if (list) list.push(match[1]!);
    else names.set(rva, [match[1]!]);
  }
  return names;
}

const kernel32 = process.platform === "win32" ? dlopen("kernel32.dll", {
  CreateProcessW: { args: ["ptr", "ptr", "ptr", "ptr", "i32", "u32", "ptr", "ptr", "ptr", "ptr"], returns: "i32" },
  CreateFileW: { args: ["ptr", "u32", "u32", "ptr", "u32", "u32", "ptr"], returns: "ptr" },
  WaitForDebugEvent: { args: ["ptr", "u32"], returns: "i32" },
  ContinueDebugEvent: { args: ["u32", "u32", "u32"], returns: "i32" },
  ReadProcessMemory: { args: ["ptr", "ptr", "ptr", "u64", "ptr"], returns: "i32" },
  WriteProcessMemory: { args: ["ptr", "ptr", "ptr", "u64", "ptr"], returns: "i32" },
  FlushInstructionCache: { args: ["ptr", "ptr", "u64"], returns: "i32" },
  OpenThread: { args: ["u32", "i32", "u32"], returns: "ptr" },
  GetThreadContext: { args: ["ptr", "ptr"], returns: "i32" },
  SetThreadContext: { args: ["ptr", "ptr"], returns: "i32" },
  GetFinalPathNameByHandleW: { args: ["ptr", "ptr", "u32", "u32"], returns: "u32" },
  TerminateProcess: { args: ["ptr", "u32"], returns: "i32" },
  CloseHandle: { args: ["ptr"], returns: "i32" },
}).symbols : undefined;

const wide = (text: string) => Buffer.from(`${text}\0`, "utf16le");
/** A handle or an address in the debugged process, as bun:ffi passes pointers. */
const pointer = (value: number | bigint) => Number(value) as Pointer;

/**
 * Runs `command` under a debug loop with an int3 on every function start of `module` (the exe, or a
 * DLL of that file name once the loader maps it), puts each byte back at its first hit, and stops at
 * the first `[frame]` line of its stderr. The map's names of the functions hit, in that order.
 */
export function traceFirstFrame(command: string[], options: { map: string; module?: string; env?: Record<string, string>; cwd?: string; seconds?: number }): string[] {
  const k = kernel32!;
  mkdirSync(work, { recursive: true });
  const errorFile = join(work, "trace-stderr.txt");
  const env = { ...process.env, ...options.env, TARVE_TRACE: "1", TARVE_BACKGROUND: "1" };
  const block = wide(`${Object.entries(env).filter(([, value]) => value !== undefined).map(([key, value]) => `${key}=${value}`).join("\0")}\0`);
  const security = new Uint8Array(24);
  new DataView(security.buffer).setUint32(0, 24, true);
  new DataView(security.buffer).setInt32(16, 1, true);
  const stderr = k.CreateFileW(wide(errorFile), 0x40000000, 3, security, 2, 0x80, null);
  const stdin = k.CreateFileW(wide("NUL"), 0x80000000, 3, security, 3, 0x80, null);
  const startup = new Uint8Array(104), info = new Uint8Array(24);
  const startupView = new DataView(startup.buffer);
  startupView.setUint32(0, 104, true);
  startupView.setUint32(60, 0x100, true);
  startupView.setBigUint64(80, BigInt(stdin!), true);
  startupView.setBigUint64(88, BigInt(stderr!), true);
  startupView.setBigUint64(96, BigInt(stderr!), true);
  const line = wide(command.map(arg => `"${arg}"`).join(" "));
  // DEBUG_ONLY_THIS_PROCESS | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW
  if (!k.CreateProcessW(wide(command[0]!), line, null, null, 1, 0x2 | 0x400 | 0x08000000, block, wide(options.cwd ?? dirname(command[0]!)), startup, info)) throw new Error(`could not start ${command[0]}`);
  const infoView = new DataView(info.buffer);
  const processHandle = pointer(infoView.getBigUint64(0, true)), processId = infoView.getUint32(16, true);

  let layout: ReturnType<typeof moduleLayout> | undefined;
  let names = new Map<number, string[]>();
  let base = 0;
  const original = new Map<number, number>();
  const hits: number[] = [];
  const seen = new Set<number>();
  const threads = new Map<number, Pointer>();
  const event = new Uint8Array(176), eventView = new DataView(event.buffer);
  const contextBuffer = new Uint8Array(1232 + 16);
  const contextOffset = (16 - (ptr(contextBuffer) % 16)) % 16;
  const context = new DataView(contextBuffer.buffer, contextOffset, 1232);
  const done = new Uint8Array(8);
  const arm = (path: string, at: number) => {
    layout = moduleLayout(path);
    names = mapNames(options.map, layout.imageBase, layout.textRva, layout.textSize);
    for (const rva of names.keys()) layout.starts.add(rva);
    const code = new Uint8Array(layout.textSize);
    if (!k.ReadProcessMemory(processHandle, pointer(at + layout.textRva), code, layout.textSize, done)) throw new Error("could not read the module's code");
    for (const rva of layout.starts) {
      original.set(rva, code[rva - layout.textRva]!);
      code[rva - layout.textRva] = 0xcc;
    }
    k.WriteProcessMemory(processHandle, pointer(at + layout.textRva), code, layout.textSize, done);
    k.FlushInstructionCache(processHandle, pointer(at + layout.textRva), layout.textSize);
    base = at;
  };
  const pathOf = (handle: Pointer) => {
    const buffer = new Uint16Array(1024);
    const length = k.GetFinalPathNameByHandleW(handle, buffer, 1024, 0);
    return Buffer.from(buffer.buffer, 0, length * 2).toString("utf16le").replace(/^\\\\\?\\/, "");
  };
  let frame = false, exited = false, loaderBreakpoint = false, nextLook = 0, ending = "no first frame in time";
  const deadline = Date.now() + (options.seconds ?? 240) * 1000;
  while (Date.now() < deadline) {
    if (Date.now() >= nextLook) {
      nextLook = Date.now() + 100;
      if (existsSync(errorFile) && `\n${readFileSync(errorFile, "utf8")}`.includes("\n[frame]")) {
        frame = true;
        break;
      }
    }
    if (!k.WaitForDebugEvent(event, 20)) continue;
    const code = eventView.getUint32(0, true), pid = eventView.getUint32(4, true), tid = eventView.getUint32(8, true);
    let status = 0x00010002; // DBG_CONTINUE
    if (code === 3 || code === 6) { // CREATE_PROCESS, LOAD_DLL: the image is mapped, none of it has run
      const file = pointer(eventView.getBigUint64(16, true));
      const at = Number(eventView.getBigUint64(code === 3 ? 16 + 24 : 16 + 8, true));
      const path = file ? pathOf(file) : "";
      if (file) k.CloseHandle(file);
      if (!base && (code === 3 ? !options.module : path.toLowerCase().endsWith(`\\${options.module!.toLowerCase()}`))) arm(code === 3 ? command[0]! : path, at);
    } else if (code === 1) { // EXCEPTION
      const exception = eventView.getUint32(16, true), address = Number(eventView.getBigUint64(16 + 16, true));
      const rva = base ? address - base : -1;
      if (exception === 0x80000003 && original.has(rva)) {
        if (!seen.has(rva)) {
          seen.add(rva);
          hits.push(rva);
          k.WriteProcessMemory(processHandle, pointer(address), new Uint8Array([original.get(rva)!]), 1, done);
          k.FlushInstructionCache(processHandle, pointer(address), 1);
        }
        // Every thread that hit it before the byte went back runs the instruction again.
        const thread = threads.get(tid) ?? pointer(k.OpenThread(0x8 | 0x10, 0, tid)!);
        threads.set(tid, thread);
        context.setUint32(0x30, 0x100001, true); // CONTEXT_AMD64 | CONTEXT_CONTROL
        k.GetThreadContext(thread, ptr(contextBuffer, contextOffset));
        context.setBigUint64(0xf8, BigInt(address), true);
        k.SetThreadContext(thread, ptr(contextBuffer, contextOffset));
      } else if (exception === 0x80000003 && !loaderBreakpoint) {
        loaderBreakpoint = true;
      } else {
        status = 0x80010001; // DBG_EXCEPTION_NOT_HANDLED
        ending = `${eventView.getUint32(16 + 152, true) ? "first-chance" : "unhandled"} exception ${exception.toString(16)} at ${base && address >= base ? `+${(address - base).toString(16)} of the module` : address.toString(16)}`;
      }
    } else if (code === 5) { // EXIT_PROCESS
      ending = `${ending.includes("exception") ? `${ending}, then ` : ""}exit ${eventView.getUint32(16, true)}`;
      exited = true;
      k.ContinueDebugEvent(pid, tid, status);
      break;
    }
    k.ContinueDebugEvent(pid, tid, status);
  }
  k.TerminateProcess(processHandle, 1);
  // Its last events, up to its exit, go to this thread's next debug loop otherwise.
  for (const end = Date.now() + 10_000; !exited && Date.now() < end;) {
    if (!k.WaitForDebugEvent(event, 100)) continue;
    exited = eventView.getUint32(0, true) === 5 && eventView.getUint32(4, true) === processId;
    k.ContinueDebugEvent(eventView.getUint32(4, true), eventView.getUint32(8, true), 0x00010002);
  }
  for (const handle of [...threads.values(), processHandle, pointer(infoView.getBigUint64(8, true)), stderr!, stdin!]) k.CloseHandle(handle);
  if (!frame) throw new Error(`${command.join(" ")} showed no first frame under the debugger: ${ending}, ${base ? `${hits.length} functions run` : `${options.module ?? "the module"} never loaded`} (${errorFile})`);
  const starts = [...names.keys()].sort((a, b) => a - b);
  const order: string[] = [];
  const listed = new Set<number>();
  for (const rva of hits) {
    let low = 0, high = starts.length - 1, start = -1;
    while (low <= high) {
      const middle = (low + high) >> 1;
      if (starts[middle]! <= rva) {
        start = starts[middle]!;
        low = middle + 1;
      } else high = middle - 1;
    }
    if (start < 0 || listed.has(start)) continue;
    listed.add(start);
    order.push(...names.get(start)!);
  }
  return order;
}

function run(command: string[], env: Record<string, string>, cwd = root) {
  const result = spawnSync(command[0]!, command.slice(1), { cwd, env: { ...process.env, ...env }, stdio: "inherit" });
  if (result.status !== 0) throw new Error(`${command.join(" ")} failed`);
}

/** Writes the keys of `traces` (names in first-run order, the first trace first) under a header. */
function writeKeys(file: string, header: string[], traces: string[][]) {
  const keys = [...new Set(traces.flat().map(linkOrderKey))];
  writeFileSync(file, [...header.map(line => `# ${line}`), ...keys, ""].join("\n"));
  console.log(`${file}: ${keys.length} keys, ${(readFileSync(file).length / 1024).toFixed(0)} KiB`);
}

/**
 * tarve_native.dll as the core variant linked by rust-lld with a map, with the image decoders and SVG
 * the screen's image runs; then the TS apps' traces.
 */
function libraryKeys() {
  const target = join(work, "native-target"), map = join(work, "tarve_native.map");
  rmSync(map, { force: true });
  run(["cargo", "rustc", "--profile", "release", "--locked", "--manifest-path", join(root, "native/Cargo.toml"), "-p", "tarve-native-cdylib", "--lib",
    "--target-dir", target, "--no-default-features", "--features", "mimalloc,fxhash,images,svg", "--", "-C", "linker=rust-lld", "-C", `link-arg=/MAP:${map}`],
  { RUSTFLAGS: "-Ctarget-feature=+crt-static" });
  const library = join(target, "release/tarve_native.dll");
  const traces = [join(root, "examples/counter/counter.tsx"), join(root, "scripts/link-order-screen.tsx")]
    .map(app => traceFirstFrame([process.execPath, app], { map, module: "tarve_native.dll", env: { TARVE_NATIVE: library }, cwd: root }));
  writeKeys(LINK_ORDER_KEYS, [
    "tarve_native.dll's functions in the order a TS app runs them first, up to its first frame: the",
    "counter and a screen with an image, an input and a list (scripts/link-order-screen.tsx). Symbol",
    "names without their crate hashes (packages/core/rust-link.ts linkOrderKey). Made by bun scripts/link-order.ts.",
  ], traces);
}

/** Two Rust apps as `create-tarve --template rust --tarve-path` makes them, linked by rust-lld with a map; then their traces. */
async function appKeys() {
  const target = join(work, "apps-target");
  const { scaffold } = await import(pathToFileURL(join(root, "packages/create-tarve/index.js")).href) as { scaffold(input: { dir: string; template: string; runtime: string; name: string; force: boolean; tarvePath: string }): unknown };
  const traces = (["counter", "screen"] as const).map(name => {
    const dir = join(work, name);
    rmSync(dir, { recursive: true, force: true });
    scaffold({ dir, template: "rust", runtime: "bun", name, force: true, tarvePath: root });
    if (name === "screen") {
      writeFileSync(join(dir, "src/main.rs"), readFileSync(join(root, "scripts/link-order-screen.rs"), "utf8").replace("__PHOTO__", join(root, "examples/assets/studio.png").replaceAll("\\", "/")));
    }
    const map = join(work, `${name}.map`);
    run(["cargo", "rustc", "--release", "--manifest-path", join(dir, "Cargo.toml"), "--bin", name, "--target-dir", target, "--", "-C", "linker=rust-lld", "-C", `link-arg=/MAP:${map}`], {}, dir);
    return traceFirstFrame([join(target, `release/${name}.exe`)], { map });
  });
  writeKeys(APP_LINK_ORDER_KEYS, [
    "A Rust app's functions in the order it runs them first, up to its first frame: the rust",
    "template's counter and a screen with an image, an input and a list (scripts/link-order-screen.rs).",
    "Symbol names without their crate hashes (packages/core/rust-link.ts linkOrderKey). Made by bun scripts/link-order.ts.",
  ], traces);
}

if (import.meta.main) {
  if (process.platform !== "win32" || process.arch !== "x64") throw new Error("The link order is made on Windows x64: the apps run under its debugger.");
  const { values } = parseArgs({ options: { library: { type: "boolean" }, apps: { type: "boolean" } } });
  const both = !values.library && !values.apps;
  if (both || values.library) libraryKeys();
  if (both || values.apps) await appKeys();
}
