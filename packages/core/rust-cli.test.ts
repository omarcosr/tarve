import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const cli = join(import.meta.dir, "cli.ts");
const root = mkdtempSync(join(tmpdir(), "tarve-rust-cli-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
mkdirSync(join(root, "app", "src"), { recursive: true });
writeFileSync(join(root, "app", "Cargo.toml"), '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2024"\n');

/** tarve <args> in the temporary folder: these all stop before Cargo runs. */
function tarve(args: string[]) {
  const result = spawnSync(process.execPath, [cli, ...args], { cwd: root, encoding: "utf8", timeout: 60_000 });
  return { status: result.status, stderr: result.stderr };
}

test("a Rust crate is not a snapshot; on Android it takes the build flags on run and dev too, and no JavaScript ones", () => {
  expect(tarve(["snapshot", "app"]).stderr).toContain("run a Rust app with TARVE_SCRIPT, TARVE_SNAPSHOT and TARVE_INSPECT");
  expect(tarve(["build", "app", "--target", "android", "--runtime", "bun"]).stderr).toBe("error: --runtime: not used by tarve build of a Rust app.\n");
  expect(tarve(["dev", "app/Cargo.toml", "--target", "android-arm64", "--", "--flag"]).stderr).toBe("error: tarve dev --target android passes no arguments to the app: drop what follows --.\n");
});

test("flags of JavaScript builds, and build flags on run and dev, are refused for a Rust crate", () => {
  expect(tarve(["build", "app", "--runtime", "txiki", "--smol"]).stderr).toBe("error: --runtime, --smol: not used by tarve build of a Rust app.\n");
  expect(tarve(["run", "app", "--outfile", "x.exe"]).stderr).toBe("error: --outfile: not used by tarve run of a Rust app.\n");
});
