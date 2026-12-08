import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { dirname, parse, resolve } from "node:path";

const exes = process.argv.slice(2).map(exe => resolve(exe));
if (exes.length !== 2) throw new Error("usage: bun bench/stable-text-layout/check.ts <main.exe> <branch.exe>");
const runs: { geometry: unknown; captures: string[] }[] = [];
for (const exe of exes) {
  const prefix = resolve(dirname(exe), `layout-${parse(exe).name}`);
  const child = Bun.spawn([exe], {
    env: { ...process.env, CAPTURE_PREFIX: prefix },
    stdout: "pipe",
    stderr: "pipe",
  });
  const timeout = setTimeout(() => child.kill(), 20000);
  const [out, error, exit] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ]);
  clearTimeout(timeout);
  assert.equal(exit, 0, error);
  const geometry: unknown[] = JSON.parse(out);
  const captures = await Promise.all(geometry.map(async (_, index) => {
    const pixels = new Uint8Array(await Bun.file(`${prefix}-${index}.png`).arrayBuffer());
    return createHash("sha256").update(pixels).digest("hex");
  }));
  runs.push({ geometry, captures });
}
assert.deepEqual(runs[0], runs[1]);
console.log(JSON.stringify({ views: runs[0]!.captures.length, captures: runs[0]!.captures }));
