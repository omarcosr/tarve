import { afterEach, describe, expect, test } from "bun:test";
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { storeSymbols, verifySymbols } from "./native-symbols";

const encoder = new TextEncoder();

interface Link { guid: string; age: number }

/** The bytes of a GUID written as {xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}: the first three fields little-endian. */
function guidBytes(text: string): Uint8Array {
  const [a, b, c, d, e] = text.split("-");
  const out = new Uint8Array(16);
  const view = new DataView(out.buffer);
  view.setUint32(0, Number.parseInt(a!, 16), true);
  view.setUint16(4, Number.parseInt(b!, 16), true);
  view.setUint16(6, Number.parseInt(c!, 16), true);
  out.set(Buffer.from(d! + e!, "hex"), 8);
  return out;
}

/** A PE32+ library whose one section, at an RVA equal to its file offset, holds a CodeView entry naming tarve_native.pdb. */
function library(link: Link): Uint8Array {
  const out = new Uint8Array(0x400);
  const data = new DataView(out.buffer);
  data.setUint16(0, 0x5a4d, true);
  data.setUint32(0x3c, 0x40, true);
  data.setUint32(0x40, 0x4550, true);
  const coff = 0x44, optional = coff + 20, section = optional + 240, entry = 0x200, record = entry + 28;
  data.setUint16(coff + 2, 1, true);
  data.setUint16(coff + 16, 240, true);
  data.setUint16(optional, 0x20b, true);
  data.setUint32(optional + 112 + 6 * 8, entry, true);
  data.setUint32(optional + 112 + 6 * 8 + 4, 28, true);
  out.set(encoder.encode(".rdata"), section);
  // Virtual size, RVA, raw size, file offset.
  for (const at of [8, 12, 16, 20]) data.setUint32(section + at, 0x200, true);
  const path = encoder.encode("tarve_native.pdb\0");
  data.setUint32(entry + 12, 2, true);
  data.setUint32(entry + 16, 24 + path.length, true);
  data.setUint32(entry + 20, record, true);
  data.setUint32(entry + 24, record, true);
  out.set(encoder.encode("RSDS"), record);
  out.set(guidBytes(link.guid), record + 4);
  data.setUint32(record + 20, link.age, true);
  out.set(path, record + 24);
  return out;
}

/**
 * A PDB (MSF 7.00, 512-byte blocks): stream 0 nil, the PDB stream (GUID), a two-block stream 2,
 * then the DBI stream (age), their blocks out of order.
 */
function pdb(link: Link): Uint8Array {
  const block = 512;
  const out = new Uint8Array(7 * block);
  const data = new DataView(out.buffer);
  out.set(encoder.encode("Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0"));
  data.setUint32(32, block, true);
  data.setUint32(40, 7, true);
  const directory = [4, 0xffffffff, 28, 700, 64, 6, 3, 4, 5];
  data.setUint32(44, 4 * directory.length, true);
  data.setUint32(52, 1, true);
  data.setUint32(block, 2, true);
  directory.forEach((value, index) => data.setUint32(2 * block + 4 * index, value, true));
  data.setUint32(6 * block, 20000404, true);
  data.setUint32(6 * block + 8, link.age, true);
  out.set(guidBytes(link.guid), 6 * block + 12);
  data.setInt32(5 * block, -1, true);
  data.setUint32(5 * block + 4, 19990903, true);
  data.setUint32(5 * block + 8, link.age, true);
  return out;
}

// GUIDs as dumpbin /headers prints a library's CodeView entry.
const full: Link = { guid: "3A228C66-E4BF-48BD-AFCB-B7BC6941BF06", age: 1 };
const variant: Link = { guid: "09EBC89F-DD0D-4670-822F-B0A87F319CFA", age: 0x1a };

const roots: string[] = [];
afterEach(async () => {
  for (const root of roots.splice(0)) await rm(root, { recursive: true, force: true });
});

/** A cargo target directory holding one build, as the linker leaves it, and an empty symbol store. */
async function workspace() {
  const root = await mkdtemp(join(tmpdir(), "tarve-native-symbols-"));
  roots.push(root);
  const target = join(root, "target-variants", "release");
  await mkdir(target, { recursive: true });
  const build = async (link: Link, linked: Link = link) => {
    await writeFile(join(target, "tarve_native.dll"), library(link));
    await writeFile(join(target, "tarve_native.pdb"), pdb(linked));
    return join(target, "tarve_native.dll");
  };
  return { root, store: join(root, "symbols"), build };
}

describe("storeSymbols", () => {
  test("keeps each build's PDB where SymSrv looks it up, so builds sharing a target directory do not overwrite each other", async () => {
    const { root, store, build } = await workspace();
    const packaged = [join(root, "full.dll"), join(root, "variant.dll")];
    for (const [index, link] of [full, variant].entries()) {
      const built = await build(link);
      await storeSymbols(built, store);
      await copyFile(built, packaged[index]!);
    }
    // <name>/<GUID without dashes><age in hex>/<name>.
    expect(await readFile(join(store, "tarve_native.pdb", "3A228C66E4BF48BDAFCBB7BC6941BF061", "tarve_native.pdb"))).toEqual(Buffer.from(pdb(full)));
    expect(await readFile(join(store, "tarve_native.pdb", "09EBC89FDD0D4670822FB0A87F319CFA1A", "tarve_native.pdb"))).toEqual(Buffer.from(pdb(variant)));
    await verifySymbols(packaged, store);
  });

  test("refuses a PDB the library was not linked with, or none", async () => {
    const { store, build } = await workspace();
    await expect(storeSymbols(await build(variant, full), store)).rejects.toThrow("is not the PDB");
    await expect(storeSymbols(await build(variant, { ...variant, age: 2 }), store)).rejects.toThrow("is not the PDB");
    const built = await build(full);
    await rm(join(built, "..", "tarve_native.pdb"));
    await expect(storeSymbols(built, store)).rejects.toThrow();
  });
});

describe("verifySymbols", () => {
  test("fails for a packaged library whose PDB is missing from the store or from another link", async () => {
    const { root, store, build } = await workspace();
    const stored = join(root, "full.dll"), built = await build(full);
    await storeSymbols(built, store);
    await copyFile(built, stored);
    const unstored = join(root, "variant.dll");
    await writeFile(unstored, library(variant));
    await expect(verifySymbols([stored, unstored], store)).rejects.toThrow(`${unstored} (GUID 09EBC89FDD0D4670822FB0A87F319CFA age 26) has no PDB`);

    // Another link's PDB under the variant's GUID and age.
    const forged = join(store, "tarve_native.pdb", "09EBC89FDD0D4670822FB0A87F319CFA1A", "tarve_native.pdb");
    await mkdir(join(forged, ".."), { recursive: true });
    await writeFile(forged, pdb({ ...variant, age: 1 }));
    await expect(verifySymbols([stored, unstored], store)).rejects.toThrow(`${forged} is GUID 09EBC89FDD0D4670822FB0A87F319CFA age 1`);
    await writeFile(forged, pdb({ ...full, age: variant.age }));
    await expect(verifySymbols([stored, unstored], store)).rejects.toThrow(`${forged} is GUID 3A228C66E4BF48BDAFCBB7BC6941BF06 age 26`);
    await writeFile(forged, pdb(variant));
    await verifySymbols([stored, unstored], store);
  });

  test("names a truncated library and still reports the other libraries' problems", async () => {
    const { root, store, build } = await workspace();
    const stored = join(root, "full.dll");
    await storeSymbols(await build(full), store);
    await copyFile(join(root, "target-variants", "release", "tarve_native.dll"), stored);
    // Cut inside the debug directory entry, before the CodeView record it points at.
    const truncated = join(root, "truncated.dll"), unstored = join(root, "variant.dll");
    await writeFile(truncated, library(full).subarray(0, 0x210));
    await writeFile(unstored, library(variant));
    const error = await verifySymbols([truncated, stored, unstored], store).then(() => undefined, (error: Error) => error);
    expect(error?.message).toContain(`${truncated} is not a readable PE library`);
    expect(error?.message).toContain(`${unstored} (GUID 09EBC89FDD0D4670822FB0A87F319CFA age 26) has no PDB`);
    expect(error?.message).not.toContain(`${stored} `);
  });
});
