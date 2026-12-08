import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { dirname, resolve } from "node:path";

const exes = process.argv.slice(2).map(exe => resolve(exe));
if (exes.length !== 2) throw new Error("usage: bun bench/markdown-fence-reuse/check-captures.ts <main.exe> <branch.exe>");
const results = [];
for (const [index, exe] of exes.entries()) {
  const variant = index === 0 ? "base" : "reuse";
  const capture = resolve(dirname(exe), `capture-${variant}`);
  const child = Bun.spawn([exe], {
    env: { ...process.env, R: "cpu", MARKDOWN_BLOCKS: "128", MARKDOWN_CHANGES: "4", AUDIT_CAPTURE_PATH: capture },
    stdout: "pipe", stderr: "pipe",
  });
  const timeout = setTimeout(() => child.kill(), 30_000);
  const [out, err, code] = await Promise.all([
    new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited,
  ]);
  clearTimeout(timeout);
  assert.equal(code, 0, `${variant}: ${out}\n${err}`);
  const line = out.split("\n").find(line => line.startsWith("{"));
  assert(line, `${variant}: no final result`);
  const { finalLength, changes, busyFrames } = JSON.parse(line);
  assert.equal(changes, 4);
  assert(busyFrames >= 4, `${variant}: fewer frames than completed updates`);
  const hashes = await Promise.all(["top", "bottom"].map(async edge => {
    const png = new Uint8Array(await Bun.file(`${capture}-${edge}.png`).arrayBuffer());
    return createHash("sha256").update(png).digest("hex");
  }));
  results.push({ finalLength, hashes });
}
assert.deepEqual(results[0], results[1]);
console.log(JSON.stringify(results[0]));
