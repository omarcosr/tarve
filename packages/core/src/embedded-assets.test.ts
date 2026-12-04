import { expect, test } from "bun:test";
import { createHash, randomUUID } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { assetCacheRoot, materializeAsset, repairAsset } from "./embedded-assets";

function source(content: string) {
  const directory = mkdtempSync(join(tmpdir(), "tarve-asset-src-"));
  const path = join(directory, "lib.bin");
  writeFileSync(path, content);
  const bytes = Buffer.from(content);
  return { path, digest: { sha256: createHash("sha256").update(bytes).digest("hex"), size: bytes.length } };
}

test("a build-time digest extracts once and reuses the copy without reading the source", () => {
  const asset = source(`native ${randomUUID()}`);
  const extracted = materializeAsset(asset.path, "lib.bin", asset.digest);
  expect(readFileSync(extracted, "utf8")).toBe(readFileSync(asset.path, "utf8"));
  rmSync(asset.path);
  // A second launch has an empty in-memory cache; emulate it with a new key.
  expect(materializeAsset(`${asset.path}-relaunch`, "lib.bin", asset.digest)).toBe(extracted);
  rmSync(join(extracted, ".."), { recursive: true, force: true });
});

test("a copy with the wrong size is rewritten from the embedded bytes", () => {
  const asset = source(`native ${randomUUID()}`);
  const extracted = materializeAsset(asset.path, "lib.bin", asset.digest);
  writeFileSync(extracted, "x");
  const relaunch = `${asset.path}-relaunch`;
  writeFileSync(relaunch, readFileSync(asset.path));
  expect(materializeAsset(relaunch, "lib.bin", asset.digest)).toBe(extracted);
  expect(readFileSync(extracted, "utf8")).toBe(readFileSync(asset.path, "utf8"));
  rmSync(join(extracted, ".."), { recursive: true, force: true });
});

test("a cached copy damaged at the right size is extracted again once when repaired", () => {
  const asset = source(`native ${randomUUID()}`);
  const extracted = materializeAsset(asset.path, "lib.bin", asset.digest);
  writeFileSync(extracted, "x".repeat(asset.digest.size));
  expect(repairAsset(extracted)).toBe(true);
  expect(readFileSync(extracted, "utf8")).toBe(readFileSync(asset.path, "utf8"));
  expect(repairAsset(extracted)).toBe(false);
  expect(repairAsset(join(tmpdir(), "not-an-asset.bin"))).toBe(false);
  rmSync(join(extracted, ".."), { recursive: true, force: true });
});

/** Runs `body` as on Linux with these environment variables, then puts the process back. */
function asLinux(env: Record<string, string>, body: () => void) {
  const platform = Object.getOwnPropertyDescriptor(process, "platform")!;
  const saved = Object.fromEntries(Object.keys(env).map(name => [name, process.env[name]]));
  try {
    Object.defineProperty(process, "platform", { value: "linux" });
    Object.assign(process.env, env);
    body();
  } finally {
    Object.defineProperty(process, "platform", platform);
    for (const [name, value] of Object.entries(saved)) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
  }
}

test("the asset cache is per user: XDG_CACHE_HOME or ~/.cache on POSIX, never the shared /tmp", () => {
  const home = mkdtempSync(join(tmpdir(), "tarve-home-"));
  asLinux({ XDG_CACHE_HOME: join(home, "xdg") }, () => {
    expect(assetCacheRoot()).toBe(join(home, "xdg", "tarve", "assets"));
    process.env.XDG_CACHE_HOME = "relative/cache";
    expect(assetCacheRoot()).toBe(join(homedir(), ".cache", "tarve", "assets"));
  });
  rmSync(home, { recursive: true, force: true });
});

test.skipIf(process.platform === "win32")("a home that is not writable puts the cache in this user's own 0700 temporary directory", () => {
  const home = mkdtempSync(join(tmpdir(), "tarve-home-"));
  const notADirectory = join(home, "file");
  writeFileSync(notADirectory, "");
  asLinux({ XDG_CACHE_HOME: notADirectory }, () => {
    const root = assetCacheRoot();
    expect(root).toBe(join(tmpdir(), `tarve-assets-${process.getuid!()}`));
    const stat = statSync(root);
    expect([stat.uid, stat.mode & 0o777]).toEqual([process.getuid!(), 0o700]);
    const asset = source(`native ${randomUUID()}`);
    expect(materializeAsset(asset.path, "lib.bin", asset.digest)).toBe(join(root, asset.digest.sha256, "lib.bin"));
  });
  rmSync(home, { recursive: true, force: true });
});

test("embedded bytes that do not match the build-time digest are rejected", () => {
  const asset = source(`native ${randomUUID()}`);
  const stale = { sha256: "0".repeat(64), size: 1 };
  expect(() => materializeAsset(asset.path, "lib.bin", stale)).toThrow("build-time digest");
});
