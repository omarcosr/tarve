import { strict as assert } from "node:assert";
import { createHash } from "node:crypto";
import { dirname, resolve } from "node:path";

const [base, local] = process.argv.slice(2).map(path => resolve(path));
if (!base || !local) throw new Error("usage: bun bench/hover-paint/check-captures.ts <main.exe> <branch.exe>");
const results = [];
for (const [scene, renderer] of [
  ["dashboard", "cpu"], ["dashboard", "auto"], ["settings", "auto"],
  ["files", "cpu"], ["small", "auto"], ["scroll", "cpu"], ["scroll", "auto"], ["glass", "auto"],
]) {
  const samples = [];
  for (const [variant, executable] of [["base", base], ["local", local]] as const) {
    const capture = resolve(dirname(executable), `${scene}-${renderer}-${variant}.png`);
    const child = Bun.spawn([executable], {
      env: {
        ...process.env, SCENE: scene, R: renderer, HOVER_SAMPLES: "13",
        HOVER_CAPTURE: capture, TARVE_CPU_DAMAGE_CHECK: "1", TARVE_GPU_DAMAGE_CHECK: "1",
      },
      stdout: "pipe", stderr: "pipe",
    });
    const timeout = setTimeout(() => child.kill(), 25_000);
    const [out, err, code] = await Promise.all([
      new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited,
    ]);
    clearTimeout(timeout);
    assert.equal(code, 0, `${scene} ${renderer} ${variant}: ${out.slice(-500)} ${err.slice(-1200)}`);
    const result = JSON.parse(out.split("\n").find(line => line.startsWith("{"))!);
    assert.equal(result.actions, 13);
    assert(result.busyFrames >= 13);
    samples.push(createHash("sha256").update(new Uint8Array(await Bun.file(capture).arrayBuffer())).digest("hex"));
  }
  assert.equal(samples[0], samples[1], `${scene} ${renderer} final frame differs`);
  results.push({ scene, renderer, sha256: samples[0] });
}
console.log(JSON.stringify(results));
