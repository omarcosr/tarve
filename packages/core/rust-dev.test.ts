import { afterAll, expect, test } from "bun:test";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cargoBuild, devLinker, inputKey, userLinkerConfigured } from "./rust-app";
import { rustDevLoop } from "./rust-build";

const root = mkdtempSync(join(tmpdir(), "tarve-rust-dev-test-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));

/** A stand-in for cargo: records its arguments, prints build messages (split across writes) and exits as FAKE_CARGO_EXIT says. */
const fakeCargo = join(root, "fake-cargo.js");
writeFileSync(fakeCargo, `
const { writeFileSync } = require("node:fs");
const args = process.argv.slice(2);
writeFileSync(process.env.FAKE_CARGO_ARGS, JSON.stringify(args));
if (process.env.TARVE_APP_METADATA_FILE) writeFileSync(process.env.FAKE_CARGO_ARGS + ".metadata", process.env.TARVE_APP_METADATA_FILE);
const artifact = (name, kind, executable) => JSON.stringify({ reason: "compiler-artifact", target: { name, kind, src_path: "" }, executable });
const text = [artifact("tarve", ["lib"], null), artifact("helper", ["bin"], "/t/helper.exe"), artifact("app", ["bin"], "/t/release/app.exe"), JSON.stringify({ reason: "build-finished", success: true })].join("\\n") + "\\n";
process.stdout.write(text.slice(0, 50));
setTimeout(() => { process.stdout.write(text.slice(50)); process.exitCode = Number(process.env.FAKE_CARGO_EXIT ?? 0); }, 20);
`);

async function until(condition: () => boolean, what: string): Promise<void> {
  const deadline = Date.now() + 15_000;
  while (!condition()) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise(done => setTimeout(done, 20));
  }
}

test("cargo build: the app binary's executable from Cargo's messages, the profile, target and features as flags", async () => {
  const argsFile = join(root, "args.json");
  process.env.FAKE_CARGO_ARGS = argsFile;
  try {
    const built = await cargoBuild({ manifest: join(root, "Cargo.toml"), bin: "app", profile: "release-dev", triple: "x86_64-unknown-linux-gnu", args: ["--features", "tarve/net"], cargo: [process.execPath, fakeCargo] });
    expect(built.executable).toBe("/t/release/app.exe");
    expect(JSON.parse(readFileSync(argsFile, "utf8"))).toEqual([
      "build", "--manifest-path", join(root, "Cargo.toml"), "--bin", "app", "--profile", "release-dev",
      "--target", "x86_64-unknown-linux-gnu", "--features", "tarve/net", "--message-format=json-render-diagnostics",
    ]);
    await cargoBuild({ manifest: join(root, "Cargo.toml"), bin: "app", profile: "release", env: { TARVE_APP_METADATA_FILE: "/t/app-metadata.json" }, cargo: [process.execPath, fakeCargo] });
    expect(JSON.parse(readFileSync(argsFile, "utf8"))).toContain("--release");
    expect(readFileSync(`${argsFile}.metadata`, "utf8")).toBe("/t/app-metadata.json");
    expect(process.env.TARVE_APP_METADATA_FILE).toBeUndefined();
    // A linker of its own goes to the app's binary alone: cargo rustc, after `--`.
    await cargoBuild({ manifest: join(root, "Cargo.toml"), bin: "app", linker: "rust-lld", cargo: [process.execPath, fakeCargo] });
    expect(JSON.parse(readFileSync(argsFile, "utf8"))).toEqual([
      "rustc", "--manifest-path", join(root, "Cargo.toml"), "--bin", "app", "--message-format=json-render-diagnostics", "--", "-C", "linker=rust-lld",
    ]);
    process.env.FAKE_CARGO_EXIT = "101";
    await expect(cargoBuild({ manifest: join(root, "Cargo.toml"), bin: "app", cargo: [process.execPath, fakeCargo] })).rejects.toThrow("cargo build of app failed (its errors are above).");
    await expect(cargoBuild({ manifest: join(root, "Cargo.toml"), bin: "other", cargo: [process.execPath, "-e", "process.exit(0)"] })).rejects.toThrow("cargo build reported no executable for the binary other.");
  } finally {
    delete process.env.FAKE_CARGO_ARGS;
    delete process.env.FAKE_CARGO_EXIT;
  }
});

test("tarve dev of a Rust app: a save restarts it on the new build, a failed build leaves it running, a panic waits for the next good build", async () => {
  const dir = join(root, "app");
  mkdirSync(join(dir, "src"), { recursive: true });
  const source = join(dir, "src", "main.rs");
  writeFileSync(source, "fn main() {}\n");
  let builds = 0;
  let failing = false;
  const started: { copy: string; content: string; quit: string; exited: boolean }[] = [];
  const loop = rustDevLoop({
    build: async () => {
      if (failing) throw new Error("cargo build of app failed (its errors are above).");
      const executable = join(root, "target", `app-${++builds}.exe`);
      mkdirSync(join(root, "target"), { recursive: true });
      writeFileSync(executable, `build ${builds}`);
      return executable;
    },
    inputs: () => ({ files: new Set([inputKey(source)]), roots: [dir] }),
    start: (copy, env) => {
      // The app: runs until its quit file holds an exit code.
      const quit = join(root, `quit-${started.length + 1}`);
      const child = spawn(process.execPath, ["-e", `const fs = require("node:fs"); setInterval(() => { if (fs.existsSync(${JSON.stringify(quit)})) process.exit(Number(fs.readFileSync(${JSON.stringify(quit)}, "utf8"))); }, 20);`], { env: { ...process.env, ...env }, stdio: "ignore" });
      const run = { copy, content: readFileSync(copy, "utf8"), quit, exited: false };
      child.once("exit", () => { run.exited = true; });
      started.push(run);
      return child;
    },
  });
  await until(() => started.length === 1, "the first start");
  expect(started[0]!.content).toBe("build 1");
  expect(started[0]!.copy).not.toBe(join(root, "target", "app-1.exe"));

  writeFileSync(source, "fn main() { /* 2 */ }\n");
  await until(() => started.length === 2, "the restart after a save");
  expect(started[0]!.exited).toBe(true);
  expect(started[1]!.content).toBe("build 2");
  // The copy of the build the app no longer runs goes once its app has ended.
  await until(() => !existsSync(started[0]!.copy), "the first build's copy to go");

  failing = true;
  writeFileSync(source, "fn main() { broken\n");
  await new Promise(done => setTimeout(done, 500));
  expect(started.length).toBe(2);
  expect(started[1]!.exited).toBe(false);

  // A panic (101): no restart until the next good build.
  writeFileSync(started[1]!.quit, "101");
  await until(() => started[1]!.exited, "the panic");
  await new Promise(done => setTimeout(done, 300));
  expect(started.length).toBe(2);
  // Its build stays the current one until the next good build.
  expect(existsSync(started[1]!.copy)).toBe(true);
  failing = false;
  writeFileSync(source, "fn main() { /* 3 */ }\n");
  await until(() => started.length === 3, "the start after the fix");
  expect(started[2]!.content).toBe("build 3");
  await until(() => !existsSync(started[1]!.copy), "the second build's copy to go");

  writeFileSync(started[2]!.quit, "0");
  expect(await loop).toBe(0);
  expect(existsSync(started[2]!.copy)).toBe(false);
}, 60_000);

// Configurations above the test's folder (a user's ~/.cargo/config.toml naming a linker) would answer for it.
const machineLinker = userLinkerConfigured(join(root, "Cargo.toml"), { CARGO_HOME: join(root, "no-cargo-home") });

test.skipIf(machineLinker)("the debug builds' linker: rust-lld on Windows unless a Cargo configuration, CARGO_TARGET_*_LINKER or rustflags choose one", () => {
  const crate = join(root, "workspace", "linked");
  mkdirSync(join(crate, ".cargo"), { recursive: true });
  const manifest = join(crate, "Cargo.toml");
  writeFileSync(manifest, "[package]\nname = \"linked\"\n");
  const home = join(root, "cargo-home");
  mkdirSync(home, { recursive: true });
  const env = { CARGO_HOME: home };
  // A comment or another key naming no linker leaves the pick to Tarve.
  writeFileSync(join(crate, ".cargo", "config.toml"), '# linker = "x"\n[target.x86_64-pc-windows-msvc]\nrustflags = ["-C", "target-feature=+crt-static"] # not a linker\n');
  expect(userLinkerConfigured(manifest, env)).toBe(false);
  expect(devLinker(manifest, env)).toBe(process.platform === "win32" ? "rust-lld" : undefined);
  // The user's own choice, in any configuration Cargo reads for the crate or in its environment, stays.
  mkdirSync(join(root, "workspace", ".cargo"), { recursive: true });
  writeFileSync(join(root, "workspace", ".cargo", "config.toml"), "[target.'cfg(windows)']\nlinker = \"lld-link\"\n");
  expect(userLinkerConfigured(manifest, env)).toBe(true);
  expect(devLinker(manifest, env)).toBeUndefined();
  rmSync(join(root, "workspace", ".cargo"), { recursive: true });
  writeFileSync(join(home, "config.toml"), "target.x86_64-pc-windows-msvc.linker = 'link.exe'\n");
  expect(userLinkerConfigured(manifest, env)).toBe(true);
  rmSync(join(home, "config.toml"));
  expect(userLinkerConfigured(manifest, { ...env, CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER: "link.exe" })).toBe(true);
  expect(userLinkerConfigured(manifest, { ...env, RUSTFLAGS: "-Clinker=lld-link" })).toBe(true);
  expect(userLinkerConfigured(manifest, { ...env, RUSTFLAGS: "-Ctarget-cpu=native" })).toBe(false);
});
