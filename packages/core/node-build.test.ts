import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, rmSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { nativePath } from "./src/bridge/runtime";
import { buildNode } from "./node-build";
import { encodePng } from "./src/png";
import { hostBuildTarget, targetConfig } from "./targets";
import { NtExecutable, NtExecutableResource, Resource } from "resedit";

const node = Bun.which("node");
const version = node ? spawnSync(node, ["--version"], { encoding: "utf8" }).stdout.trim() : "";
const supported = /^v(?:2[7-9]|[3-9]\d)\.|^v26\.(?:1\d|[2-9]\d)\./.test(version);

/** Runs the built app; a failure shows how long it ran and what it printed. */
function runApp(outfile: string, env?: NodeJS.ProcessEnv): string {
  const started = performance.now();
  const result = spawnSync(outfile, { encoding: "utf8", timeout: 30_000, env });
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  if (!result.stdout?.includes("tarve-node-ready")) {
    throw new Error(`App did not report ready after ${seconds}s (status ${result.status}, signal ${result.signal}, ${result.error?.message ?? "no spawn error"})\nstdout: ${result.stdout}\nstderr: ${result.stderr}`);
  }
  return result.stdout;
}

test("a Node.js single executable for macOS is refused before anything builds", async () => {
  const entrypoint = resolve(import.meta.dirname, "../../examples/node-smoke/node-smoke.tsx");
  await expect(buildNode({ entrypoint, target: "darwin-arm64" })).rejects.toThrow("--runtime node cannot build a macOS app yet");
});

const darwin = process.platform === "darwin";
test.skipIf(!supported || darwin)(`Node SEA runs the same native TSX app without Bun${darwin ? " (skipped: buildNode refuses macOS, the test above)" : ""}`, async () => {
  let library: string;
  try { library = nativePath(); } catch { return; }
  if (!existsSync(library)) return;
  const directory = mkdtempSync(join(tmpdir(), "tarve-node-smoke-"));
  try {
    const outfile = join(directory, process.platform === "win32" ? "App.exe" : "App");
    await buildNode({
      entrypoint: resolve(import.meta.dirname, "../../examples/node-smoke/node-smoke.tsx"),
      outfile,
      nativeLibrary: library,
      nodeExecutable: node ?? undefined,
    });
    // The library loads from the asset cache, not from a temporary copy that is rescanned on every launch.
    const temp = join(directory, "temp");
    mkdirSync(temp);
    expect(runApp(outfile, { ...process.env, TEMP: temp, TMP: temp, XDG_CACHE_HOME: temp })).toContain("tarve-node-ready");
    const sha256 = createHash("sha256").update(readFileSync(library)).digest("hex");
    const cache = process.platform === "win32" ? join(temp, "tarve-assets") : join(temp, "tarve", "assets");
    expect(existsSync(join(cache, sha256, targetConfig(hostBuildTarget()!).nativeName))).toBe(true);
    // Rebuilding over an existing executable succeeds, as with Bun builds.
    // with every metadata field, and an icon.
    const icon = join(directory, "icon.png");
    writeFileSync(icon, encodePng(new Uint8Array(64 * 64 * 4).fill(200), 64, 64));
    await buildNode({
      entrypoint: resolve(import.meta.dirname, "../../examples/node-smoke/node-smoke.tsx"), outfile, nativeLibrary: library, nodeExecutable: node ?? undefined,
      name: "Smoke", version: "2.3.4", description: "Node smoke app", publisher: "Acme", copyright: "© Acme", icon, appId: "Acme.Smoke",
    });
    expect(runApp(outfile)).toContain("tarve-node-ready");
    if (process.platform === "win32") {
      // Same identity as a Bun-compiled app: GUI subsystem (no console window) and Tarve metadata.
      const binary = readFileSync(outfile);
      expect(binary.readUInt16LE(binary.readUInt32LE(0x3c) + 24 + 68)).toBe(2);
      const info = Resource.VersionInfo.fromEntries(NtExecutableResource.from(NtExecutable.from(binary, { ignoreCert: true })).entries)[0]!;
      const strings = info.getStringValues(info.getAllLanguagesForStringValues()[0]!);
      expect(strings.FileDescription).toBe("Node smoke app");
      expect(strings.ProductName).toBe("Smoke");
      expect(strings.CompanyName).toBe("Acme");
      expect(strings.LegalCopyright).toBe("© Acme");
      expect(strings.ProductVersion).toBe("2.3.4.0");
      const resources = NtExecutableResource.from(NtExecutable.from(binary, { ignoreCert: true }));
      const group = Resource.IconGroupEntry.fromEntries(resources.entries)[0]!;
      expect(group.icons.map(entry => entry.width || 256)).toEqual([16, 20, 24, 32, 40, 48, 64]);
    }
  } finally {
    // Windows may hold the just-exited executable for a moment (EBUSY): retry instead of failing the test.
    rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}, 150_000);
