import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cargoBuild } from "./rust-app";
import { rustLinkOrder } from "./rust-build";
import { definedRustSymbols, linkArguments, linkCommand, linkEnvironment, linkOrderKey, linkOrderNames, readLinkOrderKeys, readLinkReports, type LinkReport } from "./rust-link";

const scratch = mkdtempSync(join(tmpdir(), "tarve-link-test-"));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));

test("a key is the Rust name without its crate hashes and back-reference offsets; other names stay as they are", () => {
  const before = "_RINvNtNtCse0R8cuyqEa_3std3sys9backtrace28___rust_begin_short_backtraceFEuuECs311IYQeetHy_4main";
  const after = "_RINvNtNtCs9HU3SjCBvx6_3std3sys9backtrace28___rust_begin_short_backtraceFEuuECsa4U3JcHWoWH_4main";
  expect(linkOrderKey(before)).toBe("_RINvNtNtC3std3sys9backtrace28___rust_begin_short_backtraceFEuuEC4main");
  expect(linkOrderKey(after)).toBe(linkOrderKey(before));
  expect(linkOrderKey("_RINvCs311IYQeetHy_4main5shownReEB2_")).toBe(linkOrderKey("_RINvCsa4U3JcHWoWH_4main5shownReEB1a_"));
  expect(linkOrderKey("?mi_arena_reserve@@YA_NPEAUmi_subproc_s@@_K_NPEAPEAX@Z")).toBe("?mi_arena_reserve@@YA_NPEAUmi_subproc_s@@_K_NPEAPEAX@Z");
});

test("the order lists every name of a matched key in the keys' order, other names as they are, and counts the Rust keys that matched", () => {
  const defined = ["_RNvCsAAA_5hello4main", "_RNvCsBBB_5hello4main", "_RNvCsAAA_5hello6helper", "_RNvCsAAA_5hello5other"];
  const order = linkOrderNames(["_RNvC5hello6helper", "mainCRTStartup", "_RNvC5hello4main", "_RNvC5hello4gone"], defined);
  expect(order).toEqual({ names: ["_RNvCsAAA_5hello6helper", "mainCRTStartup", "_RNvCsAAA_5hello4main", "_RNvCsBBB_5hello4main"], keys: 3, matched: 2 });
  expect(linkOrderNames(["_RNvC5hello4gone"], defined)).toEqual({ names: [], keys: 1, matched: 0 });
});

test("response files as rustc writes them for the MSVC linker: UTF-16 with a byte order mark (or UTF-8), one quoted argument a line", () => {
  const args = ["/NOLOGO", "C:\\Users\\José Ñ\\app\\target\\release\\deps\\app.app.1-cgu.0.rcgu.o", "/OUT:C:\\a b\\App.exe", "/PDBALTPATH:%_PDB%", "say \"hi\""];
  const text = args.map(arg => `"${arg.replaceAll("\"", "\\\"")}"`).join("\n") + "\n";
  const utf16 = join(scratch, "utf16.rsp"), utf8 = join(scratch, "utf8.rsp");
  writeFileSync(utf16, Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(text, "utf16le")]));
  writeFileSync(utf8, text);
  expect(linkArguments(["/DLL", `@${utf16}`])).toEqual(["/DLL", ...args]);
  expect(linkArguments([`@${utf8}`])).toEqual(args);
});

/** A COFF object (bigobj too) defining `names` (section 1) and referring to `undefined` (section 0), an aux record after the first. */
function coffObject(names: string[], undefinedNames: string[], bigobj = false): Buffer {
  const record = bigobj ? 20 : 18;
  const header = bigobj ? 56 : 20;
  const all = [...names.map(name => ({ name, section: 1 })), ...undefinedNames.map(name => ({ name, section: 0 }))];
  let strings = Buffer.alloc(4);
  const symbols: Buffer[] = [];
  all.forEach((symbol, index) => {
    const entry = Buffer.alloc(record);
    if (symbol.name.length <= 8) entry.write(symbol.name, 0, "latin1");
    else {
      entry.writeUInt32LE(strings.length, 4);
      strings = Buffer.concat([strings, Buffer.from(`${symbol.name}\0`, "latin1")]);
    }
    if (bigobj) entry.writeInt32LE(symbol.section, 12);
    else entry.writeInt16LE(symbol.section, 12);
    entry[record - 2] = symbol.section ? 3 : 2;
    entry[record - 1] = index === 0 ? 1 : 0;
    symbols.push(entry);
    if (index === 0) symbols.push(Buffer.alloc(record));
  });
  strings.writeUInt32LE(strings.length, 0);
  const head = Buffer.alloc(header);
  if (bigobj) {
    head.writeUInt16LE(0xffff, 2);
    head.writeUInt16LE(2, 4);
    head.writeUInt16LE(0x8664, 6);
    Buffer.from([0xc7, 0xa1, 0xba, 0xd1, 0xee, 0xba, 0xa9, 0x4b, 0xaf, 0x20, 0xfa, 0xf6, 0x6a, 0xa4, 0xdc, 0xb8]).copy(head, 12);
    head.writeUInt32LE(header, 48);
    head.writeUInt32LE(symbols.length, 52);
  } else {
    head.writeUInt16LE(0x8664, 0);
    head.writeUInt32LE(header, 8);
    head.writeUInt32LE(symbols.length, 12);
  }
  return Buffer.concat([head, ...symbols, strings]);
}

function archive(members: [string, Buffer][]): Buffer {
  return Buffer.concat([Buffer.from("!<arch>\n"), ...members.flatMap(([name, data]) => {
    const header = Buffer.from(`${name.padEnd(16)}${"0".padEnd(12)}${"0".padEnd(6)}${"0".padEnd(6)}${"644".padEnd(8)}${String(data.length).padEnd(10)}\`\n`, "latin1");
    return [header, data, ...data.length & 1 ? [Buffer.from("\n")] : []];
  })]);
}

test("the Rust names an object, a bigobj object or an archive (.rlib, .lib) defines, static ones included, are read; references, short names and other members are not", () => {
  const object = coffObject(["_RNvCs1_5hello4main", "_RNvCs1_5hello6helper", "main"], ["_RNvCs2_3std5print"]);
  expect([...definedRustSymbols(object, new Set())]).toEqual(["_RNvCs1_5hello4main", "_RNvCs1_5hello6helper"]);
  expect([...definedRustSymbols(coffObject(["_RNvCs1_5hello4main"], [], true), new Set())]).toEqual(["_RNvCs1_5hello4main"]);
  const rlib = archive([["/", Buffer.alloc(8)], ["//", Buffer.from("long-member-name.rcgu.o/\n")], ["lib.rmeta/", Buffer.from("rust\0\0\0metadata")], ["/0", coffObject(["_RNvCs3_4core3fmt"], [])], ["b.o/", coffObject(["_RNvCs3_4core5panic"], [], true)]]);
  expect([...definedRustSymbols(rlib, new Set())]).toEqual(["_RNvCs3_4core3fmt", "_RNvCs3_4core5panic"]);
});

const rustc = spawnSync("rustc", ["--print", "sysroot"], { encoding: "utf8", windowsHide: true });
const lld = rustc.status === 0 && existsSync(join(rustc.stdout.trim(), "lib", "rustlib", "x86_64-pc-windows-msvc", "bin", "rust-lld.exe"));
const node = Bun.which("node");
const windows = process.platform === "win32" && process.arch === "x64" && lld;

// A folder with spaces and accents: the .cmd, the crate, its output and the link's own files sit in it.
const folder = join(scratch, "Ação e espaço");
const source = join(folder, "app.rs");
const keys = join(folder, "keys.txt");
const script = join(import.meta.dirname, "rust-link.ts");
if (windows) {
  mkdirSync(folder, { recursive: true });
  writeFileSync(source, "#[inline(never)] fn shown<T: std::fmt::Debug>(t: T) { println!(\"{t:?}\"); }\nfn main() { shown(std::env::args().count()); shown(\"x\"); }\n");
  writeFileSync(keys, "# app.rs's functions, first frame first\n_RNvC3app4main\n_RINvC3app5shownReEB_\nmainCRTStartup\n");
}

type BuildOptions = { keys?: string; runtime?: string; script?: string; rustc?: string[]; output?: string; source?: string; cwd?: string };

/** rustc links `source` (app.rs) through tarve-link.cmd into <name>.exe: rustc's result and the files of that link. */
function compile(name: string, options: BuildOptions = {}) {
  const out = join(folder, `${name}.exe`), report = join(folder, `${name}.jsonl`), map = join(folder, `${name}.map`);
  const env = { ...process.env, ...linkEnvironment(options.script ?? script, options.keys ?? keys, report, options.output), TARVE_LINK_RUNTIME: options.runtime ?? process.execPath };
  const result = spawnSync("rustc", ["--edition", "2021", "-O", "--crate-name", "app", "-C", `linker=${linkCommand(join(folder, "tarve link"))}`, "-C", "linker-flavor=msvc", "-C", `link-arg=/MAP:${map}`, "-o", out, options.source ?? source, ...options.rustc ?? []], { env, cwd: options.cwd, encoding: "utf8", windowsHide: true });
  return { result, out, report, map };
}

/**
 * rustc links app.rs through tarve-link.cmd; what the link reported, whether the app ran, the
 * function first in .text, and whether rust-lld linked it (link.exe writes a Rich header, lld none).
 */
function build(name: string, options: BuildOptions = {}): { reports: LinkReport[]; ran: boolean; first: string | undefined; lld: boolean } {
  const { result, out, report, map } = compile(name, options);
  expect(result.stderr).not.toContain("error");
  expect(result.status).toBe(0);
  const run = spawnSync(out, [], { encoding: "utf8", windowsHide: true });
  const first = readFileSync(map, "latin1").split(/\r?\n/).find(line => /^\s*0001:00000000\s+\S/.test(line) && !/\s\.text/.test(line))?.trim().split(/\s+/)[1];
  return { reports: readLinkReports(report), ran: run.status === 0 && run.stdout === "1\n\"x\"\n", first, lld: !readFileSync(out).subarray(0, 1024).includes("Rich") };
}

/** The PDB file name an image's CodeView record names. */
function pdbName(image: string): string {
  const data = readFileSync(image);
  const codeView = data.indexOf("RSDS");
  return data.toString("latin1", codeView + 24, data.indexOf(0, codeView + 24));
}

test.skipIf(!windows)("Bun: rust-lld links with the order the keys make, a path with spaces and accents", () => {
  const { reports, ran, first, lld } = build("bun");
  expect(ran).toBe(true);
  expect(lld).toBe(true);
  expect(reports).toEqual([expect.objectContaining({ keys: 2, matched: 2, ordered: true })]);
  expect(reports[0]!.output).toEndWith("Ação e espaço\\bun.exe");
  expect(linkOrderKey(first!)).toBe("_RNvC3app4main");
}, 60_000);

/** rust-link.ts bundled for Node.js, as the package ships it (dist/npm/rust-link.js). */
let bundledForNode: string | undefined;
async function nodeScript(): Promise<string> {
  if (!bundledForNode) {
    const bundled = await Bun.build({ entrypoints: [script], outdir: join(folder, "dist"), target: "node" });
    expect(bundled.success).toBe(true);
    bundledForNode = bundled.outputs[0]!.path;
  }
  return bundledForNode;
}

test.skipIf(!windows || !node)("Node.js: the script as the package ships it (bundled for Node) links the same way", async () => {
  const { reports, ran, first, lld } = build("node", { runtime: node!, script: await nodeScript() });
  expect(ran).toBe(true);
  expect(lld).toBe(true);
  expect(reports).toEqual([expect.objectContaining({ keys: 2, matched: 2, ordered: true })]);
  expect(linkOrderKey(first!)).toBe("_RNvC3app4main");
}, 60_000);

test.skipIf(!windows)("arguments cmd.exe would expand (rustc's /PDBALTPATH:%_PDB% of a debug-info link) reach the linker as they are", () => {
  const { reports, ran, lld } = build("pdb", { rustc: ["-g"] });
  expect({ ran, lld }).toEqual({ ran: true, lld: true });
  expect(reports).toEqual([expect.objectContaining({ ordered: true })]);
  expect(pdbName(join(folder, "pdb.exe"))).toBe("pdb.pdb");
}, 60_000);

test.skipIf(!windows)("a command line rustc hands over in a response file links the same way", () => {
  const { reports, ran, first, lld } = build("long", { rustc: ["-C", `link-args=${Array.from({ length: 600 }, () => "/ignore:4099").join(" ")}`] });
  expect(ran).toBe(true);
  expect(lld).toBe(true);
  expect(reports).toEqual([expect.objectContaining({ matched: 2, ordered: true })]);
  expect(linkOrderKey(first!)).toBe("_RNvC3app4main");
}, 60_000);

test.skipIf(!windows)("a missing key file, keys that match nothing, or a rust-lld failure: link.exe links as rustc asked, and the report says why", () => {
  const missing = build("missing", { keys: join(folder, "no keys.txt"), rustc: ["-g"] });
  expect(missing).toMatchObject({ ran: true, lld: false });
  expect(missing.reports).toEqual([expect.objectContaining({ ordered: false, notice: expect.stringContaining("no link-order file") })]);
  expect(pdbName(join(folder, "missing.exe"))).toBe("missing.pdb");
  const staleKeys = join(folder, "stale.txt");
  writeFileSync(staleKeys, "_RNvC3app9renamed_a\n_RNvC3app9renamed_b\n");
  const stale = build("stale", { keys: staleKeys });
  expect(stale).toMatchObject({ ran: true, lld: false });
  expect(stale.reports).toEqual([expect.objectContaining({ keys: 2, matched: 0, ordered: false, notice: expect.stringContaining("none of the 2 keys") })]);
  // An argument link.exe knows and rust-lld does not.
  const refused = build("refused", { rustc: ["-C", "link-arg=/CLRTHREADATTRIBUTE:STA"] });
  expect(refused).toMatchObject({ ran: true, lld: false });
  expect(refused.reports).toEqual([expect.objectContaining({ matched: 2, ordered: false, notice: expect.stringContaining("rust-lld failed") })]);
}, 120_000);

test.skipIf(!windows)("tarve build (rustLinkOrder): cargo rustc links the app through tarve-link.cmd in its target folder, with the shipped keys; not when the user chose a linker", async () => {
  const crate = join(folder, "crate ç");
  mkdirSync(join(crate, "src"), { recursive: true });
  writeFileSync(join(crate, "Cargo.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n");
  writeFileSync(join(crate, "src/main.rs"), readFileSync(source, "utf8"));
  const manifest = join(crate, "Cargo.toml");
  const order = rustLinkOrder(manifest)!;
  expect(order.linker).toBe(join(crate, "target", "tarve", "tarve-link.cmd"));
  expect(readLinkOrderKeys(order.env.TARVE_LINK_KEYS!).length).toBeGreaterThan(1000);
  expect(existsSync(order.env.TARVE_LINK_SCRIPT!)).toBe(true);
  // The shipped keys are the runtime's: this app's own stand in for them.
  const { executable } = await cargoBuild({ manifest, bin: "app", profile: "release", linker: order.linker, rustc: ["-C", "linker-flavor=msvc"], env: { ...order.env, TARVE_LINK_KEYS: keys } });
  expect(readLinkReports(order.report)).toEqual([expect.objectContaining({ keys: 2, matched: 2, ordered: true })]);
  expect(spawnSync(executable, [], { encoding: "utf8", windowsHide: true }).stdout).toBe("1\n\"x\"\n");
  process.env.CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = "lld-link";
  try {
    expect(rustLinkOrder(manifest)).toBeUndefined();
  } finally {
    delete process.env.CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER;
  }
}, 120_000);

test.skipIf(!windows)("with TARVE_LINK_OUTPUT, the links of other outputs (build scripts, proc macros) are link.exe's, unreported", () => {
  const other = build("other", { output: "tarve_native.dll" });
  expect(other).toMatchObject({ ran: true, lld: false, reports: [] });
  expect(linkOrderKey(other.first!)).not.toBe("_RNvC3app4main");
}, 60_000);

// An extern function nothing defines: rust-lld fails (the order is tried, `main` matches), then link.exe with LNK1120.
const unresolved = join(folder, "unresolved.rs");
if (windows) writeFileSync(unresolved, "unsafe extern \"C\" { fn tarve_link_test_missing(); }\nfn main() { unsafe { tarve_link_test_missing() } }\n");

test.skipIf(!windows)("a link that fails ends with link.exe's own exit code (1120 for LNK1120), under Bun and under Node.js", async () => {
  const runtimes = [{ name: "bun", runtime: process.execPath, script }, ...node ? [{ name: "node", runtime: node, script: await nodeScript() }] : []];
  for (const { name, runtime, script } of runtimes) {
    const { result, report } = compile(`unresolved-${name}`, { source: unresolved, runtime, script });
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain("LNK1120");
    expect(result.stderr).toContain("exit code: 1120");
    expect(readLinkReports(report)).toEqual([expect.objectContaining({ ordered: false, notice: expect.stringContaining("rust-lld failed") })]);
  }
}, 120_000);

test.skipIf(!windows)("the script links whatever path it runs under (Bun resolves a junction in its own path), and a missing script leaves the link to link.exe", () => {
  const junction = join(scratch, "core junction");
  expect(spawnSync("cmd.exe", ["/d", "/c", "mklink", "/J", junction, import.meta.dirname], { windowsHide: true }).status).toBe(0);
  try {
    const through = build("junction", { script: join(junction, "rust-link.ts") });
    expect(through).toMatchObject({ ran: true, lld: true, reports: [expect.objectContaining({ ordered: true })] });
  } finally {
    // rmdir drops the junction alone, not what it points to.
    spawnSync("cmd.exe", ["/d", "/c", "rmdir", junction], { windowsHide: true });
  }
  // The runtime says what it misses on stderr, which rustc shows as a warning; link.exe links.
  const gone = compile("gone", { script: join(folder, "no such script.ts") });
  expect(gone.result.status).toBe(0);
  expect(readFileSync(gone.out).subarray(0, 1024).includes("Rich")).toBe(true);
  expect(spawnSync(gone.out, [], { encoding: "utf8", windowsHide: true }).stdout).toBe("1\n\"x\"\n");
  expect(readLinkReports(gone.report)).toEqual([]);
}, 60_000);

test.skipIf(!windows)("Bun reads no bunfig.toml (preload) or .env (a LINK variable) of the folder rustc links in", () => {
  const crate = join(folder, "crate with bunfig");
  mkdirSync(crate, { recursive: true });
  const marker = join(crate, "preload-ran.txt");
  writeFileSync(join(crate, "pre.ts"), `require("node:fs").writeFileSync(${JSON.stringify(marker)}, "ran");\n`);
  writeFileSync(join(crate, "bunfig.toml"), "preload = [\"./pre.ts\"]\n");
  writeFileSync(join(crate, ".env"), "LINK=/tarve-link-test-option\n");
  const linked = build("bunfig", { cwd: crate });
  expect(linked).toMatchObject({ ran: true, lld: true, reports: [expect.objectContaining({ ordered: true })] });
  expect(linked.reports[0]!.notice).toBeUndefined();
  expect(existsSync(marker)).toBe(false);
}, 60_000);

test("no tarve-link.cmd under a path with a % (rust-lld cannot write there): the order is skipped, Cargo links", () => {
  expect(linkCommand(join(scratch, "50% off", "tarve"))).toBeUndefined();
  expect(existsSync(join(scratch, "50% off"))).toBe(false);
});

/** A crate whose .cargo/config.toml holds `config`, for rustLinkOrder (which reads Cargo's metadata once per crate). */
function configuredCrate(name: string, config: string): string {
  const crate = join(folder, name);
  mkdirSync(join(crate, ".cargo"), { recursive: true });
  mkdirSync(join(crate, "src"), { recursive: true });
  writeFileSync(join(crate, "Cargo.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n");
  writeFileSync(join(crate, "src/main.rs"), "fn main() {}\n");
  writeFileSync(join(crate, ".cargo", "config.toml"), config);
  return join(crate, "Cargo.toml");
}

test.skipIf(!windows)("tarve build orders only a build for x86_64-pc-windows-msvc, and not under a target folder with a %", () => {
  const env = { ...process.env, CARGO_BUILD_TARGET: undefined };
  const out = join(folder, "targets out");
  const own = configuredCrate("target dir", `[build]\ntarget-dir = "${out.replaceAll("\\", "/")}" # target = "x86_64-pc-windows-gnu"\n`);
  expect(rustLinkOrder(own, env)?.linker).toBe(join(out, "tarve", "tarve-link.cmd"));
  expect(rustLinkOrder(own, { ...env, CARGO_BUILD_TARGET: "aarch64-pc-windows-msvc" })).toBeUndefined();
  const gnu = configuredCrate("gnu", "[build]\ntarget = \"x86_64-pc-windows-gnu\"\n");
  expect(rustLinkOrder(gnu, env)).toBeUndefined();
  expect(rustLinkOrder(gnu, { ...env, CARGO_BUILD_TARGET: "x86_64-pc-windows-msvc" })).toBeDefined();
  expect(rustLinkOrder(configuredCrate("two targets", "build.target = [\"x86_64-pc-windows-msvc\", \"aarch64-pc-windows-msvc\"]\n"), env)).toBeUndefined();
  const percent = join(folder, "t 50%");
  expect(rustLinkOrder(configuredCrate("percent", `[build]\ntarget-dir = "${percent.replaceAll("\\", "/")}"\n`), env)).toBeUndefined();
  expect(existsSync(percent)).toBe(false);
});
