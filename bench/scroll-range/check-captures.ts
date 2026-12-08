import { createHash } from "node:crypto";
import { parse, resolve } from "node:path";

const exes = process.argv.slice(2).map(exe => resolve(exe));
if (exes.length !== 2) throw new Error("usage: bun bench/scroll-range/check-captures.ts <before.exe> <range.exe>");
const results: { exe: string; sha256: string }[] = [];
for (const exe of exes) {
  const { dir, name } = parse(exe);
  const capture = resolve(dir, `${name}-scroll.png`);
  const child = Bun.spawn([exe], {
    env: {
      ...process.env,
      SCENE: "scroll",
      R: "auto",
      ROWS: process.env.ROWS ?? "10000",
      CAPTURE: capture,
    },
    stdout: "pipe",
    stderr: "pipe",
  });
  const timer = setTimeout(() => child.kill(), 25000);
  const [out, err, code] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
    child.exited,
  ]);
  clearTimeout(timer);
  if (code !== 0) throw new Error(`${exe}: exit ${code}: ${out}\n${err}`);
  const png = await Bun.file(capture).arrayBuffer();
  const sha256 = createHash("sha256").update(new Uint8Array(png)).digest("hex");
  results.push({ exe, sha256 });
}
console.log(JSON.stringify(results));
if (results[0]?.sha256 !== results[1]?.sha256) throw new Error("The scroll captures differ");
