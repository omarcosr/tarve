import { afterAll, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { packageApp } from "./package-installer";
import { createRpm } from "./rpm-format";
import { encodePng } from "./src/png";

const root = mkdtempSync(join(tmpdir(), "tarve-rpm-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const decoder = new TextDecoder();

// ---- an RPM reader: lead, signature header, main header, payload (as rpm itself reads them) ---------

interface Header { tags: Map<number, unknown>; bytes: Uint8Array; end: number }

function readHeader(bytes: Uint8Array, at: number): Header {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  expect([...bytes.subarray(at, at + 4)]).toEqual([0x8e, 0xad, 0xe8, 0x01]);
  const count = view.getUint32(at + 8), size = view.getUint32(at + 12);
  const store = at + 16 + count * 16;
  const tags = new Map<number, unknown>();
  for (let index = 0; index < count; index++) {
    const entry = at + 16 + index * 16;
    const tag = view.getUint32(entry), type = view.getUint32(entry + 4), offset = view.getInt32(entry + 8), items = view.getUint32(entry + 12);
    const data = store + offset;
    const strings = () => {
      const out: string[] = [];
      let cursor = data;
      for (let item = 0; item < items; item++) {
        const end = bytes.indexOf(0, cursor);
        out.push(decoder.decode(bytes.subarray(cursor, end)));
        cursor = end + 1;
      }
      return out;
    };
    tags.set(tag, type === 4 ? Array.from({ length: items }, (_, item) => view.getUint32(data + item * 4))
      : type === 3 ? Array.from({ length: items }, (_, item) => view.getUint16(data + item * 2))
        : type === 6 || type === 9 ? strings()[0]
          : type === 8 ? strings()
            : bytes.subarray(data, data + items));
  }
  return { tags, bytes: bytes.subarray(at, store + size), end: store + size };
}

function readRpm(bytes: Uint8Array) {
  expect([...bytes.subarray(0, 4)]).toEqual([0xed, 0xab, 0xee, 0xdb]);
  const signature = readHeader(bytes, 96);
  const mainAt = signature.end + ((8 - (signature.end % 8)) % 8);
  const main = readHeader(bytes, mainAt);
  const payload = bytes.subarray(main.end);
  const archive = new Uint8Array(gunzipSync(payload));
  const files: { name: string; mode: number; data: Uint8Array }[] = [];
  for (let at = 0; ;) {
    const head = decoder.decode(archive.subarray(at, at + 110));
    expect(head.slice(0, 6)).toBe("070701");
    const field = (index: number) => Number.parseInt(head.slice(6 + index * 8, 14 + index * 8), 16);
    const nameSize = field(11), dataSize = field(6);
    const name = decoder.decode(archive.subarray(at + 110, at + 110 + nameSize - 1));
    const dataAt = at + 110 + nameSize + ((4 - ((110 + nameSize) % 4)) % 4);
    if (name === "TRAILER!!!") break;
    files.push({ name, mode: field(1), data: archive.subarray(dataAt, dataAt + dataSize) });
    at = dataAt + dataSize + ((4 - (dataSize % 4)) % 4);
  }
  return { signature, main, payload, files };
}

const sha256 = (data: Uint8Array) => createHash("sha256").update(data).digest("hex");

function elf(): Uint8Array {
  const bytes = new Uint8Array(5000).fill(0x41);
  bytes.set([0x7f, 0x45, 0x4c, 0x46, 2, 1, 1, 0], 0);
  new DataView(bytes.buffer).setUint16(18, 0x3e, true);
  return bytes;
}

function project(name: string, tarve: object, executable = elf()): string {
  const directory = join(root, name);
  mkdirSync(join(directory, "dist"), { recursive: true });
  writeFileSync(join(directory, "icon.png"), encodePng(new Uint8Array(64 * 64 * 4).fill(200), 64, 64));
  writeFileSync(join(directory, "package.json"), JSON.stringify({ name, version: "1.2.3-beta.1", description: "Notes app", author: "Acme Inc.", license: "MIT", homepage: "https://acme.test", tarve: { name: "Acme Notes", icon: "icon.png", appId: "Acme.Notes", ...tarve } }));
  writeFileSync(join(directory, "dist", "AcmeNotes"), executable);
  return join(directory, "dist", "AcmeNotes");
}

describe("RPM packages", () => {
  test("tarve package --format rpm: header fields, requires, files and digests rpm checks", () => {
    const exe = project("rpm-app", { linux: { requires: ["libasound.so.2()(64bit)", "glibc >= 2.31"] }, fileTypes: [{ ext: "anote", name: "Acme note" }] });
    const [artifact] = packageApp({ executable: exe, format: "rpm", requires: ["mpv-libs"], categories: "Office", mtime: 1_700_000_000 });
    expect(artifact!.path).toBe(join(root, "rpm-app", "dist", "acme-notes-1.2.3~beta.1-1.x86_64.rpm"));
    const { signature, main, payload, files } = readRpm(new Uint8Array(readFileSync(artifact!.path)));
    const tag = (id: number) => main.tags.get(id);
    expect([tag(1000), tag(1001), tag(1002), tag(1022), tag(1021)]).toEqual(["acme-notes", "1.2.3~beta.1", "1", "x86_64", "linux"]);
    expect([tag(1004), tag(1014), tag(1016), tag(1020), tag(1011)]).toEqual(["Notes app", "MIT", "Applications/Office", "https://acme.test", "Acme Inc."]);
    const requires = (tag(1049) as string[]).map((name, index) => `${name}${(tag(1050) as string[])[index] ? ` ${(tag(1048) as number[])[index]! & 0xe} ${(tag(1050) as string[])[index]}` : ""}`);
    expect(requires.filter(name => !name.startsWith("rpmlib("))).toEqual(["/bin/sh", "libasound.so.2()(64bit)", "glibc 12 2.31", "mpv-libs"]);
    // The files, with modes, a relative link and SHA-256 digests of each regular file.
    expect(files.map(file => file.name)).toEqual([
      "./usr/bin/acme-notes", "./usr/lib/acme-notes", "./usr/lib/acme-notes/AcmeNotes", "./usr/share/applications/Acme.Notes.desktop",
      "./usr/share/icons/hicolor/64x64/apps/Acme.Notes.png", "./usr/share/mime/packages/Acme.Notes.xml",
    ]);
    const exeFile = files.find(file => file.name.endsWith("/AcmeNotes"))!;
    expect(exeFile.mode).toBe(0o100755);
    expect(Buffer.from(exeFile.data).equals(Buffer.from(elf()))).toBe(true);
    expect(decoder.decode(files[0]!.data)).toBe("../lib/acme-notes/AcmeNotes");
    expect(files[0]!.mode & 0o170000).toBe(0o120000);
    const names = (tag(1117) as string[]).map((base, index) => (tag(1118) as string[])[(tag(1116) as number[])[index]!] + base);
    expect(names).toEqual(files.map(file => file.name.slice(1)));
    expect((tag(1035) as string[])[2]).toBe(sha256(elf()));
    expect(decoder.decode(files[3]!.data)).toContain("Exec=/usr/bin/acme-notes %U\n");
    expect(tag(1024)).toContain("update-mime-database");
    // The signature header holds the digests rpmkeys -K checks.
    expect(signature.tags.get(273)).toBe(sha256(main.bytes));
    expect(Buffer.from(signature.tags.get(1004) as Uint8Array).toString("hex")).toBe(createHash("md5").update(main.bytes).update(payload).digest("hex"));
    expect((tag(5092) as string[])[0]).toBe(sha256(payload));
  });

  test("rejects invalid names, versions, paths and dependencies", () => {
    const base = { name: "app", version: "1.0", release: "1", arch: "x86_64" as const, summary: "s", description: "d", license: "MIT", group: "Applications/Utility", time: 0, files: [] };
    expect(() => createRpm({ ...base, version: "1.0-2" })).toThrow("Invalid RPM version");
    expect(() => createRpm({ ...base, name: "my app" })).toThrow("Invalid RPM name");
    expect(() => createRpm({ ...base, files: [{ path: "relative/file", type: "file" }] })).toThrow("Invalid RPM file path");
    expect(() => createRpm({ ...base, files: [{ path: "/a", type: "file" }, { path: "/a", type: "file" }] })).toThrow("listed twice");
    expect(() => createRpm({ ...base, requires: ["glibc >= "] })).toThrow("Invalid RPM dependency");
  });

  test("Requires holds only what rpm takes as one capability with an optional [epoch:]version[-release]", () => {
    const base = { name: "app", version: "1.0", release: "1", arch: "x86_64" as const, summary: "s", description: "d", license: "MIT", group: "Applications/Utility", time: 0, files: [] };
    for (const accepted of ["alsa-lib", "glibc >= 2.31", "glibc>=2.31", "libasound.so.2()(64bit)", "perl(Foo::Bar) >= 1:2.0-3.fc41", "/usr/bin/mpv", "mpv-libs = 0.39~rc1^git"]) {
      expect(() => createRpm({ ...base, requires: [accepted] })).not.toThrow();
    }
    for (const refused of ["alsa-lib,glibc", "alsa-lib, glibc", "glibc\0evil", "glibc\n>= 2.31", "glibc >= 2.31\nRequires: evil", "glibc >= 2.31-1-2", "glibc >= <2", "glibc => 2", "(alsa-lib or pulseaudio-libs)", "libfoo.so()(64bit", "-glibc", "two words"]) {
      expect(() => createRpm({ ...base, requires: [refused] })).toThrow("Invalid RPM dependency");
    }
  });

  // rpm and rpmlint, where installed (Fedora, or the rpm and rpmlint packages on Debian/Ubuntu).
  const rpm = spawnSync("rpm", ["--version"], { encoding: "utf8" });
  const rpmlint = spawnSync("rpmlint", ["--version"], { encoding: "utf8" });
  // A real program (rpmlint inspects the ELF): this system's `true`.
  const toolPackage = () => packageApp({ executable: project("rpm-tools", {}, new Uint8Array(readFileSync("/usr/bin/true"))), format: "rpm", mtime: 1_700_000_000 })[0]!;
  test.skipIf(rpm.status !== 0)(`rpm reads the package and verifies its digests${rpm.status !== 0 ? " (skipped: rpm is not installed; Fedora, or apt install rpm)" : ""}`, () => {
    const artifact = toolPackage();
    const info = spawnSync("rpm", ["-qip", artifact.path], { encoding: "utf8" });
    expect(info.stdout).toMatch(/Name\s*: acme-notes\n/);
    expect(info.stdout).toMatch(/Version\s*: 1\.2\.3~beta\.1\n/);
    const database = mkdtempSync(join(root, "rpmdb-"));
    const keys = spawnSync("rpmkeys", ["--dbpath", database, "-Kv", artifact.path], { encoding: "utf8" });
    expect(keys.status).toBe(0);
    expect(keys.stdout).toContain("Header SHA256 digest: OK");
    expect(keys.stdout).toContain("Payload SHA256 digest: OK");
  }, 60_000);

  test.skipIf(rpmlint.status !== 0)(`rpmlint finds no errors but no-signature${rpmlint.status !== 0 ? " (skipped: rpmlint is not installed; dnf or apt install rpmlint)" : ""}`, () => {
    // The package is unsigned (README: the publisher runs rpmsign --addsign), and rpmlint 2.7 reports
    // no-signature even for a signed one under rpm 6, whose -Kv says "signature, key fingerprint".
    const config = join(root, "rpmlint-unsigned.toml");
    writeFileSync(config, 'Filters = [" E: no-signature$"]\n');
    const lint = spawnSync("rpmlint", ["--config", config, toolPackage().path], { encoding: "utf8" });
    expect(lint.stdout).toContain(" 0 errors,");
    expect(lint.status).toBe(0);
    // rpmlint is a Python program that loads all of its checks first.
  }, 60_000);
});
