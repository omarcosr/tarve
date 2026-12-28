import { describe, expect, spyOn, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { createHash, createPrivateKey, sign as edSign } from "node:crypto";
import * as fs from "node:fs";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { SignRunner } from "./windows-sign";
import { gzipSync } from "node:zlib";
import {
  assertUpdateUrl, checkForUpdate, cleanupUpdate, compareVersions, confirmUpdate, copyDurably, downloadUpdate, installUpdate, isValidVersion, updatePlatform,
  validateUpdateManifest, verifyUpdateManifest, type Update,
} from "./src/updates";
import { applyUpdateDelta } from "./src/update-delta";
import { holdUpdateFiles, releaseUpdateFiles, updateFiles } from "./src/update-trial";
import { createUpdateDelta } from "./update-delta-build";
import { bakedSetupManifest, generateUpdateKeys, release, signUpdateManifest, updatePublicKey } from "./updates-build";

const keys = generateUpdateKeys();
const dir = mkdtempSync(join(tmpdir(), "tarve-updates-"));
const PE = (text: string) => "MZ" + text;
const ELF = (text: string) => "\x7fELF" + text;
const host = updatePlatform();
/** A stub executable for this platform: its magic number (Mach-O 64-bit on macOS), then `text`. */
const native = (text: string): Buffer<ArrayBuffer> => Buffer.concat([
  host.startsWith("win32") ? Buffer.from("MZ") : host.startsWith("darwin") ? Buffer.from([0xcf, 0xfa, 0xed, 0xfe]) : Buffer.from("\x7fELF", "latin1"),
  Buffer.from(text),
]);
const sha = (data: string | Uint8Array) => createHash("sha256").update(data).digest("hex");
const URL_ = "https://example.test/u/latest.json";

function serve(files: Record<string, string | Uint8Array>, headers: Record<string, string> = {}): typeof fetch {
  return (async (input: string | URL | Request) => {
    const name = decodeURIComponent(new URL(String(input)).pathname.split("/").pop()!);
    const body = files[name];
    return body === undefined ? new Response("missing", { status: 404 }) : new Response(body as BodyInit, { headers });
  }) as typeof fetch;
}

function manifest(overrides: Record<string, unknown> = {}) {
  return { version: "1.1.0", pubDate: new Date().toISOString(), platforms: { [host]: { url: "a.bin", sha256: sha("x"), size: 1 } }, ...overrides };
}

const signedJson = (value: object) => JSON.stringify(signUpdateManifest(value as never, keys.privateKey));
const check = (body: string, extra: object = {}) =>
  checkForUpdate({ url: URL_, publicKey: keys.publicKey, currentVersion: "1.0.0", fetch: serve({ "latest.json": body }), ...extra });

test("compareVersions orders releases and pre-releases", () => {
  expect(compareVersions("1.2.0", "1.10.0")).toBe(-1);
  expect(compareVersions("v2.0.0", "2.0")).toBe(0);
  expect(compareVersions("1.0.0-beta.2", "1.0.0-beta.10")).toBe(-1);
  expect(compareVersions("1.0.0", "1.0.0-rc.1")).toBe(1);
  expect(compareVersions("1.0.0+build.2", "1.0.0+build.1")).toBe(0);
});

test("versions and URLs are validated", () => {
  for (const ok of ["1", "1.2.3", "v1.2", "1.0.0-beta.1+sha.5"]) expect(isValidVersion(ok)).toBe(true);
  for (const bad of ["", "latest", "1..2", "1.2.3.4.5", "1.0.0-", "../1.0"]) expect(isValidVersion(bad)).toBe(false);
  expect(assertUpdateUrl("https://x.test/a").href).toBe("https://x.test/a");
  expect(assertUpdateUrl("http://localhost:3000/a").protocol).toBe("http:");
  expect(assertUpdateUrl("http://127.0.0.1/a").protocol).toBe("http:");
  expect(() => assertUpdateUrl("http://x.test/a")).toThrow("HTTPS");
  expect(assertUpdateUrl("http://x.test/a", true).protocol).toBe("http:");
  expect(() => assertUpdateUrl("file:///C:/a.exe", true)).toThrow("HTTPS");
  expect(() => assertUpdateUrl("not a url")).toThrow("Invalid update URL");
});

test("manifest shape is validated field by field", () => {
  expect(validateUpdateManifest(manifest()).version).toBe("1.1.0");
  const bad: [object, string][] = [
    [manifest({ version: "soon" }), "version"],
    [manifest({ pubDate: "yesterday" }), "pubDate"],
    [manifest({ platforms: [] }), "platforms"],
    [manifest({ platforms: { "Windows x64": { url: "a", sha256: sha("x"), size: 1 } } }), "platform Windows x64"],
    [manifest({ platforms: { [host]: { url: "", sha256: sha("x"), size: 1 } } }), ".url"],
    [manifest({ platforms: { [host]: { url: "a", sha256: "abc", size: 1 } } }), ".sha256"],
    [manifest({ platforms: { [host]: { url: "a", sha256: sha("x"), size: 0 } } }), ".size"],
    [manifest({ platforms: { [host]: { url: "a", sha256: sha("x"), size: 1.5 } } }), ".size"],
  ];
  for (const [value, field] of bad) expect(() => validateUpdateManifest(value)).toThrow(field);
});

test("signatures: tampering, other keys and malformed input are rejected", () => {
  const signed = signUpdateManifest(manifest() as never, keys.privateKey);
  expect(verifyUpdateManifest(signed, keys.publicKey).version).toBe("1.1.0");
  expect(() => verifyUpdateManifest({ ...signed, payload: signed.payload.replace("1.1.0", "9.0.0") }, keys.publicKey)).toThrow("signature");
  expect(() => verifyUpdateManifest(signed, generateUpdateKeys().publicKey)).toThrow("signature");
  expect(() => verifyUpdateManifest({ ...signed, signature: "AAAA" }, keys.publicKey)).toThrow("signature");
  expect(() => verifyUpdateManifest(signed, "c2hvcnQ=")).toThrow("32 bytes");
  expect(() => verifyUpdateManifest({ payload: 1 } as never, keys.publicKey)).toThrow("payload, signature");
  const notJson = { payload: "nope", signature: sign("nope") };
  expect(() => verifyUpdateManifest(notJson, keys.publicKey)).toThrow("not JSON");
  expect(updatePublicKey(keys.privateKey)).toBe(keys.publicKey);
  expect(() => signUpdateManifest(manifest() as never, "garbage")).toThrow("Invalid update private key");
});

function sign(payload: string): string {
  return edSign(null, Buffer.from(payload), createPrivateKey({ key: Buffer.from(keys.privateKey, "base64"), format: "der", type: "pkcs8" })).toString("base64");
}

test("checkForUpdate rejects insecure URLs, other apps, bad responses and invalid current versions", async () => {
  await expect(check(signedJson(manifest()), { url: "http://example.test/latest.json" })).rejects.toThrow("HTTPS");
  await expect(check(signedJson(manifest({ name: "Other" })), { name: "Mine" })).rejects.toThrow("is for Other");
  expect((await check(signedJson(manifest({ name: "Mine" })), { name: "Mine" }))?.version).toBe("1.1.0");
  await expect(check("<html>")).rejects.toThrow("not JSON");
  await expect(check(signedJson(manifest()), { currentVersion: "dev" })).rejects.toThrow("Invalid current version");
  await expect(checkForUpdate({ url: URL_, publicKey: keys.publicKey, currentVersion: "1.0.0", fetch: serve({}) })).rejects.toThrow("HTTP 404");
  const http = manifest({ platforms: { [host]: { url: "http://cdn.test/a.bin", sha256: sha("x"), size: 1 } } });
  await expect(check(signedJson(http))).rejects.toThrow("HTTPS");
  expect(await check(signedJson(manifest({ version: "0.9.0" })))).toBeNull();
});

test("release → check → download → install", async () => {
  const app = join(dir, "App.exe");
  writeFileSync(app, native("new build"));
  const out = join(dir, "out");
  const path = release({ version: "1.1.0", artifacts: [`${host}=${app}`], privateKey: keys.privateKey, publicKey: keys.publicKey, outDir: out, name: "App" });
  const artifact = `App-1.1.0-${host}.exe`;
  const files = { "latest.json": readFileSync(path, "utf8"), [artifact]: readFileSync(join(out, artifact)) };
  const options = { url: URL_, publicKey: keys.publicKey, fetch: serve(files), name: "App" };

  expect(await checkForUpdate({ ...options, currentVersion: "1.1.0" })).toBeNull();
  expect(await checkForUpdate({ ...options, currentVersion: "1.0.0", platform: "plan9-x64" })).toBeNull();
  const update = (await checkForUpdate({ ...options, currentVersion: "1.0.0" }))!;
  expect(update.url).toBe(`https://example.test/u/${artifact}`);

  const progress: number[] = [];
  const file = await downloadUpdate(update, { path: join(dir, "download"), fetch: options.fetch, onProgress: n => progress.push(n) });
  expect(progress.at(-1)).toBe(update.size);

  const installed = join(dir, "Installed.exe");
  writeFileSync(installed, native("old build"));
  installUpdate(file, { executable: installed, restart: false });
  expect(readFileSync(installed)).toEqual(native("new build"));
  expect(existsSync(file)).toBe(false);
});

test("downloadUpdate rejects tampered, short, oversized and non-executable files and leaves nothing behind", async () => {
  const body = native("payload");
  const update: Update = { kind: "executable", url: "https://cdn.test/a.bin", sha256: sha(body), size: body.length, version: "2.0.0", currentVersion: "1.0.0", pubDate: "", platform: host };
  const target = join(dir, "dl");
  const attempt = (data: string | Uint8Array, headers?: Record<string, string>, extra: Partial<Update> = {}) =>
    downloadUpdate({ ...update, ...extra }, { path: target, fetch: serve({ "a.bin": data }, headers) });
  await expect(attempt(Buffer.concat([Buffer.from("tampered"), body.subarray(8)]))).rejects.toThrow("SHA-256");
  await expect(attempt(body.subarray(0, 3))).rejects.toThrow("incomplete");
  await expect(attempt(Buffer.concat([body, Buffer.from("extra")]))).rejects.toThrow("larger");
  await expect(attempt(body, { "content-length": "999" })).rejects.toThrow("999 bytes");
  await expect(attempt("plain text", undefined, { sha256: sha("plain text"), size: 10 })).rejects.toThrow("not a");
  await expect(attempt(body, undefined, { url: "http://cdn.test/a.bin" })).rejects.toThrow("HTTPS");
  await expect(attempt(body, undefined, { sha256: "nope" })).rejects.toThrow("Invalid update");
  expect(existsSync(target)).toBe(false);
  expect(readFileSync(await attempt(body))).toEqual(body);
});

test("downloadUpdate rejects when it cannot create its file, without an unhandled stream error", async () => {
  const body = native("payload");
  const update: Update = { kind: "executable", url: "https://cdn.test/a.bin", sha256: sha(body), size: body.length, version: "2.0.0", currentVersion: "1.0.0", pubDate: "", platform: host };
  await expect(downloadUpdate(update, { path: join(dir, "no such folder", "dl"), fetch: serve({ "a.bin": body }) })).rejects.toThrow("ENOENT");
});

test("downloadUpdate leaves no file when the body fails before its first byte", async () => {
  const body = native("payload");
  const update: Update = { kind: "executable", url: "https://cdn.test/a.bin", sha256: sha(body), size: body.length, version: "2.0.0", currentVersion: "1.0.0", pubDate: "", platform: host };
  const path = join(dir, "reset.download");
  const reset = (async () => new Response(new ReadableStream({ start(controller) { controller.error(new Error("connection reset")); } }), {
    headers: { "content-length": String(body.length) },
  })) as unknown as typeof fetch;
  // The download's file stream, to wait for it to close however the download ended.
  const create = fs.createWriteStream;
  let closed: Promise<unknown> | undefined;
  const streams = spyOn(fs, "createWriteStream").mockImplementation(((...args: Parameters<typeof fs.createWriteStream>) => {
    const stream = create(...args);
    closed = new Promise(resolve => stream.once("close", resolve));
    return stream;
  }) as typeof fs.createWriteStream);
  try {
    await expect(downloadUpdate(update, { path, fetch: reset })).rejects.toThrow("connection reset");
  } finally {
    streams.mockRestore();
  }
  await closed;
  expect(existsSync(path)).toBe(false);
});

test("installUpdate refuses runtimes, missing files and non-executables", () => {
  const installed = join(dir, "Keep.exe");
  writeFileSync(installed, native("keep"));
  expect(() => installUpdate(join(dir, "x"), { executable: join(dir, "bun.exe"), restart: false })).toThrow("tarve build");
  expect(() => installUpdate(join(dir, "missing"), { executable: installed, restart: false })).toThrow("not found");
  const text = join(dir, "text.bin");
  writeFileSync(text, "hello");
  expect(() => installUpdate(text, { executable: installed, restart: false })).toThrow("not an executable");
  expect(readFileSync(installed)).toEqual(native("keep"));
});

test("release validates its inputs before writing anything", () => {
  const app = join(dir, "Rel.exe"), linux = join(dir, "Rel");
  writeFileSync(app, PE("x"));
  writeFileSync(linux, ELF("x"));
  const base = { version: "1.0.0", privateKey: keys.privateKey, outDir: join(dir, "rel-out") };
  expect(() => release({ ...base, artifacts: [] })).toThrow("at least one");
  expect(() => release({ ...base, version: "next", artifacts: [`win32-x64=${app}`] })).toThrow("Invalid --version");
  expect(() => release({ ...base, artifacts: [app] })).toThrow("platform=path");
  expect(() => release({ ...base, artifacts: [`Windows=${app}`] })).toThrow("Invalid platform");
  expect(() => release({ ...base, artifacts: [`win32-x64=${join(dir, "nope.exe")}`] })).toThrow("not found");
  expect(() => release({ ...base, artifacts: [`win32-x64=${linux}`] })).toThrow("not a win32-x64 executable");
  expect(() => release({ ...base, artifacts: [`linux-x64=${app}`] })).toThrow("not a linux-x64 executable");
  expect(() => release({ ...base, artifacts: [`win32-x64=${app}`, `win32-x64=${app}`] })).toThrow("twice");
  expect(() => release({ ...base, artifacts: [`win32-x64=${app}`], baseUrl: "http://cdn.test/" })).toThrow("HTTPS");
  expect(() => release({ ...base, artifacts: [`win32-x64=${app}`], publicKey: generateUpdateKeys().publicKey })).toThrow("does not match");
  expect(() => release({ ...base, artifacts: [`win32-x64=${app}`], privateKey: "garbage" })).toThrow("Invalid update private key");
  expect(existsSync(base.outDir)).toBe(false);
  const path = release({ ...base, artifacts: [`win32-x64=${app}`, `linux-x64=${linux}`], baseUrl: "https://cdn.test/v1" });
  const { platforms } = verifyUpdateManifest(JSON.parse(readFileSync(path, "utf8")), keys.publicKey);
  expect(platforms["win32-x64"]!.url).toBe("https://cdn.test/v1/Rel-1.0.0-win32-x64.exe");
  expect(platforms["linux-x64"]!.url).toBe("https://cdn.test/v1/Rel-1.0.0-linux-x64");
});

/** A Windows executable with these sections (name and data), laid out as a linker lays them: the headers, then each section's data padded to 512 bytes. */
function peWith(sections: readonly (readonly [string, Buffer])[]): Buffer {
  const pe = 0x40, optional = 0xf0, table = pe + 24 + optional;
  let offset = Math.ceil((table + 40 * sections.length) / 0x200) * 0x200;
  const head = Buffer.alloc(offset);
  head.write("MZ", 0, "latin1");
  head.writeUInt32LE(pe, 0x3c);
  head.write("PE\0\0", pe, "latin1");
  head.writeUInt16LE(0x8664, pe + 4);
  head.writeUInt16LE(sections.length, pe + 6);
  head.writeUInt16LE(optional, pe + 20);
  const data = sections.map(([name, bytes], index) => {
    const at = table + 40 * index, raw = Math.ceil(bytes.length / 0x200) * 0x200;
    head.write(name, at, "latin1");
    head.writeUInt32LE(bytes.length, at + 8);
    head.writeUInt32LE(raw, at + 16);
    head.writeUInt32LE(offset, at + 20);
    offset += raw;
    return Buffer.concat([bytes, Buffer.alloc(raw - bytes.length)]);
  });
  return Buffer.concat([head, ...data]);
}

test("release refuses a Windows artifact without the installer a Rust app's earlier build, installed by its own setup, carries", () => {
  const manifest = (version: string) => Buffer.from(JSON.stringify({ name: "Acme", version, appId: "Acme.Notes", executable: "Acme.exe" }));
  const setupBuild = (version: string) => peWith([[".text", Buffer.from(`rust ${version}`)], [".tsetup", manifest(version)], [".rsrc", Buffer.from("icon")]]);
  const write = (name: string, bytes: string | Buffer) => {
    writeFileSync(join(dir, name), bytes);
    return join(dir, name);
  };
  const old = write("Acme-old.exe", setupBuild("1.0.0")), installer = write("Acme-new.exe", setupBuild("2.0.0")), plain = write("Acme-plain.exe", peWith([[".text", Buffer.from("rust 2.0.0 without the installer")]]));
  expect(bakedSetupManifest(readFileSync(old))).toMatchObject({ version: "1.0.0", appId: "Acme.Notes", executable: "Acme.exe" });
  expect(bakedSetupManifest(readFileSync(plain))).toBeUndefined();
  // Only the section counts: the bytes are not searched.
  expect(bakedSetupManifest(peWith([[".rdata", Buffer.concat([Buffer.from("\0tarve-setup-manifest\0"), manifest("1.0.0"), Buffer.from("\0")])]]))).toBeUndefined();
  expect(bakedSetupManifest(Buffer.from(PE("tiny")))).toBeUndefined();
  const out = join(dir, "installer-out");
  const base = { version: "2.0.0", privateKey: keys.privateKey, outDir: out };
  expect(() => release({ ...base, artifacts: [`win32-x64=${plain}`], deltas: [`win32-x64=${old}`] })).toThrow(`${plain} was built without the tarve crate's installer feature, but ${old} is Acme.Notes as its own setup installs it: copies updated to it could no longer uninstall themselves. Give the crate back its [package.metadata.tarve.installer] table`);
  expect(existsSync(out)).toBe(false);
  release({ ...base, artifacts: [`win32-x64=${installer}`], deltas: [`win32-x64=${old}`] });
  // Builds without the installer before: nothing to keep.
  release({ ...base, version: "3.0.0", artifacts: [`win32-x64=${plain}`], outDir: join(dir, "plain-out"), deltas: [`win32-x64=${write("Acme-plain-old.exe", peWith([[".text", Buffer.from("rust 1.0.0 plain")]]))}`] });
});

test("the installer check reads nothing more: a release of an app built without it reads its artifact and the copy it puts out, as before", () => {
  const app = join(dir, "TsApp.exe");
  writeFileSync(app, peWith([[".text", noise(1 << 20, 7)], [".rsrc", Buffer.from("icon")]]));
  const out = join(dir, "ts-out");
  const base = { artifacts: [`win32-x64=${app}`], privateKey: keys.privateKey, outDir: out, windowsSign: false as const };
  // An earlier release is there.
  release({ ...base, version: "1.0.0" });
  const reads = spyOn(fs, "readFileSync");
  try {
    release({ ...base, version: "1.1.0" });
    expect(reads.mock.calls.map(([path]) => String(path))).toEqual([app, join(out, "TsApp-1.1.0-win32-x64.exe")]);
  } finally {
    reads.mockRestore();
  }
});

/** Deterministic bytes (an LCG), so the shared parts of two builds are not runs a compressor folds away. */
function noise(length: number, seed: number): Buffer {
  const out = Buffer.alloc(length);
  for (let index = 0, state = seed; index < length; index++) {
    state = (Math.imul(state, 1103515245) + 12345) >>> 0;
    out[index] = state >>> 24;
  }
  return out;
}

/** Two `stub` builds: the second inserts code near the start, changes a block in the middle and grows at the end. */
function builds(stub: (text: string) => Uint8Array = native) {
  const runtime = noise(300_000, 1);
  const older = Buffer.concat([stub("v1"), runtime.subarray(0, 100_000), noise(2_000, 2), runtime.subarray(100_000)]);
  const newer = Buffer.concat([stub("v2"), noise(700, 3), runtime.subarray(0, 100_000), noise(2_000, 4), runtime.subarray(100_000), noise(5_000, 5)]);
  return { older, newer };
}

test("a delta rebuilds the new build from the old one byte for byte and is a fraction of its size", async () => {
  const { older, newer } = builds();
  const delta = createUpdateDelta(older, newer);
  expect(delta.length).toBeLessThan(newer.length / 20);
  const base = join(dir, "delta-base"), output = join(dir, "delta-rebuilt"), file = join(dir, "delta-file");
  writeFileSync(base, older);
  writeFileSync(file, delta);
  expect(await applyUpdateDelta(base, file, output, newer.length)).toBe(sha(newer));
  expect(readFileSync(output).equals(newer)).toBe(true);
  // A delta that reads past the end of a shorter installed file is refused.
  writeFileSync(base, older.subarray(0, 1000));
  await expect(applyUpdateDelta(base, file, output, newer.length)).rejects.toThrow("past the installed executable");
});

/** Unsigned LEB128, as deltas write numbers. */
function leb(value: number): number[] {
  const out: number[] = [];
  do {
    const byte = value % 128;
    value = Math.floor(value / 128);
    out.push(value ? byte | 0x80 : byte);
  } while (value);
  return out;
}

test("malformed deltas are refused, and none writes more than the release's executable size", async () => {
  const base = join(dir, "malformed-base"), delta = join(dir, "malformed.delta"), output = join(dir, "malformed-out");
  writeFileSync(base, Buffer.alloc(100, 7));
  const craft = (target: number, ops: number[][], magic = "TARVEDLT", tail: number[] = []) =>
    gzipSync(Buffer.from([...Buffer.from(magic), 1, ...leb(target), ...ops.flat(), ...tail]));
  const copy = (offset: number, length: number) => [1, ...leb(offset), ...leb(length)];
  const add = (bytes: number[]) => [2, ...leb(bytes.length), ...bytes];
  const apply = (bytes: Uint8Array, size = 10) => {
    writeFileSync(delta, bytes);
    return applyUpdateDelta(base, delta, output, size);
  };
  expect(await apply(craft(10, [copy(0, 6), add([1, 2, 3, 4]), [0]]))).toBe(sha(Buffer.from([7, 7, 7, 7, 7, 7, 1, 2, 3, 4])));
  // The size comes from the signed manifest, not from the delta.
  await expect(apply(craft(10, [copy(0, 10), [0]]), 9)).rejects.toThrow("builds 10 bytes, the release's executable has 9");
  await expect(apply(craft(10, [copy(0, 10), [0]], "TARVEDLX"))).rejects.toThrow("Not a Tarve update delta");
  await expect(apply(craft(10, [copy(0, 0), copy(0, 10), [0]]))).rejects.toThrow("no length");
  await expect(apply(craft(10, [add(new Array(11).fill(1)), [0]]))).rejects.toThrow("writes past");
  await expect(apply(craft(10, [copy(0, 6), copy(0, 6), [0]]))).rejects.toThrow("writes past");
  await expect(apply(craft(10, [copy(95, 10), [0]]))).rejects.toThrow("reads past");
  await expect(apply(craft(10, [copy(2 ** 52, 10), [0]]))).rejects.toThrow("reads past");
  await expect(apply(craft(10, [[1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f], [0]]))).rejects.toThrow("invalid number");
  await expect(apply(craft(10, [[9], [0]]))).rejects.toThrow("unknown operation 9");
  await expect(apply(craft(10, [copy(0, 10)]))).rejects.toThrow("truncated");
  await expect(apply(craft(10, [copy(0, 5), [0]]))).rejects.toThrow("incomplete");
  await expect(apply(craft(10, [copy(0, 10), [0]], "TARVEDLT", [5]))).rejects.toThrow("after its end");
  await expect(apply(Buffer.from("not gzip at all"))).rejects.toThrow("not valid gzip");
  // 1-byte copies, each number padded to 8 bytes: 17 bytes unpacked per byte written, refused
  // once past twice the size and 1 MiB.
  const padded = [1, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0, 0x81, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0];
  const bomb = gzipSync(Buffer.concat([Buffer.from([...Buffer.from("TARVEDLT"), 1, ...leb(128 << 10)]), Buffer.from(new Array(128 << 10).fill(padded).flat())]));
  await expect(apply(bomb, 128 << 10)).rejects.toThrow("more than its target size allows");
  // 64 MiB of zeros in 64 KiB: refused after its first chunk, not unpacked whole.
  const started = Date.now();
  await expect(apply(gzipSync(Buffer.concat([Buffer.from([...Buffer.from("TARVEDLT"), 1, 10, 2, 10]), Buffer.alloc(64 << 20)])))).rejects.toThrow();
  expect(Date.now() - started).toBeLessThan(5_000);
});

describe("delta updates", () => {
  // macOS releases have no deltas (they replace the whole .app), so on every host this one is for Linux.
  const platform = "linux-x64";
  const elf = (text: string) => Buffer.from(ELF(text), "latin1");
  const { older, newer } = builds(elf);
  const app = join(dir, "Delta.bin"), installed = join(dir, "delta-installed.bin"), earlier = join(dir, "delta-earlier.bin");
  writeFileSync(app, newer);
  writeFileSync(earlier, older);
  writeFileSync(installed, older);
  const out = join(dir, "delta-out");
  const path = release({ version: "2.0.0", artifacts: [`${platform}=${app}`], deltas: [`${platform}=${earlier}`], privateKey: keys.privateKey, outDir: out, name: "Delta" });
  const artifact = `Delta-2.0.0-${platform}.bin`;
  const { platforms } = verifyUpdateManifest(JSON.parse(readFileSync(path, "utf8")), keys.publicKey);
  const deltaFile = platforms[platform]!.deltas![0]!.url;
  const files = () => ({ "latest.json": readFileSync(path, "utf8"), [artifact]: readFileSync(join(out, artifact)), [deltaFile]: readFileSync(join(out, deltaFile)) });
  /** fetch over `served`, recording the files asked for. */
  const recording = (served: Record<string, string | Uint8Array>) => {
    const asked: string[] = [];
    const inner = serve(served);
    return { asked, fetch: (async (input: string | URL | Request) => { asked.push(decodeURIComponent(new URL(String(input)).pathname.split("/").pop()!)); return inner(input as string); }) as typeof fetch };
  };
  const options = { url: URL_, publicKey: keys.publicKey, currentVersion: "1.0.0", platform, name: "Delta", executable: installed };

  test("release lists a delta per earlier build, keyed by its SHA-256", () => {
    expect(platforms[platform]!.deltas).toEqual([{ from: sha(older), url: deltaFile, sha256: sha(readFileSync(join(out, deltaFile))), size: readFileSync(join(out, deltaFile)).length }]);
    expect(platforms[platform]!.deltas![0]!.size).toBeLessThan(newer.length / 20);
  });

  test("downloadUpdate takes the delta for the installed build and checks the result", async () => {
    const { asked, fetch } = recording(files());
    const update = (await checkForUpdate({ ...options, fetch }))!;
    const file = await downloadUpdate(update, { path: join(dir, "delta-dl"), executable: installed, fetch });
    expect(asked).toEqual(["latest.json", deltaFile]);
    expect(readFileSync(file).equals(newer)).toBe(true);
  });

  test("a tampered delta, or none for the installed build, falls back to the whole executable", async () => {
    const tampered = recording({ ...files(), [deltaFile]: Buffer.from(readFileSync(join(out, deltaFile))).fill(7, 40, 60) });
    const update = (await checkForUpdate({ ...options, fetch: tampered.fetch }))!;
    const file = await downloadUpdate(update, { path: join(dir, "delta-dl2"), executable: installed, fetch: tampered.fetch });
    expect(tampered.asked).toEqual(["latest.json", deltaFile, artifact]);
    expect(readFileSync(file).equals(newer)).toBe(true);
    expect(existsSync(`${file}.delta`)).toBe(false);

    const other = join(dir, "delta-other.bin");
    writeFileSync(other, elf("another build"));
    const plain = recording(files());
    await downloadUpdate(update, { path: join(dir, "delta-dl3"), executable: other, fetch: plain.fetch });
    expect(plain.asked).toEqual([artifact]);
    const off = recording(files());
    await downloadUpdate(update, { path: join(dir, "delta-dl4"), executable: installed, fetch: off.fetch, delta: false });
    expect(off.asked).toEqual([artifact]);
  });

  test("every build rolled back on this machine is not offered again", async () => {
    // A later rollback of another build keeps the earlier ones on the list.
    writeFileSync(`${installed}.update-bad`, `${sha(newer)}\n${sha(older)}\n`);
    try {
      expect(await checkForUpdate({ ...options, fetch: serve(files()) })).toBeNull();
    } finally {
      rmSync(`${installed}.update-bad`);
    }
    expect((await checkForUpdate({ ...options, fetch: serve(files()) }))?.version).toBe("2.0.0");
  });

  test("release refuses deltas it cannot make", () => {
    const base = { version: "2.0.0", artifacts: [`${platform}=${app}`], privateKey: keys.privateKey, outDir: join(dir, "delta-bad") };
    expect(() => release({ ...base, deltas: ["darwin-arm64=" + earlier] })).toThrow("not supported for darwin-arm64");
    expect(() => release({ ...base, deltas: [`plan9-x64=${earlier}`] })).toThrow("no --artifact plan9-x64");
    expect(() => release({ ...base, deltas: [`${platform}=${app}`] })).toThrow("same build");
    expect(() => release({ ...base, deltas: [earlier] })).toThrow("platform=path");
  });
});

test("installUpdate's rollback needs a restart and a valid trial time", () => {
  const installed = join(dir, "Trial.exe");
  writeFileSync(installed, native("old"));
  const file = join(dir, "trial-new.bin");
  writeFileSync(file, native("new"));
  expect(() => installUpdate(file, { executable: installed, restart: false, rollback: true })).toThrow("restart");
  expect(() => installUpdate(file, { executable: installed, rollback: { timeoutMs: -1 } })).toThrow("timeoutMs");
  expect(() => installUpdate(file, { executable: installed, rollback: { timeoutMs: 0.5 } })).toThrow("timeoutMs");
  expect(readFileSync(installed)).toEqual(native("old"));
});

test("while an update is on trial, another start neither installs, confirms nor cleans up over it", () => {
  const installed = join(dir, "OnTrial.exe");
  writeFileSync(installed, native("trial build"));
  const files = updateFiles(installed);
  writeFileSync(files.old, native("previous build"));
  writeFileSync(files.trial, `${sha(native("trial build"))}\n`);
  writeFileSync(files.alive, "");
  const file = join(dir, "another.bin");
  writeFileSync(file, native("another build"));
  expect(() => installUpdate(file, { executable: installed, rollback: true })).toThrow("on trial");
  expect(() => installUpdate(file, { executable: installed, restart: false })).toThrow("on trial");
  // This process was not started on trial.
  expect(confirmUpdate()).toBe(false);
  cleanupUpdate(installed);
  expect(readFileSync(installed)).toEqual(native("trial build"));
  expect(readFileSync(files.old)).toEqual(native("previous build"));
  expect(readFileSync(files.trial, "utf8")).toBe(`${sha(native("trial build"))}\n`);
  expect(readFileSync(file)).toEqual(native("another build"));
  // Once the trial is decided, the previous build goes with the next cleanup.
  rmSync(files.trial);
  cleanupUpdate(installed);
  expect(existsSync(files.old)).toBe(false);
});

test.skipIf(process.platform !== "win32" && process.platform !== "linux")("a plain install holds the update files while it swaps, as a rollback install and a cleanup do, and lets go after", () => {
  const installed = join(dir, "Held.exe");
  writeFileSync(installed, native("running build"));
  const files = updateFiles(installed);
  const file = join(dir, "held.bin");
  writeFileSync(file, native("next build"));
  // Another instance in the middle of a plain install: a rollback install, a plain one and a cleanup keep off.
  writeFileSync(files.old, native("what that install keeps"));
  holdUpdateFiles(installed, "install\n");
  expect(() => installUpdate(file, { executable: installed, rollback: true })).toThrow("being installed");
  expect(() => installUpdate(file, { executable: installed, restart: false })).toThrow("being installed");
  cleanupUpdate(installed);
  expect(readFileSync(files.old)).toEqual(native("what that install keeps"));
  expect(readFileSync(installed)).toEqual(native("running build"));
  releaseUpdateFiles(installed);
  installUpdate(file, { executable: installed, restart: false });
  expect(readFileSync(installed)).toEqual(native("next build"));
  for (const path of [files.trial, files.alive]) expect(existsSync(path)).toBe(false);
});

test("an install's copy beats as it starts and at least every 2 s plus a write and a flush, however slow each write", () => {
  const from = join(dir, "copy-from"), to = join(dir, "copy-to"), alive = join(dir, "copy-alive");
  const data = new Uint8Array(4 << 20).fill(7);
  writeFileSync(from, data);
  // The heartbeat as old as it may be when an install starts copying.
  writeFileSync(alive, "");
  const stale = new Date(Date.now() - 60_000);
  utimesSync(alive, stale, stale);
  const pause = new Int32Array(new SharedArrayBuffer(4));
  let oldest = 0;
  const note = () => { oldest = Math.max(oldest, Date.now() - statSync(alive).mtimeMs); };
  // A disk that takes 1.1 s for each 1 MiB write and 0.1 s for each flush.
  const write = fs.writeSync, sync = fs.fsyncSync;
  const writes = spyOn(fs, "writeSync").mockImplementation(((fd: number, buffer: Uint8Array, offset?: number, length?: number) => {
    Atomics.wait(pause, 0, 0, 1100);
    note();
    return write(fd, buffer, offset, length);
  }) as typeof fs.writeSync);
  const syncs = spyOn(fs, "fsyncSync").mockImplementation((fd: number) => {
    Atomics.wait(pause, 0, 0, 100);
    note();
    sync(fd);
  });
  try {
    copyDurably(from, to, alive);
  } finally {
    writes.mockRestore();
    syncs.mockRestore();
  }
  note();
  expect(oldest).toBeLessThan(2000 + 1100 + 100 + 500);
  expect(readFileSync(to).equals(data)).toBe(true);
}, 30_000);

test("only the process on trial confirms it: the marker leaves its environment at startup", () => {
  const marker = join(dir, "child.update-healthy");
  const script = join(dir, "trial-child.ts");
  writeFileSync(script, [
    `import ${JSON.stringify(join(import.meta.dir, "src", "update-boot.ts"))};`,
    `import { spawnSync } from "node:child_process";`,
    `import { confirmUpdate } from ${JSON.stringify(join(import.meta.dir, "src", "updates.ts"))};`,
    `const child = spawnSync(process.execPath, ["-e", "console.log(JSON.stringify(process.env.TARVE_UPDATE_TRIAL ?? null))"], { encoding: "utf8" });`,
    `console.log(child.stdout.trim(), confirmUpdate(), confirmUpdate());`,
  ].join("\n"));
  const result = spawnSync(process.execPath, [script], { encoding: "utf8", env: { ...process.env, TARVE_UPDATE_TRIAL: marker } });
  expect(result.stdout.trim()).toBe("null true false");
  expect(readFileSync(marker, "utf8")).toBe(String(result.pid));
});

test("release signs Windows artifacts before hashing and checks the signer did its job", () => {
  const app = join(dir, "Signed.exe"), linux = join(dir, "Signed");
  writeFileSync(app, PE("unsigned"));
  writeFileSync(linux, ELF("unsigned"));
  const script = (name: string, body: string) => {
    const path = join(dir, name);
    writeFileSync(path, body);
    return `"${process.execPath}" "${path}" {file}`;
  };
  const signer = script("sign.ts", 'import { appendFileSync } from "node:fs"; appendFileSync(process.argv[2]!, "+sig");');
  const out = join(dir, "signed-out");
  const manifestPath = release({ version: "2.0.0", artifacts: [`win32-x64=${app}`, `linux-x64=${linux}`], privateKey: keys.privateKey, outDir: out, sign: signer });
  const { platforms } = verifyUpdateManifest(JSON.parse(readFileSync(manifestPath, "utf8")), keys.publicKey);
  const signed = readFileSync(join(out, "Signed-2.0.0-win32-x64.exe"));
  expect(signed.toString()).toBe(PE("unsigned+sig"));
  expect(platforms["win32-x64"]!.sha256).toBe(sha(signed));
  expect(platforms["win32-x64"]!.size).toBe(signed.length);
  expect(readFileSync(join(out, "Signed-2.0.0-linux-x64"), "utf8")).toBe(ELF("unsigned"));
  expect(readFileSync(app, "utf8")).toBe(PE("unsigned"));
  const base = { version: "2.0.0", artifacts: [`win32-x64=${app}`], privateKey: keys.privateKey, outDir: out };
  expect(() => release({ ...base, sign: `"${process.execPath}" -e "process.exit(3)"` })).toThrow("exit 3");
  expect(() => release({ ...base, sign: script("noop.ts", "") })).toThrow("unchanged");
  expect(() => release({ ...base, sign: script("break.ts", 'import { writeFileSync } from "node:fs"; writeFileSync(process.argv[2]!, "broken");') })).toThrow("no longer an executable");
  // A failed signing leaves no unsigned copy under the release name.
  expect(existsSync(join(out, "Signed-2.0.0-win32-x64.exe"))).toBe(false);
});

test("release signs Windows artifacts with package.json tarve.windows.sign, as tarve package does", () => {
  const project = join(dir, "sign-project");
  mkdirSync(join(project, "dist"), { recursive: true });
  writeFileSync(join(project, "cert.pfx"), "x");
  writeFileSync(join(project, "osslsigncode"), "");
  writeFileSync(join(project, "package.json"), JSON.stringify({ name: "p", version: "2.0.0", tarve: { windows: { sign: { certificate: "cert.pfx", tool: "./osslsigncode" } } } }));
  const app = join(project, "dist", "App.exe");
  writeFileSync(app, PE("unsigned"));
  const signed: string[] = [];
  const signRunner: SignRunner = (_command, args) => {
    const input = args[args.indexOf("-in") + 1]!;
    signed.push(input);
    if (input.includes("fail")) throw new Error("osslsigncode failed (exit 1): no timestamp");
    writeFileSync(args[args.indexOf("-out") + 1]!, readFileSync(input, "utf8") + "+sig");
  };
  const out = join(project, "updates");
  const manifestPath = release({ version: "2.0.0", artifacts: [`win32-x64=${app}`], privateKey: keys.privateKey, outDir: out, signRunner });
  const { platforms } = verifyUpdateManifest(JSON.parse(readFileSync(manifestPath, "utf8")), keys.publicKey);
  expect(signed).toHaveLength(1);
  expect(readFileSync(join(out, "App-2.0.0-win32-x64.exe"), "utf8")).toBe(PE("unsigned+sig"));
  expect(platforms["win32-x64"]!.sha256).toBe(sha(readFileSync(join(out, "App-2.0.0-win32-x64.exe"))));
  expect(readFileSync(app, "utf8")).toBe(PE("unsigned"));
  // windowsSign: false opts out; a failing signer leaves nothing under the release name.
  release({ version: "2.0.0", artifacts: [`win32-x64=${app}`], privateKey: keys.privateKey, outDir: join(project, "plain"), signRunner, windowsSign: false });
  expect(readFileSync(join(project, "plain", "App-2.0.0-win32-x64.exe"), "utf8")).toBe(PE("unsigned"));
  const failing = join(project, "dist", "fail.exe");
  writeFileSync(failing, PE("unsigned"));
  expect(() => release({ version: "2.0.0", artifacts: [`win32-x64=${failing}`], privateKey: keys.privateKey, outDir: out, signRunner })).toThrow("no timestamp");
  expect(existsSync(join(out, "fail-2.0.0-win32-x64.exe"))).toBe(false);
});
