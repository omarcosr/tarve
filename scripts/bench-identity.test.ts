import { describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { fuse } from "../packages/core/txiki-build";
import { compareBuilds, maskLinkIdentity } from "./bench-identity";

const encoder = new TextEncoder();
const utf16 = (text: string) => new Uint8Array(Buffer.from(text, "utf16le"));
const sha256 = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");
const u64 = (value: number) => { const out = new Uint8Array(8); new DataView(out.buffer).setBigUint64(0, BigInt(value), true); return out; };
function concat(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
  let at = 0;
  for (const part of parts) { out.set(part, at); at += part.length; }
  return out;
}

const DATA_START = 0x200;
/** A PE32+ image: sections from file offset 0x200, each at an RVA equal to its file offset. */
function peImage(sections: { name: string; data: Uint8Array }[], timestamp = 0, debug?: { rva: number; size: number }, resources?: { rva: number; size: number }): Uint8Array {
  const align = (size: number) => Math.ceil(size / 0x200) * 0x200;
  const total = sections.reduce((at, section) => at + align(section.data.length), DATA_START);
  const out = new Uint8Array(total);
  const data = new DataView(out.buffer);
  data.setUint16(0, 0x5a4d, true);
  data.setUint32(0x3c, 0x40, true);
  data.setUint32(0x40, 0x4550, true);
  const coff = 0x44, optional = coff + 20;
  data.setUint16(coff, 0x8664, true);
  data.setUint16(coff + 2, sections.length, true);
  data.setUint32(coff + 4, timestamp, true);
  data.setUint16(coff + 16, 240, true);
  data.setUint16(optional, 0x20b, true);
  data.setUint32(optional + 8, total, true);
  data.setUint32(optional + 56, total, true);
  data.setUint32(optional + 64, total ^ 0x5a5a, true);
  data.setUint32(optional + 108, 16, true);
  if (debug) { data.setUint32(optional + 112 + 48, debug.rva, true); data.setUint32(optional + 112 + 52, debug.size, true); }
  if (resources) { data.setUint32(optional + 112 + 16, resources.rva, true); data.setUint32(optional + 112 + 20, resources.size, true); }
  let pointer = DATA_START;
  sections.forEach((section, index) => {
    const header = optional + 240 + 40 * index;
    out.set(encoder.encode(section.name), header);
    data.setUint32(header + 8, section.data.length, true);
    data.setUint32(header + 12, pointer, true);
    data.setUint32(header + 16, align(section.data.length), true);
    data.setUint32(header + 20, pointer, true);
    out.set(section.data, pointer);
    pointer += align(section.data.length);
  });
  return out;
}

/** A native library as the linker writes it: code, then a debug directory (CodeView, VC feature) stamped with the link. */
function library(link: { time: number; guid: number; age: number }, code = "native code"): Uint8Array {
  const body = encoder.encode(code.padEnd(64, "."));
  const directory = DATA_START + 64, codeView = directory + 56, feature = codeView + 41;
  const section = new Uint8Array(64 + 56 + 41 + 20);
  section.set(body);
  const view = new DataView(section.buffer);
  for (const [entry, type, size, pointer] of [[0, 2, 41, codeView], [28, 12, 20, feature]] as const) {
    view.setUint32(64 + entry + 4, link.time, true);
    view.setUint32(64 + entry + 12, type, true);
    view.setUint32(64 + entry + 16, size, true);
    view.setUint32(64 + entry + 20, pointer, true);
    view.setUint32(64 + entry + 24, pointer, true);
  }
  section.set(encoder.encode("RSDS"), 120);
  section.fill(link.guid, 124, 140);
  view.setUint32(140, link.age, true);
  section.set(encoder.encode("tarve_native.pdb\0"), 144);
  section.set(encoder.encode("feature counts......"), 161);
  return peImage([{ name: ".rdata", data: section }], link.time, { rva: directory, size: 56 });
}

const linkA = { time: 0x6b0e41d9, guid: 0x11, age: 1 }, linkB = { time: 0x6b0e4281, guid: 0x22, age: 2 };

describe("maskLinkIdentity", () => {
  test("two links of the same code differ only in what the mask zeroes", () => {
    const a = library(linkA), b = library(linkB);
    expect(sha256(a)).not.toBe(sha256(b));
    expect(sha256(maskLinkIdentity(a))).toBe(sha256(maskLinkIdentity(b)));
    expect(sha256(maskLinkIdentity(library(linkA, "other code")))).not.toBe(sha256(maskLinkIdentity(a)));
  });
});

/** A resource section (at `rva`) holding one version resource with the strings the build writes. */
function versionResource(rva: number, name: string): Uint8Array {
  const pad = (bytes: Uint8Array) => concat(bytes, new Uint8Array((4 - bytes.length % 4) % 4));
  const block = (key: string, value: string | Uint8Array | undefined, children: Uint8Array[] = []) => {
    const text = typeof value === "string";
    const valueBytes = value === undefined ? new Uint8Array() : text ? utf16(`${value}\0`) : value;
    const out = concat(pad(concat(new Uint8Array(6), utf16(`${key}\0`))), pad(valueBytes), ...children.map(pad));
    const view = new DataView(out.buffer);
    view.setUint16(0, out.length, true);
    view.setUint16(2, text ? valueBytes.length / 2 : valueBytes.length, true);
    view.setUint16(4, text || value === undefined ? 1 : 0, true);
    return out;
  };
  const strings = { ProductName: name, FileDescription: `${name} — native Tarve application`, InternalName: name, OriginalFilename: `${name}.exe`, FileVersion: "0.14.0.0" };
  const blob = block("VS_VERSION_INFO", new Uint8Array(52), [
    block("StringFileInfo", undefined, [block("040904B0", undefined, Object.entries(strings).map(([key, value]) => block(key, value)))]),
  ]);
  const out = new Uint8Array(88 + blob.length);
  const view = new DataView(out.buffer);
  // Type 16 (RT_VERSION) → id 1 → language 1033 → data entry → the blob.
  for (const [directory, id, target] of [[0, 16, 0x80000000 | 24], [24, 1, 0x80000000 | 48], [48, 1033, 72]] as const) {
    view.setUint16(directory + 14, 1, true);
    view.setUint32(directory + 16, id, true);
    view.setUint32(directory + 20, target, true);
  }
  view.setUint32(72, rva + 88, true);
  view.setUint32(76, blob.length, true);
  out.set(blob, 88);
  return out;
}

/** A Windows executable whose first section is its version resource, then `sections`. */
function branded(name: string, sections: { name: string; data: Uint8Array }[]): Uint8Array {
  const resources = versionResource(DATA_START, name);
  return peImage([{ name: ".rsrc", data: resources }, ...sections], 0, undefined, { rva: DATA_START, size: resources.length });
}

const metadata = (name: string) => `{"name":"${name}","version":"0.14.0","packaged":true}`;

/** One runtime's build: `name` is the output's name, `app` the bundle's own code. */
interface Builder { runtime: string; build(name: string, link: typeof linkA, options?: { code?: string; app?: string; compress?: (dll: Uint8Array) => Uint8Array }): Uint8Array }

const txiki: Builder = {
  runtime: "txiki",
  build: (name, link, { code = "native code", app = "app" } = {}) => fuse(
    branded(name, [{ name: ".text", data: encoder.encode("tjs host") }]),
    [{ name: "tarve_native.dll", data: library(link, code), gzip: true }, { name: "abc-icon.png", data: encoder.encode("png"), gzip: false }],
    encoder.encode(`bytecode: ${app}; ${metadata(name)}`),
  ),
};

const directories = new Map<string, string>([["bench-base", "AbC123"], ["bench-head", "xYz789"]]);
const node: Builder = {
  runtime: "node",
  build: (name, link, { code = "native code", app = "app" } = {}) => {
    const dll = library(link, code);
    const blob = concat(
      u64(2), u64(16), encoder.encode("tarve_native.dll"), u64(dll.length), dll,
      u64(48), encoder.encode(`C:/Temp/tarve-node-build-${directories.get(name) ?? "Qq1Qq1"}/app.mjs`.padEnd(48)),
      encoder.encode(`${app}; const digest = {"sha256":"${sha256(dll)}"}; const metadata = '${metadata(name)}';`),
    );
    return branded(name, [{ name: ".text", data: encoder.encode("node") }, { name: ".sea", data: blob }]);
  },
};

const bun: Builder = {
  runtime: "bun",
  build: (name, link, { code = "native code", app = "app", compress = (dll: Uint8Array) => new Uint8Array(Bun.zstdCompressSync(dll, { level: 12 })) } = {}) => {
    const dll = library(link, code);
    // Bun names an embedded file after its content.
    const hash = sha256(dll).slice(0, 8);
    const modules = bunGraph([
      {
        name: `B:/~BUN/root/${name}`,
        contents: encoder.encode(`${app}; import lib from "B:/~BUN/root/tarve_native.dll-${hash}.zst"; const digest = {"sha256":"${sha256(dll)}"}; const metadata = '${metadata(name)}';`),
        bytecode: encoder.encode(`bytecode of file:///B:/%7EBUN/root/${name}\0`),
      },
      { name: `B:/~BUN/root/tarve_native.dll-${hash}.zst`, contents: compress(dll) },
      { name: "B:/~BUN/root/icon-abc.svg", contents: encoder.encode("<svg/>") },
    ]);
    return branded(name, [{ name: ".text", data: encoder.encode("bun runtime") }, { name: ".bun", data: concat(u64(modules.length), modules) }]);
  },
};

/** Bun's module graph: the files' bytes, 52-byte records, the offsets block, the trailer. */
function bunGraph(modules: { name: string; contents: Uint8Array; bytecode?: Uint8Array }[]): Uint8Array {
  const parts: Uint8Array[] = [];
  let size = 0;
  const place = (bytes: Uint8Array) => { const at = size; parts.push(bytes); size += bytes.length; return [at, bytes.length] as const; };
  const placed = modules.map(module => {
    const contents = place(module.contents), bytecode = module.bytecode ? place(module.bytecode) : [0, 0] as const;
    const name = place(encoder.encode(module.name));
    // Bun ends each name with a NUL.
    place(new Uint8Array(1));
    return { contents, bytecode, name };
  });
  const records = new Uint8Array(52 * modules.length);
  const view = new DataView(records.buffer);
  placed.forEach((module, index) => {
    [module.name, module.contents, [0, 0] as const, module.bytecode, [0, 0] as const, module.name].forEach(([at, length], field) => {
      view.setUint32(52 * index + 8 * field, at, true);
      view.setUint32(52 * index + 8 * field + 4, length, true);
    });
    records.set([1, 1, 1, 0], 52 * index + 48);
  });
  const [recordsAt] = place(records);
  const offsets = new Uint8Array(32);
  const offsetsView = new DataView(offsets.buffer);
  offsetsView.setBigUint64(0, BigInt(size), true);
  offsetsView.setUint32(8, recordsAt, true);
  offsetsView.setUint32(12, records.length, true);
  offsetsView.setUint32(20, size, true);
  return concat(...parts, offsets, encoder.encode("\n---- Bun! ----\n"));
}

for (const builder of [txiki, node, bun]) {
  describe(`${builder.runtime} builds`, () => {
    test("rebuilds of the same source under other names are the same build", () => {
      expect(compareBuilds(builder.build("bench-base", linkA), builder.build("bench-head", linkB))).toMatchObject({ same: true });
    });

    test("a change in the library or the bundle is not", () => {
      expect(compareBuilds(builder.build("bench-base", linkA), builder.build("bench-head", linkB, { code: "changed code" })).same).toBe(false);
      expect(compareBuilds(builder.build("bench-base", linkA), builder.build("bench-head", linkB, { app: "app2" })).same).toBe(false);
    });

    // The names are masked where the build writes them, not wherever their letters occur.
    test("a change that only swaps the output's name in the code is not masked", () => {
      expect(compareBuilds(builder.build("a", linkA, { app: "x = 'a'" }), builder.build("b", linkB, { app: "x = 'b'" })).same).toBe(false);
      expect(compareBuilds(builder.build("old", linkA, { app: "return old Foo()" }), builder.build("new", linkB, { app: "return new Foo()" })).same).toBe(false);
      expect(compareBuilds(builder.build("a", linkA), builder.build("b", linkB))).toMatchObject({ same: true });
    });
  });
}

describe("how the library is stored", () => {
  test("txiki.js: the file index, gzip flag included", () => {
    const stored = fuse(
      branded("bench-head", [{ name: ".text", data: encoder.encode("tjs host") }]),
      [{ name: "tarve_native.dll", data: library(linkB), gzip: false }, { name: "abc-icon.png", data: encoder.encode("png"), gzip: false }],
      encoder.encode(`bytecode: app; ${metadata("bench-head")}`),
    );
    expect(compareBuilds(txiki.build("bench-base", linkA), stored)).toEqual({ same: false, reason: "txiki builds differ in file index" });
  });

  test("Bun: the zstd level and frames, not only what they decompress to", () => {
    const frames = (dll: Uint8Array) => concat(...[0, 1, 2].map(index => new Uint8Array(Bun.zstdCompressSync(dll.subarray(index * 100, index === 2 ? undefined : (index + 1) * 100), { level: 12 }))));
    expect(compareBuilds(bun.build("bench-base", linkA), bun.build("bench-head", linkB, { compress: frames })).same).toBe(false);
    expect(compareBuilds(bun.build("bench-base", linkA), bun.build("bench-head", linkB, { compress: dll => new Uint8Array(Bun.zstdCompressSync(dll, { level: 3 })) })).same).toBe(false);
    expect(compareBuilds(bun.build("bench-base", linkA, { compress: dll => new Uint8Array(Bun.zstdCompressSync(dll, { level: 19 })) }), bun.build("bench-head", linkB))).toEqual({ same: false, reason: "bun builds differ in tarve_native.dll storage" });
  });
});

test("app names of different lengths are not compared alike", () => {
  expect(compareBuilds(txiki.build("bench-base", linkA), txiki.build("bench-pr", linkB)).same).toBe(false);
});
