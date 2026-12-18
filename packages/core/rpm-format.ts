// RPM packages for `tarve package --format rpm`, in pure TypeScript: the lead, a signature
// header holding the header and payload digests, the main header (with its immutable region)
// and a gzip-compressed cpio (newc) payload, the layout rpmbuild writes for a v4 binary package.
// No rpmbuild; Node.js and Bun alike (node:crypto and node:zlib only).
import { createHash } from "node:crypto";
import { gzipSync } from "node:zlib";

export interface RpmFile {
  /** Absolute install path, e.g. `/opt/app/App`. */
  path: string;
  type: "file" | "directory" | "symlink";
  data?: Uint8Array;
  /** Permission bits; defaults to 0o644 for files and 0o755 for directories. */
  mode?: number;
  /** Symlink target. */
  target?: string;
}

export interface RpmPackage {
  name: string;
  version: string;
  release: string;
  arch: "x86_64" | "aarch64";
  summary: string;
  description: string;
  license: string;
  /** e.g. `Applications/Productivity`. */
  group: string;
  url?: string;
  vendor?: string;
  packager?: string;
  /** `name` or `name <op> version` (op: `<`, `<=`, `=`, `>=`, `>`). */
  requires?: readonly string[];
  files: readonly RpmFile[];
  /** `/bin/sh` scriptlets run after install and after removal. */
  postin?: string;
  postun?: string;
  /** One %changelog entry; `name` ends with the version-release it describes. */
  changelog?: { time: number; name: string; text: string };
  /** Seconds since the epoch: build time and file times. */
  time: number;
  buildHost?: string;
}

const encoder = new TextEncoder();

const Type = { Int16: 3, Int32: 4, String: 6, Bin: 7, StringArray: 8, I18nString: 9 } as const;
type Type = typeof Type[keyof typeof Type];

// Tags (rpmtag.h).
const HEADERSIGNATURES = 62, HEADERIMMUTABLE = 63, HEADERI18NTABLE = 100;
const SIG_SHA1 = 269, SIG_SHA256 = 273, SIG_SIZE = 1000, SIG_MD5 = 1004, SIG_PAYLOADSIZE = 1007;
const NAME = 1000, VERSION = 1001, RELEASE = 1002, SUMMARY = 1004, DESCRIPTION = 1005, BUILDTIME = 1006, BUILDHOST = 1007,
  SIZE = 1009, VENDOR = 1011, LICENSE = 1014, PACKAGER = 1015, GROUP = 1016, URL = 1020, OS = 1021, ARCH = 1022,
  POSTIN = 1024, POSTUN = 1026, FILESIZES = 1028, FILEMODES = 1030, FILERDEVS = 1033, FILEMTIMES = 1034,
  FILEDIGESTS = 1035, FILELINKTOS = 1036, FILEFLAGS = 1037, FILEUSERNAME = 1039, FILEGROUPNAME = 1040,
  SOURCERPM = 1044, FILEVERIFYFLAGS = 1045, PROVIDENAME = 1047, REQUIREFLAGS = 1048, REQUIRENAME = 1049,
  REQUIREVERSION = 1050, CHANGELOGTIME = 1080, CHANGELOGNAME = 1081, CHANGELOGTEXT = 1082, POSTINPROG = 1086, POSTUNPROG = 1088, FILEDEVICES = 1095, FILEINODES = 1096,
  FILELANGS = 1097, PROVIDEFLAGS = 1112, PROVIDEVERSION = 1113, DIRINDEXES = 1116, BASENAMES = 1117,
  DIRNAMES = 1118, PAYLOADFORMAT = 1124, PAYLOADCOMPRESSOR = 1125, PAYLOADFLAGS = 1126, FILEDIGESTALGO = 5011,
  PAYLOADDIGEST = 5092, PAYLOADDIGESTALGO = 5093;

// Dependency flags (rpmds.h).
const SENSE_LESS = 2, SENSE_GREATER = 4, SENSE_EQUAL = 8, SENSE_INTERP = 1 << 8, SENSE_SCRIPT_POST = 1 << 10,
  SENSE_SCRIPT_POSTUN = 1 << 12, SENSE_RPMLIB = 1 << 24;
const HASH_SHA256 = 8;

interface Entry { tag: number; type: Type; count: number; data: Uint8Array }

function concat(parts: readonly Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
  let offset = 0;
  for (const part of parts) { out.set(part, offset); offset += part.length; }
  return out;
}

const string = (tag: number, value: string, type: Type = Type.String): Entry =>
  ({ tag, type, count: 1, data: encoder.encode(`${value}\0`) });
const strings = (tag: number, values: readonly string[]): Entry =>
  ({ tag, type: Type.StringArray, count: values.length, data: encoder.encode(values.map(value => `${value}\0`).join("")) });
const bin = (tag: number, data: Uint8Array): Entry => ({ tag, type: Type.Bin, count: data.length, data });

function int32(tag: number, values: readonly number[]): Entry {
  const data = new Uint8Array(values.length * 4);
  const view = new DataView(data.buffer);
  values.forEach((value, index) => view.setUint32(index * 4, value >>> 0));
  return { tag, type: Type.Int32, count: values.length, data };
}

function int16(tag: number, values: readonly number[]): Entry {
  const data = new Uint8Array(values.length * 2);
  const view = new DataView(data.buffer);
  values.forEach((value, index) => view.setUint16(index * 2, value & 0xffff));
  return { tag, type: Type.Int16, count: values.length, data };
}

const ALIGN: Partial<Record<Type, number>> = { [Type.Int16]: 2, [Type.Int32]: 4 };

/**
 * A header structure (magic, index, data store) whose entries all sit in the region `regionTag`
 * opens: its index entry comes first and its trailer closes the data store, as rpm requires of
 * a package's signature and main headers.
 */
function header(regionTag: number, entries: readonly Entry[]): Uint8Array {
  const sorted = [...entries].sort((a, b) => a.tag - b.tag);
  const count = sorted.length + 1;
  const index = new Uint8Array(count * 16);
  const indexView = new DataView(index.buffer);
  const store: Uint8Array[] = [];
  let size = 0;
  sorted.forEach((entry, position) => {
    const align = ALIGN[entry.type] ?? 1;
    const pad = (align - (size % align)) % align;
    if (pad) { store.push(new Uint8Array(pad)); size += pad; }
    const at = (position + 1) * 16;
    indexView.setUint32(at, entry.tag);
    indexView.setUint32(at + 4, entry.type);
    indexView.setUint32(at + 8, size);
    indexView.setUint32(at + 12, entry.count);
    store.push(entry.data);
    size += entry.data.length;
  });
  const trailer = new Uint8Array(16);
  const trailerView = new DataView(trailer.buffer);
  trailerView.setUint32(0, regionTag);
  trailerView.setUint32(4, Type.Bin);
  trailerView.setInt32(8, -count * 16);
  trailerView.setUint32(12, 16);
  indexView.setUint32(0, regionTag);
  indexView.setUint32(4, Type.Bin);
  indexView.setUint32(8, size);
  indexView.setUint32(12, 16);
  store.push(trailer);
  size += 16;
  const intro = new Uint8Array(16);
  intro.set([0x8e, 0xad, 0xe8, 0x01]);
  new DataView(intro.buffer).setUint32(8, count);
  new DataView(intro.buffer).setUint32(12, size);
  return concat([intro, index, ...store]);
}

function hex(value: number, width = 8): string {
  return value.toString(16).padStart(width, "0");
}

/** A cpio archive in the "newc" format rpm payloads use, with `./`-prefixed names. */
function cpio(files: readonly { path: string; mode: number; data: Uint8Array; inode: number }[], time: number): Uint8Array {
  const parts: Uint8Array[] = [];
  let size = 0;
  const add = (name: string, mode: number, data: Uint8Array, inode: number, links: number) => {
    const fields = [inode, mode, 0, 0, links, time, data.length, 0, 0, 0, 0, encoder.encode(name).length + 1, 0];
    const head = encoder.encode(`070701${fields.map(field => hex(field)).join("")}${name}\0`);
    parts.push(head, new Uint8Array((4 - (head.length % 4)) % 4), data, new Uint8Array((4 - (data.length % 4)) % 4));
    size += head.length + ((4 - (head.length % 4)) % 4) + data.length + ((4 - (data.length % 4)) % 4);
  };
  for (const file of files) add(`.${file.path}`, file.mode, file.data, file.inode, (file.mode & 0o170000) === 0o040000 ? 2 : 1);
  add("TRAILER!!!", 0, new Uint8Array(0), 0, 1);
  return concat(parts);
}

/** Whether `name`'s parentheses pair up, one level deep (`libasound.so.2()(64bit)`, `perl(Foo::Bar)`). */
function pairedParentheses(name: string): boolean {
  let open = false;
  for (const char of name) {
    if (char === "(") { if (open) return false; open = true; }
    else if (char === ")") { if (!open) return false; open = false; }
  }
  return !open;
}

/**
 * `name >= 1.2` → [name, flags, version]. The name is what rpm takes as one capability (a
 * package, a file path or a capability such as `libasound.so.2()(64bit)`; no commas, spaces or
 * control characters), the version an [epoch:]version[-release].
 */
function dependency(text: string): [string, number, string] {
  const match = /^([A-Za-z0-9_/][A-Za-z0-9._+\-/():]*)(?:[ \t]*(<=|>=|<|>|=)[ \t]*((?:\d+:)?[A-Za-z0-9._+~^]+(?:-[A-Za-z0-9._+~^]+)?))?$/.exec(text.replace(/^[ \t]+|[ \t]+$/g, ""));
  if (!match || !pairedParentheses(match[1]!)) {
    throw new TypeError(`Invalid RPM dependency ${JSON.stringify(text)}: expected one "name", "name >= version" or a capability such as "libasound.so.2()(64bit)" (one per entry, no commas)`);
  }
  const flags = { "<": SENSE_LESS, "<=": SENSE_LESS | SENSE_EQUAL, "=": SENSE_EQUAL, ">=": SENSE_GREATER | SENSE_EQUAL, ">": SENSE_GREATER }[match[2] ?? ""] ?? 0;
  return [match[1]!, flags, match[3] ?? ""];
}

/** Writes a binary RPM package of `pkg`'s files. */
export function createRpm(pkg: RpmPackage): Uint8Array {
  for (const [field, value] of [["name", pkg.name], ["version", pkg.version], ["release", pkg.release]] as const) {
    if (!/^[A-Za-z0-9._+~^-]+$/.test(value) || (field !== "name" && value.includes("-"))) throw new TypeError(`Invalid RPM ${field}: ${JSON.stringify(value)}`);
  }
  const files = [...pkg.files].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  const seen = new Set<string>();
  const entries = files.map((file, index) => {
    if (!file.path.startsWith("/") || file.path.endsWith("/") || file.path.includes("//")) throw new TypeError(`Invalid RPM file path: ${file.path}`);
    if (seen.has(file.path)) throw new TypeError(`RPM file listed twice: ${file.path}`);
    seen.add(file.path);
    const kind = file.type === "directory" ? 0o040000 : file.type === "symlink" ? 0o120000 : 0o100000;
    const permissions = file.mode ?? (file.type === "directory" ? 0o755 : file.type === "symlink" ? 0o777 : 0o644);
    const data = file.type === "file" ? file.data ?? new Uint8Array(0) : file.type === "symlink" ? encoder.encode(file.target ?? "") : new Uint8Array(0);
    if (file.type === "symlink" && !file.target) throw new TypeError(`RPM symlink without a target: ${file.path}`);
    const slash = file.path.lastIndexOf("/");
    return {
      ...file, mode: kind | permissions, data, inode: index + 1,
      directory: file.path.slice(0, slash + 1), base: file.path.slice(slash + 1),
      digest: file.type === "file" ? createHash("sha256").update(data).digest("hex") : "",
      size: file.type === "directory" ? 4096 : data.length,
    };
  });
  const archive = cpio(entries, pkg.time);
  const payload = gzipSync(archive, { level: 9 });
  const directories = [...new Set(entries.map(entry => entry.directory))];
  const evr = `${pkg.version}-${pkg.release}`;
  const scripts = (pkg.postin ? SENSE_SCRIPT_POST : 0) | (pkg.postun ? SENSE_SCRIPT_POSTUN : 0);
  const requires: [string, number, string][] = [
    ...(scripts ? [["/bin/sh", SENSE_INTERP | scripts, ""] as [string, number, string]] : []),
    ...(pkg.requires ?? []).map(dependency),
    ["rpmlib(CompressedFileNames)", SENSE_RPMLIB | SENSE_LESS | SENSE_EQUAL, "3.0.4-1"],
    ["rpmlib(FileDigests)", SENSE_RPMLIB | SENSE_LESS | SENSE_EQUAL, "4.6.0-1"],
    ["rpmlib(PayloadFilesHavePrefix)", SENSE_RPMLIB | SENSE_LESS | SENSE_EQUAL, "4.0-1"],
  ];
  const isa = pkg.arch === "x86_64" ? "x86-64" : "aarch-64";
  const main = header(HEADERIMMUTABLE, [
    strings(HEADERI18NTABLE, ["C"]),
    string(NAME, pkg.name), string(VERSION, pkg.version), string(RELEASE, pkg.release),
    string(SUMMARY, pkg.summary, Type.I18nString), string(DESCRIPTION, pkg.description, Type.I18nString),
    int32(BUILDTIME, [pkg.time]), string(BUILDHOST, pkg.buildHost ?? "localhost"),
    int32(SIZE, [entries.reduce((total, entry) => total + (entry.type === "file" ? entry.size : 0), 0)]),
    ...(pkg.vendor ? [string(VENDOR, pkg.vendor)] : []),
    string(LICENSE, pkg.license),
    ...(pkg.packager ? [string(PACKAGER, pkg.packager)] : []),
    string(GROUP, pkg.group, Type.I18nString),
    ...(pkg.url ? [string(URL, pkg.url)] : []),
    string(OS, "linux"), string(ARCH, pkg.arch),
    ...(pkg.postin ? [string(POSTIN, pkg.postin), string(POSTINPROG, "/bin/sh")] : []),
    ...(pkg.postun ? [string(POSTUN, pkg.postun), string(POSTUNPROG, "/bin/sh")] : []),
    int32(FILESIZES, entries.map(entry => entry.size)),
    int16(FILEMODES, entries.map(entry => entry.mode)),
    int16(FILERDEVS, entries.map(() => 0)),
    int32(FILEMTIMES, entries.map(() => pkg.time)),
    strings(FILEDIGESTS, entries.map(entry => entry.digest)),
    strings(FILELINKTOS, entries.map(entry => entry.type === "symlink" ? entry.target! : "")),
    int32(FILEFLAGS, entries.map(() => 0)),
    strings(FILEUSERNAME, entries.map(() => "root")),
    strings(FILEGROUPNAME, entries.map(() => "root")),
    // Its presence marks a binary package.
    string(SOURCERPM, `${pkg.name}-${evr}.src.rpm`),
    int32(FILEVERIFYFLAGS, entries.map(() => 0xffffffff)),
    strings(PROVIDENAME, [pkg.name, `${pkg.name}(${isa})`]),
    int32(PROVIDEFLAGS, [SENSE_EQUAL, SENSE_EQUAL]),
    strings(PROVIDEVERSION, [evr, evr]),
    strings(REQUIRENAME, requires.map(([name]) => name)),
    int32(REQUIREFLAGS, requires.map(([, flags]) => flags)),
    strings(REQUIREVERSION, requires.map(([, , version]) => version)),
    ...(pkg.changelog ? [
      int32(CHANGELOGTIME, [pkg.changelog.time]), strings(CHANGELOGNAME, [pkg.changelog.name]), strings(CHANGELOGTEXT, [pkg.changelog.text]),
    ] : []),
    int32(FILEDEVICES, entries.map(() => 1)),
    int32(FILEINODES, entries.map(entry => entry.inode)),
    strings(FILELANGS, entries.map(() => "")),
    int32(DIRINDEXES, entries.map(entry => directories.indexOf(entry.directory))),
    strings(BASENAMES, entries.map(entry => entry.base)),
    strings(DIRNAMES, directories),
    string(PAYLOADFORMAT, "cpio"), string(PAYLOADCOMPRESSOR, "gzip"), string(PAYLOADFLAGS, "9"),
    int32(FILEDIGESTALGO, [HASH_SHA256]),
    strings(PAYLOADDIGEST, [createHash("sha256").update(payload).digest("hex")]),
    int32(PAYLOADDIGESTALGO, [HASH_SHA256]),
  ]);
  const signature = header(HEADERSIGNATURES, [
    string(SIG_SHA1, createHash("sha1").update(main).digest("hex")),
    string(SIG_SHA256, createHash("sha256").update(main).digest("hex")),
    int32(SIG_SIZE, [main.length + payload.length]),
    bin(SIG_MD5, new Uint8Array(createHash("md5").update(main).update(payload).digest())),
    int32(SIG_PAYLOADSIZE, [archive.length]),
  ]);
  const lead = new Uint8Array(96);
  const leadView = new DataView(lead.buffer);
  lead.set([0xed, 0xab, 0xee, 0xdb, 3, 0]);
  leadView.setUint16(6, 0);
  leadView.setUint16(8, pkg.arch === "x86_64" ? 1 : 19);
  lead.set(encoder.encode(`${pkg.name}-${evr}`).subarray(0, 65), 10);
  leadView.setUint16(76, 1);
  leadView.setUint16(78, 5);
  return concat([lead, signature, new Uint8Array((8 - (signature.length % 8)) % 8), main, payload]);
}
