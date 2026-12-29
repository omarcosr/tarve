/**
 * Whether two benchmark executables (examples/bench/bench.tsx built by `tarve build`, Bun, Node.js
 * or txiki.js) are the same build apart from what every build changes, so that comparing their
 * performance (scripts/bench-gate.ts) cannot find anything:
 *
 *   bun scripts/bench-identity.ts work/bench-base.exe work/bench-head.exe
 *
 * The builds are not byte-reproducible. The linker stamps the native library with the link time
 * (COFF header and every debug directory entry) and a fresh PDB signature; every runtime embeds that
 * library (Node.js as is, txiki.js gzipped, Bun zstd-compressed under a content-hashed name) and
 * its SHA-256; the output's name becomes the app name, written into the version resource and the
 * app metadata in the bundle, and Bun's entry module path; a Node.js build also keeps its temporary
 * build directory. So each executable is taken apart into its runtime image, bundle and embedded
 * files, and compared with the library hashed with its link identity zeroed, and its digest, hashed
 * file name, the app name and the build directory replaced by same-length placeholders where the
 * build writes them. How each file is stored counts: the txiki.js file index (gzip flag included)
 * and a library compressed exactly as the build compresses it (a stream that decompresses alike
 * but was compressed otherwise costs differently at first open). Anything else that differs, or a
 * layout this script does not know, counts as different.
 *
 * Prints the verdict; with GITHUB_OUTPUT set, also writes `same=true|false` there, and with
 * GITHUB_STEP_SUMMARY set the verdict goes to the job summary.
 */
import { createHash } from "node:crypto";
import { appendFile, readFile } from "node:fs/promises";
import { gunzipSync } from "node:zlib";
import { TARGET_CONFIGS } from "../packages/core/targets";
import { embeddedGzip } from "../packages/core/txiki-gzip";

const nativeName = TARGET_CONFIGS["windows-x64"].nativeName;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

const view = (bytes: Uint8Array) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
const sha256 = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");
const buffer = (bytes: Uint8Array) => Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);

interface Section { name: string; header: number; virtualSize: number; virtualAddress: number; rawSize: number; pointer: number }
interface PeImage { coff: number; optional: number; directories: number; sections: Section[] }

export function peImage(bytes: Uint8Array): PeImage {
  const data = view(bytes);
  if (bytes.length < 0x40 || data.getUint16(0, true) !== 0x5a4d) throw new Error("not a PE image");
  const signature = data.getUint32(0x3c, true);
  if (data.getUint32(signature, true) !== 0x4550) throw new Error("not a PE image");
  const coff = signature + 4, optional = coff + 20;
  const optionalSize = data.getUint16(coff + 16, true);
  const directories = optional + (data.getUint16(optional, true) === 0x20b ? 112 : 96);
  const sections = Array.from({ length: data.getUint16(coff + 2, true) }, (_, index) => {
    const header = optional + optionalSize + 40 * index;
    return {
      name: decoder.decode(bytes.subarray(header, header + 8)).replace(/\0+$/, ""), header,
      virtualSize: data.getUint32(header + 8, true), virtualAddress: data.getUint32(header + 12, true),
      rawSize: data.getUint32(header + 16, true), pointer: data.getUint32(header + 20, true),
    };
  });
  return { coff, optional, directories, sections };
}

export function fileOffset(image: PeImage, rva: number): number {
  const section = image.sections.find(section => rva >= section.virtualAddress && rva < section.virtualAddress + Math.max(section.virtualSize, section.rawSize));
  if (!section) throw new Error(`RVA ${rva} lies outside every section`);
  return rva - section.virtualAddress + section.pointer;
}

/** A copy of a PE library with its link identity zeroed: the link time (COFF header, debug directory entries) and the PDB signature. */
export function maskLinkIdentity(library: Uint8Array): Uint8Array {
  const out = library.slice();
  const data = view(out);
  const image = peImage(out);
  data.setUint32(image.coff + 4, 0, true);
  const debug = data.getUint32(image.directories + 6 * 8, true), size = data.getUint32(image.directories + 6 * 8 + 4, true);
  if (debug === 0) return out;
  const start = fileOffset(image, debug);
  for (let entry = start; entry < start + size; entry += 28) {
    data.setUint32(entry + 4, 0, true);
    const pointer = data.getUint32(entry + 24, true);
    // CodeView: "RSDS", then the PDB's GUID and age.
    if (data.getUint32(entry + 12, true) === 2 && data.getUint32(pointer, true) === 0x53445352) out.fill(0, pointer + 4, pointer + 24);
  }
  return out;
}

/** `bounded`: only where no file name character follows, so a longer name that starts alike stays. */
type Substitution = [from: Uint8Array, to: Uint8Array, bounded?: boolean];
const nameCharacter = /[0-9A-Za-z._-]/;

/** Replaces, in place, every occurrence of each `from` with its `to` of the same length. */
function substitute(bytes: Uint8Array, substitutions: readonly Substitution[]): Uint8Array {
  const target = buffer(bytes);
  for (const [from, to, bounded] of substitutions) {
    if (from.length !== to.length) throw new Error("a placeholder must keep the length");
    for (let at = target.indexOf(from); at >= 0; at = target.indexOf(from, at + from.length)) {
      const after = at + from.length;
      if (!bounded || after >= target.length || !nameCharacter.test(String.fromCharCode(target[after]!))) target.set(to, at);
    }
  }
  return bytes;
}

const placeholder = (text: string) => "#".repeat(text.length);
const text = (from: string, to: string, bounded = false): Substitution => [encoder.encode(from), encoder.encode(to), bounded];

const utf16 = (value: string) => new Uint8Array(Buffer.from(value, "utf16le"));

interface VersionString { key: string; at: number; bytes: number }

/** The String values of a PE image's version resources (VS_VERSIONINFO), where they lie in the file. */
function versionStrings(exe: Uint8Array, image: PeImage): VersionString[] {
  const data = view(exe);
  const resources = data.getUint32(image.directories + 2 * 8, true);
  if (!resources) return [];
  const base = fileOffset(image, resources);
  const strings: VersionString[] = [];
  // A block: wLength, wValueLength, wType (1: text, its length in UTF-16 units), a NUL-terminated
  // UTF-16 key, the value and the child blocks, each 32-bit aligned. String blocks lie under
  // StringFileInfo and a StringTable: three levels down.
  const block = (at: number, origin: number, depth: number): number => {
    const length = data.getUint16(at, true), valueLength = data.getUint16(at + 2, true), type = data.getUint16(at + 4, true);
    if (length < 6) throw new Error("malformed version resource");
    const align = (offset: number) => origin + Math.ceil((offset - origin) / 4) * 4;
    let keyEnd = at + 6;
    while (data.getUint16(keyEnd, true) !== 0) keyEnd += 2;
    const value = align(keyEnd + 2);
    const bytes = Math.min(type === 1 ? valueLength * 2 : valueLength, Math.max(0, at + length - value));
    if (depth === 3) strings.push({ key: Buffer.from(exe.subarray(at + 6, keyEnd)).toString("utf16le"), at: value, bytes });
    let child = align(value + bytes);
    while (child < at + length) child = align(child + block(child, origin, depth + 1));
    return length;
  };
  const directory = (offset: number, level: number): void => {
    const count = data.getUint16(base + offset + 12, true) + data.getUint16(base + offset + 14, true);
    for (let index = 0; index < count; index++) {
      const entry = base + offset + 16 + 8 * index;
      // The first level is the resource type, 16 for RT_VERSION (named types have the high bit set).
      if (level === 0 && data.getUint32(entry, true) !== 16) continue;
      const target = data.getUint32(entry + 4, true);
      if (target & 0x80000000) directory(target & 0x7fffffff, level + 1);
      else {
        const at = fileOffset(image, data.getUint32(base + target, true));
        block(at, at, 0);
      }
    }
  };
  directory(0, 0);
  return strings;
}

/** The version resource strings the build writes the app name into (packages/core/windows-executable.ts; Bun's title). */
const NAME_KEYS = ["ProductName", "InternalName", "FileDescription", "OriginalFilename"];

/**
 * Masks, in place, the app name (ProductName) where the build writes it into the version resource:
 * at the start of those strings, as the whole value, with ".exe" (the file name) or before the
 * default description. Returns the name.
 */
function maskVersionName(image: Uint8Array): string | undefined {
  const strings = versionStrings(image, peImage(image));
  const value = (string: VersionString) => Buffer.from(image.subarray(string.at, string.at + string.bytes)).toString("utf16le");
  const product = strings.find(string => string.key === "ProductName");
  const name = product && value(product).replace(/\0+$/, "");
  if (!name) return undefined;
  for (const string of strings) {
    const written = value(string);
    if (NAME_KEYS.includes(string.key) && written.startsWith(name) && /^(?:(?:\.exe)?(?:\0|$)| )/.test(written.slice(name.length))) {
      image.set(utf16(placeholder(name)), string.at);
    }
  }
  return name;
}

/** The app metadata the build defines in the bundle, which starts with the app name. */
function metadataName(name: string | undefined): Substitution[] {
  return name ? [text(`{"name":"${name}",`, `{"name":"${placeholder(name)}",`)] : [];
}

/** The library's digest in the bundle, replaced by the digest of the masked library. */
function digestSubstitution(library: Uint8Array, masked: Uint8Array): Substitution {
  return text(sha256(library), sha256(masked));
}

export interface Fingerprint { runtime: "bun" | "node" | "txiki"; name: string | undefined; parts: Map<string, string> }

const TXIKI_MAGIC = "tx1k1.js";
const BLOB_MAGIC = "TARVEBLB";

/** txiki.js (packages/core/txiki-build.ts `fuse`): host image, embedded files at absolute offsets, their JSON index, bytecode, trailer. */
function txiki(exe: Uint8Array): Fingerprint | undefined {
  if (exe.length < 28 || decoder.decode(exe.subarray(exe.length - 12, exe.length - 4)) !== TXIKI_MAGIC) return undefined;
  const payload = view(exe).getUint32(exe.length - 4, true);
  if (decoder.decode(exe.subarray(payload - 8, payload)) !== BLOB_MAGIC) throw new Error("txiki.js executable without its file index");
  const indexStart = payload - 16 - view(exe).getUint32(payload - 16, true);
  const index = (JSON.parse(decoder.decode(exe.subarray(indexStart, payload - 16))) as { name: string; offset: number; length: number; gzip: boolean }[])
    .sort((a, b) => a.offset - b.offset);
  const hostEnd = index[0]?.offset ?? indexStart;
  const host = exe.slice(0, hostEnd);
  const name = maskVersionName(host);
  // The index as the runtime reads it, without the offsets (they follow the library's stored length).
  const files: object[] = [];
  let next = hostEnd;
  for (const file of index) {
    if (file.offset !== next) throw new Error("txiki.js embedded files leave a gap");
    next += file.length;
    const stored = exe.subarray(file.offset, next);
    if (file.name !== nativeName) {
      files.push({ ...file, offset: undefined, stored: sha256(stored) });
      continue;
    }
    const library = file.gzip ? new Uint8Array(gunzipSync(stored)) : stored;
    // fuse() in packages/core/txiki-build.ts gzips the library with embeddedGzip.
    if (file.gzip && !buffer(embeddedGzip(library)).equals(buffer(stored))) throw new Error(`${nativeName} is not gzipped the way txiki-build.ts gzips it`);
    const masked = maskLinkIdentity(library);
    files.push({ ...file, offset: undefined, length: undefined, sha256: sha256(masked) });
  }
  if (next !== indexStart) throw new Error("txiki.js embedded files leave a gap");
  return {
    runtime: "txiki", name,
    parts: new Map([
      ["runtime image", sha256(host)],
      ["file index", sha256(encoder.encode(JSON.stringify(files)))],
      ["bytecode", sha256(substitute(exe.slice(payload, exe.length - 12), metadataName(name)))],
    ]),
  };
}

const BUN_TRAILER = "\n---- Bun! ----\n";
/** Bun's CompiledModuleGraphFile: six string pointers (name, contents, sourcemap, bytecode, module info, bytecode origin path), then four bytes. */
const BUN_RECORD = 52;
const BUN_POINTERS = 6;
const BUN_ROOT = "B:/~BUN/root/";
/** The zstd levels Bun executables carry the library at: packages/core/build.ts NATIVE_ZSTD_LEVEL, and 19 in --trim builds of Tarve before trim became the default. */
const BUN_LIBRARY_LEVELS = [12, 19];

/**
 * Bun (`bun build --compile`): the runtime image, then a last `.bun` section holding the module
 * graph: the files' bytes, their records, an offsets block and a trailer. The compressed library
 * is cut out of the graph, its masked hash put in its place and every offset past it moved.
 */
function bun(exe: Uint8Array): Fingerprint | undefined {
  const image = peImage(exe);
  const section = image.sections.at(-1);
  if (section?.name !== ".bun") return undefined;
  if (section.pointer + section.rawSize !== exe.length) throw new Error("data after Bun's .bun section");
  const length = Number(view(exe).getBigUint64(section.pointer, true));
  const graph = exe.subarray(section.pointer + 8, section.pointer + 8 + length);
  if (exe.subarray(section.pointer + 8 + length).some(byte => byte !== 0)) throw new Error("data after Bun's module graph");
  if (decoder.decode(graph.subarray(length - BUN_TRAILER.length)) !== BUN_TRAILER) throw new Error("Bun module graph without its trailer");
  const data = view(graph);
  const offsets = length - BUN_TRAILER.length - 32;
  if (Number(data.getBigUint64(offsets, true)) !== offsets) throw new Error("unrecognized Bun module graph");
  const modulesAt = data.getUint32(offsets + 8, true), modulesLength = data.getUint32(offsets + 12, true);
  if (modulesLength % BUN_RECORD) throw new Error("unrecognized Bun module records");
  const records = Array.from({ length: modulesLength / BUN_RECORD }, (_, index) => modulesAt + BUN_RECORD * index);
  const field = (record: number, index: number) => [data.getUint32(record + 8 * index, true), data.getUint32(record + 8 * index + 4, true)] as const;
  for (const record of records) for (let index = 0; index < BUN_POINTERS; index++) {
    const [at, size] = field(record, index);
    if (at + size > offsets) throw new Error("unrecognized Bun module records");
  }
  const name = (record: number) => {
    const [at, size] = field(record, 0);
    return decoder.decode(graph.subarray(at, at + size));
  };
  if (!records.every(record => name(record).startsWith("B:/~BUN/"))) throw new Error("unrecognized Bun module records");
  const libraryName = new RegExp(`/(${nativeName.replaceAll(".", "\\.")}-([0-9a-z]+)\\.zst)$`);
  const libraryRecord = records.find(record => libraryName.test(name(record)));
  if (libraryRecord === undefined) throw new Error(`no ${nativeName} in the Bun module graph`);
  const [, fileName, hash] = libraryName.exec(name(libraryRecord))!;
  const entry = records[data.getUint32(offsets + 16, true)];
  if (entry === undefined || !name(entry).startsWith(BUN_ROOT)) throw new Error("unrecognized Bun entry module");
  const entryName = name(entry).slice(BUN_ROOT.length);
  const [cut, cutLength] = field(libraryRecord, 1);
  const stored = graph.subarray(cut, cut + cutLength);
  const library = new Uint8Array(Bun.zstdDecompressSync(stored));
  // How the stream was made, not just what it holds: one frame at the build's level.
  const level = BUN_LIBRARY_LEVELS.find(level => buffer(Bun.zstdCompressSync(library, { level })).equals(buffer(stored)));
  if (level === undefined) throw new Error(`${nativeName} is not compressed the way build.ts compresses it (one zstd frame, level ${BUN_LIBRARY_LEVELS.join(" or ")})`);
  const masked = maskLinkIdentity(library);
  const marker = createHash("sha256").update(masked).digest();
  const moved = (at: number) => at >= cut + cutLength ? at - cutLength + marker.length : at;
  const canonical = new Uint8Array(length - cutLength + marker.length);
  canonical.set(graph.subarray(0, cut));
  canonical.set(marker, cut);
  canonical.set(graph.subarray(cut + cutLength), cut + marker.length);
  const out = view(canonical);
  for (const record of records) for (let index = 0; index < BUN_POINTERS; index++) {
    const [at, size] = field(record, index);
    const position = moved(record) + 8 * index;
    out.setUint32(position, moved(at), true);
    if (record === libraryRecord && index === 1) out.setUint32(position + 4, marker.length, true);
    else out.setUint32(position + 4, size, true);
  }
  const canonicalOffsets = moved(offsets);
  out.setBigUint64(canonicalOffsets, BigInt(canonicalOffsets), true);
  out.setUint32(canonicalOffsets + 8, moved(modulesAt), true);
  out.setUint32(canonicalOffsets + 20, moved(data.getUint32(offsets + 20, true)), true);
  // The runtime image's header sizes follow the .bun section's.
  const host = exe.slice(0, section.pointer);
  const header = view(host);
  for (const at of [section.header + 8, section.header + 16, image.optional + 8, image.optional + 56, image.optional + 64]) header.setUint32(at, 0, true);
  const appName = maskVersionName(host);
  const substitutions = [
    digestSubstitution(library, masked),
    text(fileName!, fileName!.replace(hash!, placeholder(hash!))),
    // The entry module is named after the output: its path and its file URL.
    text(BUN_ROOT + entryName, BUN_ROOT + placeholder(entryName), true),
    text(`file:///B:/%7EBUN/root/${entryName}`, `file:///B:/%7EBUN/root/${placeholder(entryName)}`, true),
    ...metadataName(appName),
  ];
  return {
    runtime: "bun", name: appName,
    parts: new Map([
      ["runtime image", sha256(host)],
      ["module graph", sha256(substitute(canonical, substitutions))],
      [`embedded ${nativeName}`, sha256(masked)],
      [`${nativeName} storage`, `zstd level ${level}`],
    ]),
  };
}

/**
 * Node.js single executable: the SEA blob keeps every asset as a length-prefixed key and a
 * length-prefixed value, the library among them as is, so it is masked where it lies.
 */
function node(exe: Uint8Array): Fingerprint | undefined {
  const key = new Uint8Array(8 + nativeName.length);
  view(key).setBigUint64(0, BigInt(nativeName.length), true);
  key.set(encoder.encode(nativeName), 8);
  const at = buffer(exe).indexOf(key);
  if (at < 0) return undefined;
  if (buffer(exe).indexOf(key, at + 1) >= 0) throw new Error(`more than one ${nativeName} asset`);
  const start = at + key.length + 8;
  const library = exe.subarray(start, start + Number(view(exe).getBigUint64(at + key.length, true)));
  const masked = maskLinkIdentity(library);
  const out = exe.slice();
  out.set(masked, start);
  const name = maskVersionName(out);
  // mkdtemp's six random characters in the path of the SEA's main script (packages/core/node-build.ts).
  const directory = encoder.encode("tarve-node-build-"), script = encoder.encode("/app.mjs");
  for (let found = buffer(out).indexOf(directory); found >= 0; found = buffer(out).indexOf(directory, found + 1)) {
    const random = found + directory.length;
    if (/^[0-9A-Za-z]{6}$/.test(decoder.decode(out.subarray(random, random + 6))) && buffer(out.subarray(random + 6, random + 6 + script.length)).equals(buffer(script))) {
      out.fill(0x23, random, random + 6);
    }
  }
  return {
    runtime: "node", name,
    parts: new Map([
      ["executable", sha256(substitute(out, [digestSubstitution(library, masked), ...metadataName(name)]))],
      [`embedded ${nativeName}`, sha256(masked)],
    ]),
  };
}

/** The executable's parts, masked as the header describes. */
export function fingerprint(exe: Uint8Array): Fingerprint {
  const found = txiki(exe) ?? bun(exe) ?? node(exe);
  if (!found) throw new Error("not a Bun, Node.js or txiki.js build of a Tarve app");
  return found;
}

export interface Comparison { same: boolean; reason: string }

export function compareBuilds(base: Uint8Array, head: Uint8Array): Comparison {
  let a: Fingerprint, b: Fingerprint;
  try {
    a = fingerprint(base);
    b = fingerprint(head);
  } catch (error) {
    return { same: false, reason: `not compared: ${(error as Error).message}` };
  }
  if (a.runtime !== b.runtime) return { same: false, reason: `different runtimes: ${a.runtime} and ${b.runtime}` };
  if ((a.name ?? "").length !== (b.name ?? "").length) {
    return { same: false, reason: `the app names ${a.name} and ${b.name} differ in length, so they cannot be masked alike` };
  }
  for (const part of new Set([...a.parts.keys(), ...b.parts.keys()])) {
    if (a.parts.get(part) !== b.parts.get(part)) return { same: false, reason: `${a.runtime} builds differ in ${part}` };
  }
  return { same: true, reason: `same ${a.runtime} build apart from the library's link time and PDB signature, the app name and the build directory` };
}

export async function sameBuild(basePath: string, headPath: string): Promise<Comparison> {
  return compareBuilds(new Uint8Array(await readFile(basePath)), new Uint8Array(await readFile(headPath)));
}

if (import.meta.main) {
  const paths = process.argv.slice(2);
  if (paths.length !== 2) throw new Error("usage: bun scripts/bench-identity.ts <base.exe> <head.exe>");
  const result = await sameBuild(paths[0]!, paths[1]!);
  console.log(result.reason);
  if (process.env.GITHUB_OUTPUT) await appendFile(process.env.GITHUB_OUTPUT, `same=${result.same}\n`);
  if (process.env.GITHUB_STEP_SUMMARY) {
    await appendFile(process.env.GITHUB_STEP_SUMMARY, `## Performance\n\n${result.same ? `Not measured: ${result.reason}, so no number can differ.` : `Measured: ${result.reason}.`}\n`);
  }
}
