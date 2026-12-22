import { afterAll, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const directory = mkdtempSync(join(tmpdir(), "tarve-stdio-"));
afterAll(() => rmSync(directory, { recursive: true, force: true }));
const input = new Uint8Array(4 * 1024 * 1024).map((_, index) => (index * 31 + (index >> 8)) & 0xff);

/** What a program reads of `input` from the stdin HostThreads.ownStdio gives an app's Worker (macOS, src/main-thread.ts), here on the main thread. */
async function bytesRead(reading: string): Promise<Uint8Array> {
  const file = join(directory, `${Bun.hash(reading)}.ts`);
  writeFileSync(file, `import { Writable } from "node:stream";
import { nodeThreads } from ${JSON.stringify(join(import.meta.dirname, "node.ts"))};
nodeThreads(() => "", true).ownStdio();
const chunks = [];
await new Promise((resolve, reject) => {
  process.stdin.on("error", reject);
  ${reading}
});
await Bun.write(Bun.stdout, Buffer.concat(chunks));
process.exit(0);
`);
  const child = Bun.spawn([process.execPath, file], { stdin: input, stdout: "pipe", stderr: "inherit", timeout: 60_000, killSignal: "SIGKILL" });
  const output = await new Response(child.stdout).bytes();
  expect(await child.exited).toBe(0);
  return output;
}

for (const [name, reading] of [
  ["pauses at each chunk and resumes later", `process.stdin.on("end", resolve);
  process.stdin.on("data", chunk => {
    chunks.push(chunk);
    process.stdin.pause();
    setTimeout(() => process.stdin.resume(), 1);
  });`],
  ["pauses while a read is under way", `process.stdin.on("end", () => { clearInterval(timer); resolve(); });
  process.stdin.on("data", chunk => { chunks.push(chunk); });
  const timer = setInterval(() => { process.stdin.pause(); setImmediate(() => process.stdin.resume()); }, 1);`],
  ["pipes to a slower stream", `process.stdin.pipe(new Writable({
    highWaterMark: 1024,
    write(chunk, _encoding, done) { chunks.push(chunk); setTimeout(done, 1); },
    final(done) { done(); resolve(); },
  }));`],
  ["iterates after a pause", `(async () => {
    process.stdin.resume();
    process.stdin.pause();
    await new Promise(next => setTimeout(next, 20));
    for await (const chunk of process.stdin) chunks.push(chunk);
    resolve();
  })().catch(reject);`],
] as const) {
  test(`Bun: an app's Worker that ${name} reads all of stdin`, async () => {
    const output = await bytesRead(reading);
    expect({ length: output.length, same: Buffer.compare(output, input) === 0 }).toEqual({ length: input.length, same: true });
  }, 90_000);
}

test("Bun: an app's Worker that pauses stdin as it reads ends while the pipe stays open", async () => {
  const file = join(directory, "paused.ts");
  writeFileSync(file, `import { nodeThreads } from ${JSON.stringify(join(import.meta.dirname, "node.ts"))};
nodeThreads(() => "", true).ownStdio();
process.stdin.on("data", chunk => {
  console.log(String(chunk));
  process.stdin.pause();
});
`);
  const child = Bun.spawn([process.execPath, file], { stdin: "pipe", stdout: "pipe", stderr: "inherit", timeout: 20_000, killSignal: "SIGKILL" });
  child.stdin.write("first");
  await child.stdin.flush();
  const [exitCode, stdout] = await Promise.all([child.exited, new Response(child.stdout).text()]);
  await child.stdin.end();
  expect({ exitCode, stdout }).toEqual({ exitCode: 0, stdout: "first\n" });
}, 30_000);
