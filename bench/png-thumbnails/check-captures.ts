import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { basename, dirname, resolve } from "node:path";

/** Usage: bun bench/png-thumbnails/check-captures.ts <probe.exe> <probe.exe>: both draw the same pixels. */
const exes = process.argv.slice(2).map(exe => resolve(exe));
if (exes.length !== 2) throw new Error("usage: bun bench/png-thumbnails/check-captures.ts <probe.exe> <probe.exe>");
const matches = [];
for (const scene of ["png8", "png16", "rgb8", "rgb16", "odd8"]) {
  const hashes = [];
  for (const exe of exes) {
    const file = resolve(dirname(exe), `capture-${scene}-${basename(exe, ".exe")}.png`);
    const child = Bun.spawn([exe], {
      env: { ...process.env, SCENE: scene, R: "cpu", AUDIT_CAPTURE_PATH: file },
      stdout: "pipe", stderr: "pipe",
    });
    const timeout = setTimeout(() => child.kill(), 25_000);
    const [out, err, code] = await Promise.all([
      new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited,
    ]);
    clearTimeout(timeout);
    assert.equal(code, 0, `${scene} ${exe}: ${out}\n${err}`);
    hashes.push(createHash("sha256").update(new Uint8Array(await Bun.file(file).arrayBuffer())).digest("hex"));
  }
  assert.equal(hashes[0], hashes[1], `Pixels differ for ${scene}`);
  matches.push({ scene, sha256: hashes[0] });
}
console.log(JSON.stringify(matches));
