// Builds scripts/txiki-shims-entry.ts as a txiki.js executable and checks every node:* shim inside it.
import { chmodSync, existsSync, linkSync, statSync, writeFileSync } from "node:fs";
import { mkdir, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { build } from "../packages/core/build";
import { buildNative } from "./native";
import { removeDirectory } from "./remove-directory";

const root = resolve(import.meta.dir, "..");
await mkdir(join(root, "work"), { recursive: true });
const directory = await mkdtemp(join(root, "work/txiki shims "));
// For fs.linkSync's errors: a folder no one may add files to, on the device of the temporary folder the
// executable works in (another device would fail with EXDEV first), and one on another device (the
// repository's on CI and the remote runner, tmpfs on Linux).
const readOnly = await mkdtemp(join(tmpdir(), "tarve-txiki-shims-read-only-"));
try {
  const executable = join(directory, "Shims.exe");
  await build({ entrypoint: join(root, "scripts/txiki-shims-entry.ts"), outfile: executable, runtime: "txiki", nativeLibrary: await buildNative(true) });
  const report = join(directory, "report.json");
  if (process.platform === "win32") {
    if (Bun.spawnSync(["icacls", readOnly, "/deny", "*S-1-1-0:(WD,AD)"], { stdout: "ignore" }).exitCode !== 0) throw new Error("icacls could not deny writes to the read-only folder");
  } else {
    chmodSync(readOnly, 0o555);
  }
  // An elevated or root process may still link files there, and so may the executable.
  writeFileSync(`${readOnly}.bin`, "");
  const refused = (() => { try { linkSync(`${readOnly}.bin`, join(readOnly, "probe")); return false; } catch { return true; } })();
  if (!refused) console.log(`[txiki shims] fs.linkSync EACCES not checked: this process may add files to ${readOnly} anyway`);
  const device = statSync(tmpdir()).dev;
  const elsewhere = [directory, "/dev/shm"].find(path => existsSync(path) && statSync(path).dev !== device);
  const otherDevice = elsewhere === undefined ? "" : elsewhere === directory ? directory : await mkdtemp(join(elsewhere, "tarve-txiki-shims-"));
  if (!otherDevice) console.log(`[txiki shims] fs.linkSync EXDEV not checked: ${tmpdir()} and ${directory} are on one device`);
  // HTTP endpoints for the fetch checks (the txiki.js fetch shim, txiki/fetch.ts).
  const server = Bun.serve({ port: 0, async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === "/echo") {
      const headers: Record<string, string[]> = {};
      request.headers.forEach((value, name) => { (headers[name] ??= []).push(value); });
      return Response.json({ method: request.method, headers, body: await request.text() });
    }
    if (url.pathname === "/gzip") return new Response(Bun.gzipSync(new TextEncoder().encode("zipped ".repeat(200))), { headers: { "content-encoding": "gzip" } });
    if (url.pathname === "/chunked") return new Response(new ReadableStream({ async start(controller) { for (const part of ["a", "b", "c"]) { controller.enqueue(new TextEncoder().encode(part)); await Bun.sleep(20); } controller.close(); } }));
    if (url.pathname === "/redirect") return new Response(null, { status: Number(url.searchParams.get("status")), headers: { location: "/echo" } });
    if (url.pathname === "/cookies") { const headers = new Headers(); headers.append("set-cookie", "a=1"); headers.append("set-cookie", "b=2"); return new Response("ok", { headers }); }
    if (url.pathname === "/no-length") return new Response(new ReadableStream({ start(controller) { controller.enqueue(new TextEncoder().encode("streamed")); controller.close(); } }), { headers: { "content-length": "bogus" } });
    if (url.pathname === "/slow") { await Bun.sleep(3000); return new Response("late"); }
    return new Response("missing", { status: 404, statusText: "Not Found" });
  } });
  // Node.js, whose error codes the node:fs shim gives.
  const node = Bun.which("node");
  if (!node) throw new Error("node is not on PATH: the txiki.js shim checks compare node:fs with it");
  const child = Bun.spawn([executable, report, `http://127.0.0.1:${server.port}`, otherDevice, refused ? readOnly : "", node], { stdout: "inherit", stderr: "inherit" });
  const exited = await child.exited;
  server.stop(true);
  if (otherDevice && otherDevice !== directory) await rm(otherDevice, { recursive: true, force: true });
  if (exited !== 0) throw new Error("The txiki.js shim executable failed");
  const result = await Bun.file(report).json();
  console.log(JSON.stringify(result, null, 2));
  if (result.result !== "PASS") process.exit(1);
} finally {
  await removeDirectory(directory);
  await rm(readOnly, { recursive: true, force: true });
  await rm(`${readOnly}.bin`, { force: true });
}
