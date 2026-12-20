// Runs inside a txiki.js executable (see smoke-txiki-shims.ts): exercises each node:* shim.
import { spawn, spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { EventEmitter, once } from "node:events";
import { accessSync, closeSync, constants, copyFileSync, createWriteStream, existsSync, linkSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readSync, renameSync, rmSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { cpus, freemem, release, tmpdir, totalmem } from "node:os";
import { createServer, connect } from "node:net";
import { basename, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { deflateSync, gunzipSync, gzipSync, inflateSync } from "node:zlib";
import { openPluginLibrary } from "../packages/core/src/plugins/ffi";
import { threadsafeCallback } from "../packages/core/src/threadsafe";

const results: Record<string, unknown> = {};
const check = (name: string, ok: boolean, detail?: unknown) => { results[name] = ok ? true : { failed: detail }; };

const root = mkdtempSync(join(tmpdir(), "tarve-txiki-shims-"));
try {
  mkdirSync(join(root, "a", "b"), { recursive: true });
  writeFileSync(join(root, "a", "b", "f.txt"), "héllo");
  check("fs.readFileSync", readFileSync(join(root, "a", "b", "f.txt"), "utf8") === "héllo");
  check("fs.statSync", statSync(join(root, "a", "b", "f.txt")).size === 6 && statSync(join(root, "a")).isDirectory());
  renameSync(join(root, "a", "b", "f.txt"), join(root, "a", "g.txt"));
  check("fs.readdirSync", JSON.stringify(readdirSync(join(root, "a")).sort()) === JSON.stringify(["b", "g.txt"]), readdirSync(join(root, "a")));
  let exclusive = false;
  try { writeFileSync(join(root, "a", "g.txt"), "x", { flag: "wx" }); } catch { exclusive = true; }
  check("fs.writeFileSync wx", exclusive);
  // The error codes of a failed open or unlink are the call's own, as Node.js answers them (its
  // node:fs run on the same file): "wx" creates only a new file, in one step, never through a link
  // at the path, even one to nothing (there the file is absent, the open fails all the same).
  const node = process.argv[6]!;
  const viaNode = (operation: "wx" | "unlink", path: string) => spawnSync(node, ["-e", `const fs = require("node:fs"); try { ${operation === "wx" ? "fs.closeSync(fs.openSync(process.argv[1], 'wx'))" : "fs.unlinkSync(process.argv[1])"}; console.log("done"); } catch (error) { console.log(error.code); }`, path], { encoding: "utf8", windowsHide: true }).stdout.trim();
  const viaShim = (operation: "wx" | "unlink", path: string) => {
    try {
      if (operation === "wx") closeSync(openSync(path, "wx"));
      else unlinkSync(path);
      return "done";
    } catch (error) {
      return (error as { code?: string }).code ?? "thrown";
    }
  };
  const existing = { node: viaNode("wx", join(root, "a", "g.txt")), shim: viaShim("wx", join(root, "a", "g.txt")) };
  let linked = { node: "not a link", shim: "not a link", target: false };
  if (process.platform !== "win32") {
    spawnSync("ln", ["-s", join(root, "a", "target.txt"), join(root, "a", "link.txt")]);
    linked = { node: viaNode("wx", join(root, "a", "link.txt")), shim: viaShim("wx", join(root, "a", "link.txt")), target: existsSync(join(root, "a", "target.txt")) };
  }
  check("fs.openSync wx", existing.node === "EEXIST" && existing.shim === existing.node && readFileSync(join(root, "a", "g.txt"), "utf8") === "héllo" && linked.shim === linked.node && !linked.target, { existing, linked });
  // A file open here (the C runtime shares no deletion: on Windows it cannot be deleted meanwhile).
  const heldUnlink = (via: typeof viaShim) => {
    writeFileSync(join(root, "a", "held.txt"), "x");
    const held = openSync(join(root, "a", "held.txt"), "r");
    const answer = via("unlink", join(root, "a", "held.txt"));
    closeSync(held);
    return { answer, left: existsSync(join(root, "a", "held.txt")) };
  };
  const unlinked = { node: heldUnlink(viaNode), shim: heldUnlink(viaShim) };
  check("fs.unlinkSync open file", unlinked.node.answer !== "" && JSON.stringify(unlinked.shim) === JSON.stringify(unlinked.node), unlinked);
  if (existsSync(join(root, "a", "held.txt"))) unlinkSync(join(root, "a", "held.txt"));
  let missingDirectory = "";
  try { readdirSync(join(root, "missing")); } catch (error) { missingDirectory = (error as { code?: string }).code ?? "thrown"; }
  check("fs.readdirSync missing", missingDirectory === "ENOENT", missingDirectory);
  rmSync(join(root, "a", "g.txt"));
  check("fs.rmSync", !existsSync(join(root, "a", "g.txt")));
  mkdirSync(join(root, "tree", "deep"), { recursive: true });
  writeFileSync(join(root, "tree", "deep", "f.txt"), "x");
  rmSync(join(root, "tree"), { recursive: true });
  check("fs.rmSync recursive", !existsSync(join(root, "tree")));
  // What the updater uses: access, descriptors with a position, copies, a write stream.
  writeFileSync(join(root, "h.bin"), "0123456789");
  let noAccess = "";
  try { accessSync(join(root, "missing"), constants.W_OK); } catch (error) { noAccess = (error as { code?: string }).code ?? "thrown"; }
  accessSync(join(root, "h.bin"), constants.R_OK | constants.W_OK);
  accessSync(root, constants.W_OK);
  check("fs.accessSync", noAccess === "ENOENT", noAccess);
  const fd = openSync(join(root, "h.bin"), "r");
  const head = new Uint8Array(8);
  const headRead = readSync(fd, head, 2, 4, 3);
  closeSync(fd);
  check("fs.openSync readSync closeSync", headRead === 4 && Buffer.from(head.subarray(2, 6)).toString() === "3456" && head[0] === 0, [headRead, [...head]]);
  copyFileSync(join(root, "h.bin"), join(root, "copy.bin"));
  let copyExclusive = "";
  try { copyFileSync(join(root, "h.bin"), join(root, "copy.bin"), constants.COPYFILE_EXCL); } catch (error) { copyExclusive = (error as { code?: string }).code ?? "thrown"; }
  check("fs.copyFileSync", readFileSync(join(root, "copy.bin"), "utf8") === "0123456789" && copyExclusive === "EEXIST", copyExclusive);
  linkSync(join(root, "copy.bin"), join(root, "link.bin"));
  let linkExisting = "";
  try { linkSync(join(root, "copy.bin"), join(root, "link.bin")); } catch (error) { linkExisting = (error as { code?: string }).code ?? "thrown"; }
  // One file under two names: a write through one name shows through the other.
  writeFileSync(join(root, "copy.bin"), "linked");
  check("fs.linkSync", readFileSync(join(root, "link.bin"), "utf8") === "linked" && linkExisting === "EEXIST", linkExisting);
  // Node.js's errors: path is the existing file, dest the new name; a folder this user may not
  // write to is EACCES, but EPERM on Windows (libuv's name for ERROR_ACCESS_DENIED).
  const [otherDevice, readOnly] = [process.argv[4]!, process.argv[5]!];
  const linkError = (existing: string, path: string) => {
    try {
      linkSync(existing, path);
      return "linked";
    } catch (error) {
      const { code, path: from, dest } = error as { code?: string; path?: string; dest?: string };
      return from === existing && dest === path ? code : `${code} path=${from} dest=${dest}`;
    }
  };
  const linkErrors = {
    "missing file": linkError(join(root, "missing.bin"), join(root, "missing-link.bin")),
    "missing folder": linkError(join(root, "copy.bin"), join(root, "missing", "link.bin")),
    "existing name": linkError(join(root, "copy.bin"), join(root, "link.bin")),
    ...(readOnly ? { "read-only folder": linkError(join(root, "copy.bin"), join(readOnly, "link.bin")) } : {}),
    ...(otherDevice ? { "other device": linkError(join(root, "copy.bin"), join(otherDevice, "link.bin")) } : {}),
  };
  const linkExpected = {
    "missing file": "ENOENT", "missing folder": "ENOENT", "existing name": "EEXIST",
    ...(readOnly ? { "read-only folder": process.platform === "win32" ? "EPERM" : "EACCES" } : {}),
    ...(otherDevice ? { "other device": "EXDEV" } : {}),
  };
  check("fs.linkSync errors", JSON.stringify(linkErrors) === JSON.stringify(linkExpected), linkErrors);
  const stream = createWriteStream(join(root, "stream.bin"), { mode: 0o755 });
  const writes = [stream.write("ab"), stream.write(Buffer.from("cd"))];
  await new Promise<void>((resolve, reject) => stream.end((error?: Error | null) => error ? reject(error) : resolve()));
  check("fs.createWriteStream", writes.every(Boolean) && readFileSync(join(root, "stream.bin"), "utf8") === "abcd" && stream.bytesWritten === 4, { writes, bytes: stream.bytesWritten });

  await mkdir(join(root, "p"), { recursive: true });
  await writeFile(join(root, "p", "x.json"), JSON.stringify({ ok: 1 }));
  check("fs/promises", JSON.parse(await readFile(join(root, "p", "x.json"), "utf8")).ok === 1 && (await readdir(join(root, "p")))[0] === "x.json");

  check("os", cpus().length > 0 && totalmem() > freemem() && freemem() > 0 && /^\d+\.\d+/.test(release()), { cpus: cpus().length, totalmem: totalmem(), freemem: freemem(), release: release() });
  check("crypto", createHash("sha256").update("abc").digest("hex") === "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad" && randomUUID().length === 36);
  check("path", basename(join("a", "b.txt")) === "b.txt");
  // node:zlib through the native library: Node.js's bytes for "hello", a 1 MiB stream that inflates
  // past the first output buffer, a view at an offset, and data that is not zlib.
  const zeros = new Uint8Array(1 << 20);
  const hello = Buffer.from("789ccb48cdc9c90700062c0215", "hex");
  let corrupt = "accepted";
  try { inflateSync(Buffer.from("not zlib")); } catch (error) { corrupt = (error as Error).message; }
  check("zlib", Buffer.from(deflateSync(Buffer.from("hello"))).toString("hex") === hello.toString("hex")
    && Buffer.from(inflateSync(hello)).toString() === "hello"
    && inflateSync(deflateSync(zeros, { level: 9 })).length === zeros.length
    && Buffer.from(inflateSync(Buffer.concat([Buffer.from("xx"), hello]).subarray(2))).toString() === "hello"
    && corrupt.startsWith("zlib.inflateSync: invalid zlib data"),
    { hello: Buffer.from(deflateSync(Buffer.from("hello"))).toString("hex"), corrupt });
  // gzip: Node.js's bytes for "hello" (the OS byte is 0a on Windows, 03 on Linux), joined members, damage.
  const gzipped = Buffer.from(`1f8b08000000000000${process.platform === "win32" ? "0a" : "03"}cb48cdc9c9070086a6103605000000`, "hex");
  let damaged = "accepted";
  try { gunzipSync(Buffer.from("not gzip")); } catch (error) { damaged = (error as Error).message; }
  check("zlib gzip", Buffer.from(gzipSync(Buffer.from("hello"))).toString("hex") === gzipped.toString("hex")
    && Buffer.from(gunzipSync(gzipped)).toString() === "hello"
    && gunzipSync(gzipSync(zeros, { level: 9 })).length === zeros.length
    && Buffer.from(gunzipSync(Buffer.concat([gzipSync(Buffer.from("ab")), gzipSync(Buffer.from("cd"))]))).toString() === "abcd"
    && damaged === "zlib.gunzipSync: incorrect header check",
    { gzip: Buffer.from(gzipSync(Buffer.from("hello"))).toString("hex"), damaged });
  check("Buffer", Buffer.from("hi").toString("base64") === "aGk=");
  // Windows strings: UTF-16LE in Buffer and TextDecoder, windows-1252 for "latin1", as on Bun and Node.js.
  const utf16 = Buffer.from("hé€😀", "utf16le");
  check("Buffer utf16le", utf16.toString("hex") === "6800e900ac203dd800de" && utf16.toString("ucs2") === "hé€😀", utf16.toString("hex"));
  const decoded = [new TextDecoder("utf-16le").decode(utf16), new TextDecoder("latin1").decode(new Uint8Array([0x68, 0x80, 0xe9]))];
  check("TextDecoder utf-16le latin1", decoded[0] === "hé€😀" && decoded[1] === "h€é", decoded);
  check("Intl", new Intl.NumberFormat("en-US").format(1234567.891) === "1,234,567.891" && new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" }).format(new Date(2026, 9, 15)) === "Oct 15",
    [new Intl.NumberFormat("en-US").format(1234567.891), new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" }).format(new Date(2026, 9, 15))]);

  const emitter = new EventEmitter();
  setTimeout(() => emitter.emit("ready", 7), 1);
  check("events.once", (await once(emitter, "ready"))[0] === 7);
  const started = Date.now();
  await sleep(20);
  check("timers/promises", Date.now() - started >= 15);

  const command = process.platform === "win32" ? ["cmd", ["/c", "echo one&& echo two"]] as const : ["sh", ["-c", "echo one; echo two"]] as const;
  const child = spawn(command[0], [...command[1]], { stdio: ["ignore", "pipe", "ignore"] });
  let output = "";
  for await (const chunk of child.stdout!) output += chunk.toString();
  const [code] = child.exitCode !== null ? [child.exitCode] : await once(child, "exit");
  check("child_process.spawn", code === 0 && output.replace(/\r/g, "") === "one\ntwo\n", { code, output });
  // spawnSync (CreateProcessW / posix_spawnp): output, exit code, cwd, env, a missing command, the timeout.
  const windows = process.platform === "win32";
  const shell = (script: string) => windows ? ["cmd.exe", ["/d", "/s", "/c", script]] as const : ["sh", ["-c", script]] as const;
  const [shellCommand, shellArgs] = shell(windows ? "echo out& echo err 1>&2& exit /b 3" : "echo out; echo err >&2; exit 3");
  const sync = spawnSync(shellCommand, [...shellArgs], { encoding: "utf8", windowsHide: true });
  check("child_process.spawnSync", sync.status === 3 && sync.signal === null && sync.stdout.trim() === "out" && sync.stderr.trim() === "err" && !sync.error && sync.pid > 0, { status: sync.status, stdout: sync.stdout, stderr: sync.stderr, error: sync.error?.message });
  if (windows) {
    // spawn with windowsHide (CreateProcessW + CREATE_NO_WINDOW, named pipes): stdin, stdout,
    // stderr, the exit code, kill and a missing command, as with tjs.spawn.
    const hidden = spawn("cmd.exe", ["/d", "/s", "/c", "set /p LINE=& call echo got %LINE%& echo err 1>&2& exit /b 4"], { windowsHide: true });
    let hiddenOut = "", hiddenErr = "";
    hidden.stdout!.on("data", chunk => { hiddenOut += chunk.toString(); });
    hidden.stderr!.on("data", chunk => { hiddenErr += chunk.toString(); });
    hidden.stdin!.end("hello\r\n");
    const [hiddenCode] = await once(hidden, "exit");
    await new Promise(resolve => setTimeout(resolve, 50));
    check("child_process.spawn windowsHide", hiddenCode === 4 && hiddenOut.trim() === "got hello" && hiddenErr.trim() === "err" && hidden.pid! > 0, { hiddenCode, hiddenOut, hiddenErr });
    const sleeper = spawn("ping", ["-n", "30", "127.0.0.1"], { stdio: "ignore", windowsHide: true });
    const sleeperStarted = Date.now();
    setTimeout(() => sleeper.kill(), 100);
    const [killedCode, killedSignal] = await once(sleeper, "exit");
    check("child_process.spawn windowsHide kill", killedCode === null && killedSignal === "SIGTERM" && Date.now() - sleeperStarted < 3000, { killedCode, killedSignal });
    const missing = spawn("tarve-no-such-command", [], { windowsHide: true });
    const [missingError] = await once(missing, "error");
    check("child_process.spawn windowsHide ENOENT", (missingError as { code?: string }).code === "ENOENT", (missingError as Error).message);
    // threadsafeCallback: a system thread (CreateThread) calls it; the callback runs here.
    const received: unknown[] = [];
    const callback = threadsafeCallback((value: unknown) => { received.push(value); }, { args: ["u64"] });
    const kernel32 = openPluginLibrary("kernel32.dll", {
      CreateThread: { args: ["ptr", "u64", "ptr", "ptr", "u32", "ptr"], returns: "ptr" },
      CloseHandle: { args: ["ptr"], returns: "i32" },
    });
    const thread = kernel32.symbols.CreateThread(0, 0, callback.pointer, 4242n, 0, 0);
    kernel32.symbols.CloseHandle(thread);
    for (let tries = 0; tries < 200 && !received.length; tries++) await sleep(10);
    callback.close();
    check("threadsafeCallback from another thread", received.length === 1 && received[0] === 4242n, received.map(String));
  }
  const [envCommand, envArgs] = shell(windows ? "echo %TARVE_SHIM%& cd" : "echo $TARVE_SHIM; pwd");
  const placed = spawnSync(envCommand, [...envArgs], { encoding: "utf8", cwd: root, env: { ...process.env, TARVE_SHIM: "shim-env" }, windowsHide: true });
  const placedLines = placed.stdout.trim().split(/\r?\n/);
  check("child_process.spawnSync cwd env", placed.status === 0 && placedLines[0] === "shim-env" && placedLines[1]!.endsWith(basename(root)), placed.stdout);
  const absent = spawnSync("tarve-no-such-command", ["x"], { encoding: "utf8" });
  check("child_process.spawnSync ENOENT", (absent.error as { code?: string } | undefined)?.code === "ENOENT" && absent.status === null, absent.error?.message);
  const [slowCommand, slowArgs] = shell(windows ? "ping -n 6 127.0.0.1 >NUL" : "sleep 5");
  const slowStarted = Date.now();
  const slow = spawnSync(slowCommand, [...slowArgs], { timeout: 300, windowsHide: true });
  check("child_process.spawnSync timeout", (slow.error as { code?: string } | undefined)?.code === "ETIMEDOUT" && slow.status === null && slow.signal === "SIGTERM" && Date.now() - slowStarted < 3000, { error: slow.error?.message, status: slow.status, signal: slow.signal, ms: Date.now() - slowStarted });
  // node:net over tjs pipes (requestSingleInstance): a round trip, then close() lets the process exit.
  const address = windows ? `\\\\.\\pipe\\tarve-shims-${randomUUID()}` : join(root, "shims.sock");
  const server = createServer(socket => {
    socket.setEncoding("utf8");
    socket.on("data", chunk => socket.end(`echo:${chunk}`));
  });
  await new Promise<void>((resolve, reject) => { server.on("error", reject); server.listen(address, () => resolve()); });
  const reply = await new Promise<string>((resolve, reject) => {
    let text = "";
    const socket = connect(address, () => socket.write("hi"));
    socket.setEncoding("utf8");
    socket.on("data", chunk => { text += chunk; });
    socket.on("end", () => resolve(text));
    socket.on("error", reject);
  });
  server.close();
  let unref = "";
  try { server.unref(); } catch (error) { unref = (error as Error).message; }
  check("net server", reply === "echo:hi" && unref.includes("close() the server"), { reply, unref });
  // process.pid: the id the OS gives this process.
  const self = process.platform === "win32"
    ? openPluginLibrary("kernel32.dll", { GetCurrentProcessId: { args: [], returns: "u32" } })
    : openPluginLibrary("libc.so.6", { getpid: { args: [], returns: "i32" } });
  const osPid = "GetCurrentProcessId" in self.symbols ? self.symbols.GetCurrentProcessId() : self.symbols.getpid();
  self.close();
  check("process.pid", typeof process.pid === "number" && process.pid === osPid, { pid: process.pid, osPid });
  // fetch (txiki/fetch.ts): exactly the app's headers, bodies, redirects, compression, streaming, abort.
  const base = process.argv[3]!;
  const echo = await (await fetch(base + "/echo", { method: "POST", headers: { origin: "https://example.com", "content-type": "application/json" }, body: JSON.stringify({ a: "ação" }) })).json() as { method: string; headers: Record<string, string[]>; body: string };
  check("fetch headers", JSON.stringify(echo.headers.origin) === JSON.stringify(["https://example.com"]) && !echo.headers.pragma && !echo.headers["cache-control"], echo.headers);
  check("fetch body", echo.method === "POST" && JSON.parse(echo.body).a === "ação", echo);
  check("fetch gzip", (await (await fetch(base + "/gzip")).text()) === "zipped ".repeat(200));
  check("fetch chunked", (await (await fetch(base + "/chunked")).text()) === "abc");
  const moved = await fetch(base + "/redirect?status=302", { method: "POST", body: "x" });
  const kept = await (await fetch(base + "/redirect?status=307", { method: "POST", body: "y" })).json() as { method: string; body: string };
  check("fetch redirects", moved.redirected && (await moved.json() as { method: string }).method === "GET" && kept.method === "POST" && kept.body === "y", kept);
  const cookies = await fetch(base + "/cookies");
  check("fetch set-cookie", (cookies.headers.get("set-cookie") ?? "").includes("a=1") && (cookies.headers.get("set-cookie") ?? "").includes("b=2"));
  const missing = await fetch(base + "/nothing");
  check("fetch status", missing.status === 404 && !missing.ok && missing.statusText === "Not Found");
  check("fetch connection-delimited body", (await (await fetch(base + "/no-length")).text()) === "streamed");
  const refused = await fetch("http://127.0.0.1:1/").then(() => "resolved", (error: Error) => error.name || "Error");
  check("fetch refused connection rejects", refused !== "resolved", refused);
  const controller = new AbortController();
  setTimeout(() => controller.abort(), 100);
  const aborted = await fetch(base + "/slow", { signal: controller.signal }).then(() => "resolved", (error: Error) => error.name);
  check("fetch abort", aborted === "AbortError", aborted);
} catch (error) {
  // QuickJS's stack has no message line.
  results.error = error instanceof Error ? `${error.name}: ${error.message}\n${error.stack ?? ""}` : String(error);
} finally {
  await rm(root, { recursive: true, force: true });
}
const failed = Object.entries(results).filter(([, value]) => value !== true);
writeFileSync(process.argv[2]!, JSON.stringify({ result: failed.length ? "FAIL" : "PASS", results }, null, 2));
