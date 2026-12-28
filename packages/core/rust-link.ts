// The linker of Windows x64 release builds (tarve_native.dll in scripts/native.ts, Rust apps in
// rust-build.ts): rustc runs tarve-link.cmd with the MSVC linker's arguments, the .cmd runs this file
// under the JS runtime of the build. It puts first in .text the functions an app runs up to its first
// frame, so that a cold start reads fewer of its pages from the disk: the link-order keys (symbol
// names without their crate hashes, `linkOrderKey`) become the names the objects and archives of
// this link define, and rust-lld links with them as its /order. On any problem it says why in one
// line and ends non-zero, and the .cmd runs exactly the link rustc asked for (link.exe), whose exit
// code rustc then sees. Node.js and Bun alike, node: modules only, nothing imported: the .cmd runs
// this file as it is.
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, delimiter, join } from "node:path";

/**
 * A symbol name as the link-order keys hold it: a Rust (v0) name without its crate disambiguators
 * (`Cs<hash>_`), which change with the features, the rustc version and the lock file, and with its
 * back-references (`B<offset>_`), whose offsets move with them; other names as they are.
 */
export function linkOrderKey(name: string): string {
  return name.startsWith("_R") ? name.replace(/Cs[0-9A-Za-z]+_/g, "C").replace(/B[0-9A-Za-z]*_/g, "B_") : name;
}

/** The keys of a link-order file: one a line, `#` lines are comments. */
export function readLinkOrderKeys(file: string): string[] {
  return readFileSync(file, "utf8").split(/\r?\n/).map(line => line.trim()).filter(line => line && !line.startsWith("#"));
}

/**
 * The names an /order file lists for `keys` in a link that defines `defined`: every defined Rust name
 * with a key's key, in the keys' order; other keys as they are (C and C++ names carry no hash, and
 * the system libraries that define some of them are not read). `keys` and `matched` count the Rust keys.
 */
export function linkOrderNames(keys: readonly string[], defined: Iterable<string>): { names: string[]; keys: number; matched: number } {
  const byKey = new Map<string, string[]>();
  for (const name of defined) {
    const key = linkOrderKey(name);
    const names = byKey.get(key);
    if (names) names.push(name);
    else byKey.set(key, [name]);
  }
  const names = new Set<string>();
  let rust = 0, matched = 0;
  for (const key of keys) {
    if (!key.startsWith("_R")) {
      names.add(key);
      continue;
    }
    rust += 1;
    const found = byKey.get(key);
    if (!found) continue;
    matched += 1;
    for (const name of found) names.add(name);
  }
  return { names: [...names], keys: rust, matched };
}

/** The arguments of a linker command line with its response files (`@file`, as rustc writes them: UTF-16 or UTF-8, one quoted argument a line) read in. */
export function linkArguments(args: readonly string[]): string[] {
  return args.flatMap(arg => arg.startsWith("@") ? responseFile(readFileSync(arg.slice(1))) : [arg]);
}

function responseFile(bytes: Buffer): string[] {
  const text = bytes[0] === 0xff && bytes[1] === 0xfe ? bytes.toString("utf16le", 2) : bytes.toString("utf8").replace(/^\uFEFF/, "");
  const args: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    let arg = "", quoted = false, any = false;
    for (let i = 0; i < line.length; i++) {
      const c = line[i]!;
      if (c === "\\" && line[i + 1] === "\"") {
        arg += "\"";
        i += 1;
      } else if (c === "\"") {
        quoted = !quoted;
        any = true;
      } else if (!quoted && (c === " " || c === "\t")) {
        if (any || arg) args.push(arg);
        arg = "";
        any = false;
      } else {
        arg += c;
      }
    }
    if (any || arg) args.push(arg);
  }
  return args;
}

const MACHINES = new Set([0x8664, 0xaa64, 0xa641, 0x14c]);
const BIGOBJ = Buffer.from([0xc7, 0xa1, 0xba, 0xd1, 0xee, 0xba, 0xa9, 0x4b, 0xaf, 0x20, 0xfa, 0xf6, 0x6a, 0xa4, 0xdc, 0xb8]);

/** Adds to `out` the Rust (`_R`) names a COFF object or an archive of them (.rlib, .lib) defines, static ones included. */
export function definedRustSymbols(data: Buffer, out: Set<string>): Set<string> {
  if (data.toString("latin1", 0, 8) !== "!<arch>\n") {
    coffDefined(data, 0, data.length, out);
    return out;
  }
  for (let at = 8; at + 60 <= data.length;) {
    const name = data.toString("latin1", at, at + 16).trimEnd();
    let size = Number.parseInt(data.toString("latin1", at + 48, at + 58).trim(), 10);
    let start = at + 60;
    if (!Number.isFinite(size) || start + size > data.length) break;
    at = start + size + (size & 1);
    if (name.startsWith("#1/")) {
      const length = Number.parseInt(name.slice(3), 10);
      start += length;
      size -= length;
    }
    if (name !== "/" && name !== "//" && name !== "/SYM64/" && !name.startsWith("__.SYMDEF")) coffDefined(data, start, size, out);
  }
  return out;
}

function coffDefined(data: Buffer, start: number, size: number, out: Set<string>) {
  if (size < 20) return;
  let symbols: number, count: number, record: number;
  if (data.readUInt16LE(start) === 0 && data.readUInt16LE(start + 2) === 0xffff) {
    // An anonymous object: bigobj (rustc's large objects) or an import object (skipped).
    if (size < 56 || data.readUInt16LE(start + 4) < 2 || !data.subarray(start + 12, start + 28).equals(BIGOBJ)) return;
    symbols = data.readUInt32LE(start + 48);
    count = data.readUInt32LE(start + 52);
    record = 20;
  } else {
    if (!MACHINES.has(data.readUInt16LE(start))) return;
    symbols = data.readUInt32LE(start + 8);
    count = data.readUInt32LE(start + 12);
    record = 18;
  }
  const strings = start + symbols + count * record;
  if (!symbols || strings + 4 > start + size) return;
  const end = start + size;
  for (let i = 0; i < count;) {
    const at = start + symbols + i * record;
    const section = record === 20 ? data.readInt32LE(at + 12) : data.readInt16LE(at + 12);
    i += 1 + data[at + record - 1]!;
    // Rust names are longer than 8 bytes: they sit in the string table.
    if (section <= 0 || data.readUInt32LE(at) !== 0) continue;
    const from = strings + data.readUInt32LE(at + 4);
    if (from + 2 > end || data[from] !== 0x5f || data[from + 1] !== 0x52) continue;
    const to = data.indexOf(0, from);
    out.add(data.toString("latin1", from, to < 0 || to > end ? end : to));
  }
}

/** What one link through tarve-link.cmd did, a JSON line of TARVE_LINK_REPORT. */
export interface LinkReport {
  output: string;
  /** The Rust keys of the link-order file, and how many of them name a function of this link. */
  keys: number;
  matched: number;
  /** Linked by rust-lld with the order; else link.exe linked it as rustc asked, `notice` says why. */
  ordered: boolean;
  notice?: string;
}

export function readLinkReports(file: string): LinkReport[] {
  if (!existsSync(file)) return [];
  return readFileSync(file, "utf8").split(/\r?\n/).filter(Boolean).map(line => JSON.parse(line) as LinkReport);
}

/**
 * Links with rust-lld and the link order (TARVE_LINK_KEYS): 0. When the keys are missing, none of
 * them matches, or rust-lld is missing or fails, the report says why and it returns 1: tarve-link.cmd
 * then links as rustc asked (link.exe). 1 too, unreported, for a link whose output file is not named
 * TARVE_LINK_OUTPUT when that is set: build scripts and proc macros link as they would.
 */
export function link(args: readonly string[], env: NodeJS.ProcessEnv = process.env): number {
  const report: LinkReport = { output: "", keys: 0, matched: 0, ordered: false };
  let folder: string | undefined;
  try {
    const expanded = linkArguments(args);
    report.output = expanded.findLast(arg => /^[-/]out:/i.test(arg))?.slice(5) ?? "";
    if (env.TARVE_LINK_OUTPUT && basename(report.output).toLowerCase() !== env.TARVE_LINK_OUTPUT.toLowerCase()) return 1;
    const keyFile = env.TARVE_LINK_KEYS;
    if (!keyFile || !existsSync(keyFile)) throw new Error(`no link-order file${keyFile ? ` ${keyFile}` : ""}`);
    const defined = new Set<string>();
    for (const arg of expanded) {
      if (!/^[-/]/.test(arg) && /\.(o|obj|rlib|lib|a)$/i.test(arg) && existsSync(arg)) definedRustSymbols(readFileSync(arg), defined);
    }
    const order = linkOrderNames(readLinkOrderKeys(keyFile), defined);
    report.keys = order.keys;
    report.matched = order.matched;
    if (!order.matched) throw new Error(`none of the ${order.keys} keys of ${basename(keyFile)} names a function of this link`);
    const lld = onPath("rust-lld.exe", env);
    if (!lld) throw new Error("the toolchain has no rust-lld");
    folder = mkdtempSync(join(tmpdir(), "tarve-link-"));
    const orderFile = join(folder, "order.txt");
    writeFileSync(orderFile, `${order.names.join("\n")}\n`);
    const result = spawnSync(lld, ["-flavor", "link", ...args, `/order:@${orderFile}`, "/ignore:4037"], { env, maxBuffer: 1 << 30, windowsHide: true });
    if (result.status !== 0) {
      const output = `${result.stderr ?? ""}${result.stdout ?? ""}`.trim().split(/\r?\n/)[0];
      throw new Error(`rust-lld failed (${result.error?.message ?? (output || `exit ${result.status}`)})`);
    }
    process.stdout.write(result.stdout);
    process.stderr.write(result.stderr);
    report.ordered = true;
    writeReport(env, report);
    return 0;
  } catch (error) {
    report.notice = `${basename(report.output) || "the link"}: linked without its link order, ${(error as Error).message}`;
  } finally {
    if (folder) rmSync(folder, { recursive: true, force: true });
  }
  writeReport(env, report);
  return 1;
}

/** The file of that name in the first folder of PATH holding one: rustc puts the toolchain's tools (rust-lld) first. */
function onPath(file: string, env: NodeJS.ProcessEnv): string | undefined {
  for (const folder of (env.PATH ?? env.Path ?? "").split(delimiter)) {
    const path = join(folder.replaceAll("\"", ""), file);
    if (folder && existsSync(path)) return path;
  }
  return undefined;
}

function writeReport(env: NodeJS.ProcessEnv, report: LinkReport) {
  if (!env.TARVE_LINK_REPORT) {
    if (report.notice) process.stderr.write(`${report.notice}\n`);
    return;
  }
  // The report is for the build to print; the link goes on without it.
  try {
    appendFileSync(env.TARVE_LINK_REPORT, `${JSON.stringify(report)}\n`);
  } catch {}
}

/**
 * tarve-link.cmd in `folder`, written when it is not there as it should be: it runs `script` (this
 * file) under TARVE_LINK_RUNTIME, from its own folder so that Bun reads no bunfig.toml or .env of
 * the crate's (the link itself runs where rustc started it), and link.exe with rustc's arguments
 * when the script ends non-zero. Undefined under a path with a %: rust-lld cannot write there (LLVM's
 * unique temporary names take each % for a random digit).
 */
export function linkCommand(folder: string): string | undefined {
  if (folder.includes("%")) return undefined;
  const file = join(folder, "tarve-link.cmd");
  // Paths come from the environment: a .cmd file's own bytes are read in the console's code page.
  const text = [
    "@set \"TARVE_LINK_CWD=%CD%\"",
    "@pushd \"%~dp0\"",
    "@\"%TARVE_LINK_RUNTIME%\" \"%TARVE_LINK_SCRIPT%\" --tarve-link %*",
    "@if \"%ERRORLEVEL%\"==\"0\" exit /b 0",
    "@popd",
    "@link.exe %*",
    "",
  ].join("\r\n");
  if (!existsSync(file) || readFileSync(file, "latin1") !== text) {
    mkdirSync(folder, { recursive: true });
    writeFileSync(file, text);
  }
  return file;
}

/** The variables tarve-link.cmd links with: this runtime running `script`, the keys, the report file, and the one output to order (all when undefined). */
export function linkEnvironment(script: string, keys: string, report: string, output?: string): Record<string, string> {
  return {
    TARVE_LINK_RUNTIME: process.execPath,
    TARVE_LINK_SCRIPT: script,
    TARVE_LINK_KEYS: keys,
    TARVE_LINK_REPORT: report,
    ...output ? { TARVE_LINK_OUTPUT: output } : {},
  };
}

/** This script beside a module of Tarve's in `directory`: rust-link.ts in a checkout, rust-link.js in the package (dist/npm). */
export function linkScript(directory: string): string | undefined {
  return ["rust-link.ts", "rust-link.js"].map(name => join(directory, name)).find(existsSync);
}

// tarve-link.cmd runs this file with --tarve-link first; the build imports it (and bundles it into the
// CLI) without linking.
if (process.argv[2] === "--tarve-link") {
  if (process.env.TARVE_LINK_CWD) process.chdir(process.env.TARVE_LINK_CWD);
  process.exitCode = link(process.argv.slice(3));
}
