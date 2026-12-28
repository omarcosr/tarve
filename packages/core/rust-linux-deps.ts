// The system libraries a Rust app's Linux executable links to, read from its ELF dynamic section
// (DT_NEEDED and the symbol versions it needs, DT_VERNEED), as the dependencies its .deb and .rpm
// declare. A Rust app carries the Tarve runtime inside its executable, so these entries are all it
// needs from the system (a JavaScript or Go app loads a separate runtime library instead).

/** A library the executable names in DT_NEEDED, with the symbol versions it uses from it. */
export interface NeededLibrary {
  soname: string;
  versions: string[];
}

const PT_LOAD = 1;
const PT_DYNAMIC = 2;
const DT_NULL = 0n;
const DT_NEEDED = 1n;
const DT_STRTAB = 5n;
const DT_STRSZ = 10n;
const DT_VERNEED = 0x6ffffffen;
const DT_VERNEEDNUM = 0x6fffffffn;

/** DT_NEEDED of a 64-bit little-endian ELF executable, in order, with its DT_VERNEED versions. */
export function elfNeededLibraries(bytes: Uint8Array): NeededLibrary[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (bytes.length < 64 || bytes[0] !== 0x7f || bytes[1] !== 0x45 || bytes[2] !== 0x4c || bytes[3] !== 0x46) throw new Error("Not an ELF executable");
  if (bytes[4] !== 2 || bytes[5] !== 1) throw new Error("Only 64-bit little-endian ELF executables are supported");
  const phoff = Number(view.getBigUint64(0x20, true));
  const phentsize = view.getUint16(0x36, true);
  const phnum = view.getUint16(0x38, true);
  const loads: { vaddr: number; offset: number; size: number }[] = [];
  let dynamic: { offset: number; size: number } | undefined;
  for (let index = 0; index < phnum; index++) {
    const at = phoff + index * phentsize;
    const type = view.getUint32(at, true);
    const offset = Number(view.getBigUint64(at + 8, true));
    const vaddr = Number(view.getBigUint64(at + 16, true));
    const size = Number(view.getBigUint64(at + 32, true));
    if (type === PT_LOAD) loads.push({ vaddr, offset, size });
    else if (type === PT_DYNAMIC) dynamic = { offset, size };
  }
  // A static executable has no dynamic section: it needs nothing.
  if (!dynamic) return [];
  const fileOffset = (address: number): number => {
    const load = loads.find(segment => address >= segment.vaddr && address < segment.vaddr + segment.size);
    if (!load) throw new Error(`ELF address 0x${address.toString(16)} is outside the file`);
    return address - load.vaddr + load.offset;
  };
  const needed: bigint[] = [];
  let strtab: number | undefined;
  let strsz = 0;
  let verneed: number | undefined;
  let verneedCount = 0;
  for (let at = dynamic.offset; at + 16 <= dynamic.offset + dynamic.size; at += 16) {
    const tag = view.getBigInt64(at, true);
    const value = view.getBigUint64(at + 8, true);
    if (tag === DT_NULL) break;
    if (tag === DT_NEEDED) needed.push(value);
    else if (tag === DT_STRTAB) strtab = fileOffset(Number(value));
    else if (tag === DT_STRSZ) strsz = Number(value);
    else if (tag === DT_VERNEED) verneed = Number(value);
    else if (tag === DT_VERNEEDNUM) verneedCount = Number(value);
  }
  if (strtab === undefined) throw new Error("ELF dynamic section without a string table");
  const decoder = new TextDecoder();
  const string = (offset: number): string => {
    if (offset >= strsz) throw new Error("ELF string offset outside the string table");
    const start = strtab! + offset;
    const end = bytes.indexOf(0, start);
    return decoder.decode(bytes.subarray(start, end));
  };
  const libraries = needed.map(offset => ({ soname: string(Number(offset)), versions: [] as string[] }));
  if (verneed !== undefined) {
    let at = fileOffset(verneed);
    for (let entry = 0; entry < verneedCount; entry++) {
      const count = view.getUint16(at + 2, true);
      const file = string(view.getUint32(at + 4, true));
      let aux = at + view.getUint32(at + 8, true);
      const library = libraries.find(item => item.soname === file);
      for (let index = 0; index < count; index++) {
        const name = string(view.getUint32(aux + 8, true));
        if (library && !library.versions.includes(name)) library.versions.push(name);
        aux += view.getUint32(aux + 12, true);
      }
      const next = view.getUint32(at + 12, true);
      if (next === 0) break;
      at += next;
    }
  }
  return libraries;
}

// glibc's libraries: Debian's libc6 ships them all, at the upstream version of their GLIBC_ symbol versions.
const GLIBC = new Set(["libc.so.6", "libm.so.6", "libdl.so.2", "libpthread.so.0", "librt.so.1", "libutil.so.1", "ld-linux-x86-64.so.2", "ld-linux-aarch64.so.1"]);

// The Debian packages of the other sonames a Tarve app's executable can link to (the runtime's own
// NEEDED entries and the libraries they pull in); a package renamed by the time_t transition
// (Debian 13, Ubuntu 24.04) with its older name as the alternative.
const DEBIAN_PACKAGES: Readonly<Record<string, string>> = {
  "libgcc_s.so.1": "libgcc-s1 | libgcc1",
  "libstdc++.so.6": "libstdc++6",
  "libfontconfig.so.1": "libfontconfig1",
  "libfreetype.so.6": "libfreetype6",
  "libasound.so.2": "libasound2t64 | libasound2",
  "libexpat.so.1": "libexpat1",
  "libz.so.1": "zlib1g",
  "libbz2.so.1.0": "libbz2-1.0",
  "libpng16.so.16": "libpng16-16t64 | libpng16-16",
  "libbrotlidec.so.1": "libbrotli1",
  "libbrotlicommon.so.1": "libbrotli1",
};

function glibcVersion(name: string): number[] | undefined {
  const match = /^GLIBC_(\d+(?:\.\d+)*)$/.exec(name);
  return match ? match[1]!.split(".").map(Number) : undefined;
}

function compareParts(left: readonly number[], right: readonly number[]): number {
  for (let index = 0; index < Math.max(left.length, right.length); index++) {
    const difference = (left[index] ?? 0) - (right[index] ?? 0);
    if (difference) return difference;
  }
  return 0;
}

/**
 * The Debian `Depends` relations of these libraries, as dpkg-shlibdeps would write them: libc6 at
 * the newest GLIBC_ version the executable uses, a package per other soname. `unknown`: sonames
 * with no package here (the app's own native dependencies), to be declared in tarve.linux.depends.
 */
export function debianRelations(libraries: readonly NeededLibrary[]): { relations: string[]; unknown: string[] } {
  const relations: string[] = [];
  const unknown: string[] = [];
  let glibc: number[] | undefined;
  for (const library of libraries) {
    if (GLIBC.has(library.soname)) {
      for (const version of library.versions.map(glibcVersion)) {
        if (version && (!glibc || compareParts(version, glibc) > 0)) glibc = version;
      }
      if (!relations.includes("libc6")) relations.push("libc6");
      continue;
    }
    const relation = DEBIAN_PACKAGES[library.soname];
    if (relation === undefined) unknown.push(library.soname);
    else if (!relations.includes(relation)) relations.push(relation);
  }
  const libc = relations.indexOf("libc6");
  if (libc >= 0 && glibc) relations[libc] = `libc6 (>= ${glibc.join(".")})`;
  return { relations, unknown };
}

/** The RPM `Requires` of these libraries, as rpmbuild generates them from an ELF: `soname()(64bit)` and `soname(VERSION)(64bit)`. */
export function rpmCapabilities(libraries: readonly NeededLibrary[]): string[] {
  return libraries.flatMap(library => [
    `${library.soname}()(64bit)`,
    ...library.versions.filter(version => version !== "GLIBC_PRIVATE").map(version => `${library.soname}(${version})(64bit)`),
  ]);
}
