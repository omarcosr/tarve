/**
 * The PDBs of the Windows native libraries Tarve publishes. A release build is stripped
 * (native/Cargo.toml `strip = true`), but the MSVC linker still writes a PDB beside it, and the
 * library's CodeView (RSDS) debug entry names that PDB by file name, GUID and age: what a debugger
 * looks a crash dump's library up by. Every variant builds into the same target directory, so
 * packaging copies each build's PDB before the next build replaces it, into a symbol store outside
 * the npm package laid out as SymSrv looks PDBs up (<name>/<GUID><age>/<name>): the variants'
 * same-named PDBs sit side by side, and a debugger pointed at the store (`srv*<folder>`) picks the
 * one each dump needs. The release attaches the store and fails when a packaged library has no
 * matching PDB in it.
 */
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileOffset, peImage } from "./bench-identity";

export interface PdbIdentity { guid: string; age: number }
/** The PDB a library was linked with, as its CodeView debug entry names it. */
export interface PdbReference extends PdbIdentity { name: string }

const decoder = new TextDecoder();
const view = (bytes: Uint8Array) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
const describe = (identity: PdbIdentity) => `GUID ${identity.guid} age ${identity.age}`;

/** A GUID as SymSrv writes it in a store path: its fields in upper-case hex, without dashes. */
function guidText(bytes: Uint8Array): string {
  const data = view(bytes);
  const hex = (value: number, digits: number) => value.toString(16).toUpperCase().padStart(digits, "0");
  return hex(data.getUint32(0, true), 8) + hex(data.getUint16(4, true), 4) + hex(data.getUint16(6, true), 4)
    + Array.from(bytes.subarray(8, 16), byte => hex(byte, 2)).join("");
}

/** The PDB a PE library names in its CodeView debug entry ("RSDS", GUID, age, path), if any. */
export function pdbReference(library: Uint8Array): PdbReference | undefined {
  const data = view(library);
  const image = peImage(library);
  const debug = data.getUint32(image.directories + 6 * 8, true), size = data.getUint32(image.directories + 6 * 8 + 4, true);
  if (debug === 0) return undefined;
  const start = fileOffset(image, debug);
  for (let entry = start; entry < start + size; entry += 28) {
    const pointer = data.getUint32(entry + 24, true);
    if (data.getUint32(entry + 12, true) !== 2 || data.getUint32(pointer, true) !== 0x53445352) continue;
    const path = decoder.decode(library.subarray(pointer + 24, pointer + data.getUint32(entry + 16, true))).replace(/\0[^]*$/, "");
    return { guid: guidText(library.subarray(pointer + 4, pointer + 20)), age: data.getUint32(pointer + 20, true), name: path.split(/[\\/]/).at(-1)! };
  }
  return undefined;
}

const MSF_MAGIC = "Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0";

/**
 * The GUID and age a PDB (MSF 7.00) matches a library by: the GUID of its PDB stream and the age
 * of its DBI stream, the one debuggers compare (tools that rewrite a PDB bump the PDB stream's).
 */
export function pdbIdentity(pdb: Uint8Array): PdbIdentity {
  if (decoder.decode(pdb.subarray(0, MSF_MAGIC.length)) !== MSF_MAGIC) throw new Error("not a PDB (MSF 7.00)");
  const data = view(pdb);
  const blockSize = data.getUint32(32, true), directorySize = data.getUint32(44, true), blockMap = data.getUint32(52, true);
  const blockCount = (size: number) => Math.ceil(size / blockSize);
  const read = (blocks: number[], size: number) => {
    const out = new Uint8Array(blocks.length * blockSize);
    blocks.forEach((block, index) => {
      if ((block + 1) * blockSize > pdb.length) throw new Error("PDB block past the end of the file");
      out.set(pdb.subarray(block * blockSize, (block + 1) * blockSize), index * blockSize);
    });
    return out.subarray(0, size);
  };
  // The stream directory: the stream count, each stream's size (0xffffffff: none), then each stream's blocks.
  const directory = view(read(Array.from({ length: blockCount(directorySize) }, (_, index) => data.getUint32(blockMap * blockSize + 4 * index, true)), directorySize));
  const streams = directory.getUint32(0, true);
  const sizes = Array.from({ length: streams }, (_, index) => directory.getUint32(4 + 4 * index, true));
  const stream = (wanted: number) => {
    if (wanted >= streams || sizes[wanted] === 0xffffffff) throw new Error(`PDB without stream ${wanted}`);
    let at = 4 + 4 * streams;
    for (let index = 0; index < wanted; index++) if (sizes[index] !== 0xffffffff) at += 4 * blockCount(sizes[index]!);
    return read(Array.from({ length: blockCount(sizes[wanted]!) }, (_, index) => directory.getUint32(at + 4 * index, true)), sizes[wanted]!);
  };
  // PDB stream: version, signature, age, GUID. DBI stream: version signature, version, age.
  return { guid: guidText(stream(1).subarray(12, 28)), age: view(stream(3)).getUint32(8, true) };
}

/** Where packaging keeps the PDBs of a platform's libraries: outside the npm package (package.json "files"). */
export const symbolStore = (root: string, nativeDirectory: string) => join(root, "native", "symbols", nativeDirectory);

/** Where SymSrv looks up the PDB a library names: <name>/<GUID><age in hex>/<name>. */
export const symbolStorePath = (store: string, reference: PdbReference) =>
  join(store, reference.name, `${reference.guid}${reference.age.toString(16).toUpperCase()}`, reference.name);

/** Copies the PDB the linker wrote beside a freshly built library into `store`; returns where it went. */
export async function storeSymbols(library: string, store: string): Promise<string> {
  const reference = pdbReference(await readFile(library));
  if (!reference) throw new Error(`${library} names no PDB (no CodeView debug entry).`);
  const source = join(dirname(library), reference.name);
  const pdb = await readFile(source);
  const found = pdbIdentity(pdb);
  if (found.guid !== reference.guid || found.age !== reference.age) {
    throw new Error(`${source} (${describe(found)}) is not the PDB ${library} was linked with (${describe(reference)}).`);
  }
  const destination = symbolStorePath(store, reference);
  await mkdir(dirname(destination), { recursive: true });
  await writeFile(destination, pdb);
  return destination;
}

/** Fails unless `store` holds, for every library, the PDB whose GUID and age its CodeView entry names. */
export async function verifySymbols(libraries: readonly string[], store: string): Promise<void> {
  const problems: string[] = [];
  for (const library of libraries) {
    let reference: PdbReference | undefined;
    try {
      reference = pdbReference(await readFile(library));
    } catch (error) {
      problems.push(`${library} is not a readable PE library: ${(error as Error).message}`);
      continue;
    }
    if (!reference) {
      problems.push(`${library} names no PDB (no CodeView debug entry)`);
      continue;
    }
    const path = symbolStorePath(store, reference);
    try {
      const found = pdbIdentity(await readFile(path));
      if (found.guid !== reference.guid || found.age !== reference.age) problems.push(`${path} is ${describe(found)}, but ${library} names ${describe(reference)}`);
    } catch (error) {
      problems.push(`${library} (${describe(reference)}) has no PDB at ${path}: ${(error as Error).message}`);
    }
  }
  if (problems.length) throw new Error(`Windows libraries without their PDB in the symbol store ${store}:\n${problems.join("\n")}`);
}
