import { afterAll, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { packageApp } from "./package-installer";
import { debianRelations, elfNeededLibraries, rpmCapabilities } from "./rust-linux-deps";

const root = mkdtempSync(join(tmpdir(), "tarve-rust-linux-deps-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const hasCargo = spawnSync("cargo", ["--version"], { stdio: "ignore" }).status === 0;
const BASE = 0x400000;

/** A 64-bit ELF executable whose dynamic section names `needed`, each with its symbol versions (DT_VERNEED). */
function elf(needed: readonly [soname: string, versions: readonly string[]][]): Uint8Array {
  const names: string[] = [];
  const strings = ["\0"];
  const offset = (name: string) => {
    if (!names.includes(name)) { names.push(name); strings.push(`${name}\0`); }
    return strings.slice(0, strings.indexOf(`${name}\0`)).join("").length;
  };
  for (const [soname, versions] of needed) { offset(soname); for (const version of versions) offset(version); }
  const strtab = Buffer.from(strings.join(""), "latin1");
  const versioned = needed.filter(([, versions]) => versions.length);
  const verneed: Buffer[] = versioned.map(([soname, versions], index) => {
    const entry = Buffer.alloc(16 + versions.length * 16);
    entry.writeUInt16LE(1, 0);
    entry.writeUInt16LE(versions.length, 2);
    entry.writeUInt32LE(offset(soname), 4);
    entry.writeUInt32LE(16, 8);
    entry.writeUInt32LE(index === versioned.length - 1 ? 0 : entry.length, 12);
    versions.forEach((version, at) => {
      const aux = 16 + at * 16;
      entry.writeUInt32LE(offset(version), aux + 8);
      entry.writeUInt32LE(at === versions.length - 1 ? 0 : 16, aux + 12);
    });
    return entry;
  });
  const strtabAt = 64 + 2 * 56;
  const verneedAt = strtabAt + strtab.length;
  const verneedBytes = Buffer.concat(verneed);
  const dynamicAt = verneedAt + verneedBytes.length;
  const entries: [number | bigint, number][] = [
    ...needed.map(([soname]) => [1, offset(soname)] as [number, number]),
    [5, BASE + strtabAt], [10, strtab.length],
    ...versioned.length ? [[0x6ffffffe, BASE + verneedAt], [0x6fffffff, versioned.length]] as [number, number][] : [],
    [0, 0],
  ];
  const dynamic = Buffer.alloc(entries.length * 16);
  entries.forEach(([tag, value], index) => { dynamic.writeBigInt64LE(BigInt(tag), index * 16); dynamic.writeBigUInt64LE(BigInt(value), index * 16 + 8); });
  const total = dynamicAt + dynamic.length;
  const header = Buffer.alloc(64 + 2 * 56);
  header.set([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1], 0);
  header.writeUInt16LE(2, 16);
  header.writeUInt16LE(0x3e, 18);
  header.writeBigUInt64LE(64n, 0x20);
  header.writeUInt16LE(56, 0x36);
  header.writeUInt16LE(2, 0x38);
  const program = (at: number, type: number, offset: number, vaddr: number, size: number) => {
    header.writeUInt32LE(type, at);
    header.writeBigUInt64LE(BigInt(offset), at + 8);
    header.writeBigUInt64LE(BigInt(vaddr), at + 16);
    header.writeBigUInt64LE(BigInt(size), at + 32);
    header.writeBigUInt64LE(BigInt(size), at + 40);
  };
  program(64, 1, 0, BASE, total);
  program(120, 2, dynamicAt, BASE + dynamicAt, dynamic.length);
  return new Uint8Array(Buffer.concat([header, strtab, verneedBytes, dynamic]));
}

// What the counter template's release build for linux-x64 names (readelf -d / -V of it).
const COUNTER: [string, string[]][] = [
  ["libfontconfig.so.1", []],
  ["libgcc_s.so.1", ["GCC_3.0", "GCC_3.3", "GCC_4.2.0"]],
  ["libm.so.6", ["GLIBC_2.2.5", "GLIBC_2.29", "GLIBC_2.35"]],
  ["libc.so.6", ["GLIBC_2.2.5", "GLIBC_2.9", "GLIBC_2.34", "GLIBC_2.17", "GLIBC_PRIVATE"]],
  ["ld-linux-x86-64.so.2", ["GLIBC_2.3"]],
];

describe("a Rust app's Linux executable", () => {
  test("names its libraries and their symbol versions in its dynamic section", () => {
    expect(elfNeededLibraries(elf(COUNTER))).toEqual(COUNTER.map(([soname, versions]) => ({ soname, versions })));
    // A static executable needs nothing from the system.
    const fixed = elf([]).slice();
    new DataView(fixed.buffer).setUint32(120, 6, true);
    expect(elfNeededLibraries(fixed)).toEqual([]);
    expect(() => elfNeededLibraries(new TextEncoder().encode("MZ not an ELF".padEnd(64)))).toThrow("Not an ELF executable");
  });

  test("is declared to dpkg as libc6 at its newest GLIBC_ version and a package per other library; to RPM by soname", () => {
    const libraries = elfNeededLibraries(elf([...COUNTER, ["libasound.so.2", ["ALSA_0.9.0rc4"]], ["libmpv.so.2", []]]));
    expect(debianRelations(libraries)).toEqual({
      relations: ["libfontconfig1", "libgcc-s1 | libgcc1", "libc6 (>= 2.35)", "libasound2t64 | libasound2"],
      unknown: ["libmpv.so.2"],
    });
    expect(rpmCapabilities(libraries.slice(0, 2))).toEqual([
      "libfontconfig.so.1()(64bit)",
      "libgcc_s.so.1()(64bit)", "libgcc_s.so.1(GCC_3.0)(64bit)", "libgcc_s.so.1(GCC_3.3)(64bit)", "libgcc_s.so.1(GCC_4.2.0)(64bit)",
    ]);
    expect(rpmCapabilities(libraries)).not.toContain("libc.so.6(GLIBC_PRIVATE)(64bit)");
  });
});

/** The `control` file of a .deb (ar members: debian-binary, control.tar.gz, data.tar.gz). */
function debControl(path: string): string {
  const bytes = readFileSync(path);
  let at = 8;
  while (at < bytes.length) {
    const name = bytes.toString("latin1", at, at + 16).trim();
    const size = Number(bytes.toString("latin1", at + 48, at + 58).trim());
    if (name.startsWith("control.tar.gz")) {
      const tar = gunzipSync(bytes.subarray(at + 60, at + 60 + size));
      for (let entry = 0; entry + 512 <= tar.length;) {
        const file = tar.toString("utf8", entry, entry + 100).replace(/\0.*$/s, "");
        const length = parseInt(tar.toString("latin1", entry + 124, entry + 136).trim() || "0", 8);
        if (file === "./control") return tar.toString("utf8", entry + 512, entry + 512 + length);
        entry += 512 + Math.ceil(length / 512) * 512;
      }
    }
    at += 60 + size + (size % 2);
  }
  throw new Error(`${path} has no control file`);
}

describe.skipIf(!hasCargo)("tarve package of a Rust app for Linux", () => {
  test("the .deb depends on and the .rpm requires what the executable links to, then what Cargo.toml declares", () => {
    mkdirSync(join(root, "tarve", "src"), { recursive: true });
    writeFileSync(join(root, "tarve", "Cargo.toml"), '[package]\nname = "tarve"\nversion = "0.1.0"\nedition = "2024"\n');
    writeFileSync(join(root, "tarve", "src", "lib.rs"), "");
    const app = join(root, "counter");
    mkdirSync(join(app, "src"), { recursive: true });
    writeFileSync(join(app, "src", "main.rs"), "fn main() {}\n");
    writeFileSync(join(app, "Cargo.toml"), [
      '[package]\nname = "counter"\nversion = "1.2.0"\nedition = "2024"',
      '[package.metadata.tarve.linux]\ndepends = ["libmpv2"]\nrequires = ["mpv-libs"]',
      '[dependencies]\ntarve = { path = "../tarve" }\n[workspace]\n',
    ].join("\n"));
    const executable = join(root, "counter-linux");
    writeFileSync(executable, elf([...COUNTER, ["libmpv.so.2", []]]));
    const [deb, rpm] = packageApp({ executable, entrypoint: app, format: ["deb", "rpm"], outDir: join(root, "out"), mtime: 1_700_000_000 });
    expect(debControl(deb!.path)).toContain("Depends: libfontconfig1, libgcc-s1 | libgcc1, libc6 (>= 2.35), libmpv2\n");
    expect(deb!.note).toContain("no Debian package known for libmpv.so.2: declare it in tarve.linux.depends");
    const header = readFileSync(rpm!.path).toString("latin1");
    for (const capability of ["libfontconfig.so.1()(64bit)", "libc.so.6(GLIBC_2.34)(64bit)", "libmpv.so.2()(64bit)", "mpv-libs"]) expect(header).toContain(`${capability}\0`);
    // A JavaScript app's executable is not read: its runtime library is not among its entries.
    const js = packageApp({ executable, format: "deb", outDir: join(root, "js"), version: "1.0.0", name: "js", mtime: 1_700_000_000 });
    expect(debControl(js[0]!.path)).not.toContain("Depends:");
  }, 60_000);
});
