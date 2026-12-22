import { afterAll, expect, test } from "bun:test";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import * as linux from "./linux";
import { breakStale, look, UNWRITTEN_MS, withLock, type Seen, type Wait } from "./lock";
import * as windows from "./windows";

const owners = process.platform === "win32" ? windows.owners : linux.owners;
const directory = mkdtempSync(join(tmpdir(), "tarve-bg-lock-"));
afterAll(() => rmSync(directory, { recursive: true, force: true }));
const source = (file: string) => JSON.stringify(resolve(import.meta.dirname, file).replace(/\\/g, "/"));
/** Waits as `pause` says, on the system clock. */
const waiting = (pause: Wait["pause"]): Wait => ({ pause, now: () => Date.now() });
// hold: takes the lock, says HELD, then releases it once its input says so. crash: says HELD and
// ends holding it. work <log> <times>, crash-in <log>: once their input says go, take the lock
// `times` times (writing enter, then exit, to the log), or take it once and end holding it. once:
// takes it on a clock that jumps 31 s at each wait, saying HELD or FAILED <error>.
const helper = join(directory, "helper.ts");
writeFileSync(helper, [
  `import { appendFileSync } from "node:fs";`,
  `import { withLock } from ${source("lock.ts")};`,
  `import { owners } from ${source(process.platform === "win32" ? "windows.ts" : "linux.ts")};`,
  "const [lock, mode, log, times] = process.argv.slice(2);",
  "const input = () => new Promise(resolve => process.stdin.once(\"data\", resolve));",
  "if (mode === \"hold\" || mode === \"crash\") {",
  "  await withLock(lock!, owners, async () => {",
  "    console.log(\"HELD\");",
  "    if (mode === \"crash\") process.exit(0);",
  "    await input();",
  "  });",
  "} else if (mode === \"once\") {",
  "  let now = 0;",
  "  await withLock(lock!, owners, async () => console.log(\"HELD\"), { now: () => now, pause: async () => { now += 31_000; } })",
  "    .catch((error: Error) => console.log(`FAILED ${error.message}`));",
  "} else {",
  "  await input();",
  "  for (let time = 0; time < Number(times ?? 1); time++) {",
  "    await withLock(lock!, owners, async () => {",
  "      if (mode === \"crash-in\") {",
  "        appendFileSync(log!, `crash ${process.pid}\\n`);",
  "        process.exit(0);",
  "      }",
  "      appendFileSync(log!, `enter ${process.pid}\\n`);",
  "      await new Promise(resolve => setImmediate(resolve));",
  "      appendFileSync(log!, `exit ${process.pid}\\n`);",
  "    });",
  "  }",
  "}",
].join("\n"));

// step <lock> <name>: takes the lock as <name> on a clock that stays put, saying each call it makes
// on the lock's files (create, look, rename, unlink), each liveness check and its body before it
// makes it, and making it once its input says so. It runs a copy of lock.ts whose node:fs import is
// steppedFs: on some Bun versions a builtin's named imports keep the functions replaced in it.
const steppedFs = join(directory, "stepped-fs.ts").replace(/\\/g, "/");
writeFileSync(steppedFs, [
  `import fs from "node:fs";`,
  `export * from "node:fs";`,
  "const lock = process.argv[2];",
  "const go = new Uint8Array(1);",
  "export const step = (call) => {",
  "  fs.writeSync(1, `${call}\\n`);",
  "  if (fs.readSync(0, go, 0, 1, null) !== 1) process.exit(3);",
  "};",
  "const ours = (path) => typeof path === \"string\" && path.startsWith(lock);",
  "export const openSync = (path, flags, ...rest) => { if (ours(path) && flags === \"wx\") step(`create ${path}`); return fs.openSync(path, flags, ...rest); };",
  "export const readFileSync = (path, ...rest) => { if (ours(path)) step(`look ${path}`); return fs.readFileSync(path, ...rest); };",
  "export const renameSync = (from, to) => { if (ours(from)) step(`rename ${from} ${to}`); return fs.renameSync(from, to); };",
  "export const unlinkSync = (path) => { if (ours(path)) step(`unlink ${path}`); return fs.unlinkSync(path); };",
].join("\n"));
const steppedLock = join(directory, "stepped-lock.ts");
writeFileSync(steppedLock, readFileSync(resolve(import.meta.dirname, "lock.ts"), "utf8")
  .replace('from "node:fs"', `from ${JSON.stringify(steppedFs)}`)
  .replace('from "@tarve/core"', `from ${JSON.stringify(Bun.resolveSync("@tarve/core", import.meta.dirname).replace(/\\/g, "/"))}`));
const stepper = join(directory, "stepper.ts");
writeFileSync(stepper, [
  `import { step } from ${JSON.stringify(steppedFs)};`,
  "const [lock, name] = process.argv.slice(2);",
  `const { withLock } = await import(${JSON.stringify(steppedLock.replace(/\\/g, "/"))});`,
  "const now = Date.now();",
  "step(\"start\");",
  "await withLock(lock, {",
  "  self: () => ({ pid: process.pid, mark: name }),",
  "  alive: async (owner) => { step(`alive ${owner.mark}`); return owner.mark !== \"ended\"; },",
  "}, async () => step(\"body\"), { now: () => now, pause: async () => {} });",
].join("\n"));

/** A process taking `lock` through `stepper`: each call it stops at, then undefined once it ended. */
function stepped(lock: string, name: string) {
  const child = spawn(process.execPath, [stepper, lock, name], { stdio: ["pipe", "pipe", "inherit"] });
  const calls: string[] = [];
  let partial = "";
  let code: number | null | undefined;
  let heard = () => {};
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (chunk: string) => {
    const lines = (partial + chunk).split("\n");
    partial = lines.pop()!;
    calls.push(...lines);
    heard();
  });
  child.once("close", status => {
    code = status;
    heard();
  });
  const next = async () => {
    while (!calls.length && code === undefined) await new Promise<void>(done => { heard = done; });
    return calls.shift();
  };
  return { name, next, go: () => child.stdin.write("g"), code: () => code, kill: () => child.kill() };
}

/** Another process holding `lock`: once it says so, with its end. */
async function otherProcess(lock: string, mode: "hold" | "crash") {
  const child = spawn(process.execPath, [helper, lock, mode], { stdio: ["pipe", "pipe", "inherit"] });
  const ended = new Promise<number | null>(done => child.once("exit", done));
  await new Promise<void>((held, fail) => {
    let output = "";
    child.stdout.on("data", chunk => {
      output += chunk;
      if (output.includes("HELD")) held();
    });
    child.once("exit", code => fail(new Error(`the holder ended (${code}) before holding the lock: ${output}`)));
  });
  return { release: () => child.stdin.end("go\n"), ended };
}

test("while another process holds a task's lock, a process waits for it, then holds it alone", async () => {
  const lock = join(directory, "a.lock");
  const other = await otherProcess(lock, "hold");
  const order: string[] = [];
  let waits = 0;
  const done = withLock(lock, owners, async () => { order.push("ours"); }, waiting(async () => {
    // Each wait: the other process still holds it. After the first, it lets go.
    if (waits++ === 0) {
      order.push("waiting");
      other.release();
      expect(await other.ended).toBe(0);
      order.push("released");
    }
  }));
  await done;
  expect(order).toEqual(["waiting", "released", "ours"]);
  expect(existsSync(lock)).toBe(false);
}, 30_000);

test("a lock whose process ended holding it is taken over without waiting", async () => {
  const lock = join(directory, "b.lock");
  const other = await otherProcess(lock, "crash");
  expect(await other.ended).toBe(0);
  expect(existsSync(lock)).toBe(true);
  let ran = false;
  await withLock(lock, owners, async () => { ran = true; }, waiting(() => Promise.reject(new Error("waited for a lock no process holds"))));
  expect(ran).toBe(true);
  expect(existsSync(lock)).toBe(false);
}, 30_000);

test("one holder at a time in one process too, and a holder's failure releases the lock", async () => {
  const lock = join(directory, "c.lock");
  const order: string[] = [];
  const first = withLock(lock, owners, async () => {
    order.push("first holds");
    await Promise.resolve();
    order.push("first lets go");
  });
  // The second waits until the first has let go.
  const second = withLock(lock, owners, async () => { order.push("second holds"); throw new Error("failed"); }, waiting(() => first));
  await expect(second).rejects.toThrow("failed");
  expect(order).toEqual(["first holds", "first lets go", "second holds"]);
  expect(existsSync(lock)).toBe(false);
  let third = false;
  await withLock(lock, owners, async () => { third = true; }, waiting(() => Promise.reject(new Error("waited for a lock its failed holder kept"))));
  expect(third).toBe(true);
});

for (const [kind, text] of [["empty", ""], ["unreadable", "{\"pid\":"]] as const) {
  test(`a lock file with no owner in it (${kind}: its process ended creating it) is stale ${UNWRITTEN_MS / 1000} s after it was written, not before`, async () => {
    const lock = join(directory, `${kind}.lock`);
    writeFileSync(lock, text);
    const written = statSync(lock).mtimeMs;
    let now = written + UNWRITTEN_MS - 1000;
    const waits: number[] = [];
    let ran = false;
    await withLock(lock, owners, async () => { ran = true; }, {
      now: () => now,
      pause: async () => {
        if (waits.push(now) > 1) throw new Error(`still waiting at ${now - written} ms`);
        now = written + UNWRITTEN_MS + 1;
      },
    });
    expect(waits).toEqual([written + UNWRITTEN_MS - 1000]);
    expect(ran).toBe(true);
    expect(existsSync(lock)).toBe(false);
  });
}

test("of two processes breaking one stale lock, one removes it, and the other leaves the lock a process made since", async () => {
  const lock = join(directory, "d.lock");
  writeFileSync(lock, JSON.stringify({ pid: 2_147_483_646, mark: "ended" }));
  // Both found it stale.
  const seen = look(lock) as Seen;
  const [first, second] = [JSON.stringify({ pid: 1, mark: "first" }), JSON.stringify({ pid: 2, mark: "second" })];
  // While the first breaks it, the second waits.
  writeFileSync(`${lock}.break`, first);
  expect(await breakStale(lock, seen, second)).toBe(false);
  rmSync(`${lock}.break`);
  expect(await breakStale(lock, seen, first)).toBe(true);
  expect(existsSync(lock)).toBe(false);
  // Then a process took the lock, before the second broke it.
  const taken = JSON.stringify(owners.self());
  writeFileSync(lock, taken);
  expect(await breakStale(lock, seen, second)).toBe(false);
  expect(readFileSync(lock, "utf8")).toBe(taken);
  rmSync(lock);
  // Gone by the time it breaks it: nothing to do.
  expect(await breakStale(lock, seen, second)).toBe(true);
  expect(readdirSync(directory).filter(name => name.startsWith("d.lock"))).toEqual([]);
});

test("a break lock its process left (it ended breaking) is removed once 10 s old, and the stale lock is broken", async () => {
  const lock = join(directory, "g.lock");
  writeFileSync(lock, JSON.stringify({ pid: 2_147_483_646, mark: "ended" }));
  writeFileSync(`${lock}.break`, JSON.stringify({ pid: 2_147_483_645, mark: "ended" }));
  const written = statSync(`${lock}.break`).mtimeMs;
  let now = written + UNWRITTEN_MS - 1000;
  const waits: number[] = [];
  let ran = false;
  await withLock(lock, owners, async () => { ran = true; }, {
    now: () => now,
    pause: async () => {
      if (waits.push(now) > 2) throw new Error(`still waiting at ${now - written} ms`);
      now = written + UNWRITTEN_MS + 1;
    },
  });
  // Once while the break lock was new, once after it was removed.
  expect(waits).toEqual([written + UNWRITTEN_MS - 1000, written + UNWRITTEN_MS + 1]);
  expect(ran).toBe(true);
  expect(readdirSync(directory).filter(name => name.startsWith("g.lock"))).toEqual([]);
});

test("three processes breaking a lock and the break lock a process left as it ended never hold the lock together, whatever the order of their calls", async () => {
  const lock = join(directory, "j.lock");
  const ended = JSON.stringify({ pid: 2_147_483_646, mark: "ended" });
  const past = new Date(Date.now() - 2 * UNWRITTEN_MS);
  for (const file of [lock, `${lock}.break`]) {
    writeFileSync(file, ended);
    utimesSync(file, past, past);
  }
  const contenders = ["P1", "P2", "P3"].map(name => stepped(lock, name));
  try {
    const at = new Map<string, string | undefined>();
    for (const contender of contenders) at.set(contender.name, await contender.next());
    const together: string[] = [];
    const held: string[] = [];
    const advance = async (contender: ReturnType<typeof stepped>) => {
      if (at.get(contender.name) === undefined) return;
      contender.go();
      const call = await contender.next();
      at.set(contender.name, call);
      if (call === "body") held.push(contender.name);
      const holders = contenders.filter(other => at.get(other.name) === "body").map(other => other.name);
      if (holders.length > 1) together.push(holders.join(" and "));
    };
    const run = async (name: string, calls: number) => {
      for (let call = 0; call < calls; call++) await advance(contenders.find(contender => contender.name === name)!);
    };
    // P1 and P2 both find the break lock old. P1 removes it and takes the break lock; P2, late,
    // moves P1's aside, and puts it back over the one P3 has taken since.
    await run("P1", 6);
    // Else the steps are not lock.ts's calls on the files, and the order is not the one above.
    expect(at.get("P1")).toStartWith(`rename ${lock}.break ${lock}.break.`);
    const order = [["P2", 6], ["P1", 8], ["P2", 2], ["P3", 5], ["P2", 1], ["P3", 2], ["P2", 1], ["P1", 1], ["P3", 4]] as const;
    for (const [name, calls] of order) await run(name, calls);
    // Then one call each in turn until all have ended.
    for (let round = 0; contenders.some(contender => at.get(contender.name) !== undefined); round++) {
      if (round > 500) throw new Error(`still taking the lock: ${[...at].join(", ")}`);
      for (const contender of contenders) await advance(contender);
    }
    expect(together).toEqual([]);
    expect(held.sort()).toEqual(["P1", "P2", "P3"]);
    expect(contenders.map(contender => contender.code())).toEqual([0, 0, 0]);
  } finally {
    for (const contender of contenders) contender.kill();
  }
}, 60_000);

test("a process waits for a lock a running process holds at most 30 s, then fails saying which holds it, and leaves it", async () => {
  const lock = join(directory, "e.lock");
  const held = JSON.stringify(owners.self());
  writeFileSync(lock, held);
  let now = 0;
  let waits = 0;
  const pause = async () => {
    if (++waits > 1) throw new Error("waited on past 30 s");
    now += 31_000;
  };
  await expect(withLock(lock, owners, async () => {}, { now: () => now, pause }))
    .rejects.toThrow(`waited 30 s for the lock ${lock}, which process ${process.pid} holds`);
  expect(waits).toBe(1);
  expect(readFileSync(lock, "utf8")).toBe(held);
  rmSync(lock);
});

test("a lock in a folder where no file can be made fails naming the folder, at most 30 s on, not retried at once", () => {
  const folder = join(directory, "denied");
  mkdirSync(folder);
  const user = process.platform === "win32" ? spawnSync("whoami", { encoding: "utf8", timeout: 30_000 }).stdout.trim() : "";
  // The user may add no file there.
  const allow = (deny: boolean) => {
    if (process.platform !== "win32") return chmodSync(folder, deny ? 0o555 : 0o755);
    const run = spawnSync("icacls", [folder, ...deny ? ["/deny", `${user}:(WD,AD)`] : ["/remove:d", user]], { encoding: "utf8", timeout: 30_000 });
    if (run.status !== 0) throw new Error(`icacls failed: ${run.stdout}${run.stderr}`);
  };
  allow(true);
  try {
    // In a process of its own, bounded: a retry without a wait never ends.
    const run = spawnSync(process.execPath, [helper, join(folder, "h.lock"), "once"], { encoding: "utf8", timeout: 30_000, killSignal: "SIGKILL" });
    expect({ status: run.status, stdout: run.stdout.trim() }).toMatchObject({ status: 0, stdout: expect.stringMatching(/^FAILED Background tasks: /) });
    expect(run.stdout).toContain(`cannot be created in the folder ${folder} (${process.platform === "win32" ? "EPERM" : "EACCES"})`);
  } finally {
    allow(false);
  }
  expect(readdirSync(folder)).toEqual([]);
}, 60_000);

test.skipIf(process.platform !== "win32")("on Windows, a stale lock another process has open (it cannot be moved) is waited for at most 30 s, not retried at once, and left", async () => {
  const lock = join(directory, "i.lock");
  const ended = JSON.stringify({ pid: 2_147_483_646, mark: "ended" });
  writeFileSync(lock, ended);
  // Open sharing no deletion, as txiki.js's C runtime opens files.
  const holder = spawn("powershell", ["-NoProfile", "-Command", "$file = [IO.File]::Open($env:TARVE_HOLD, 'Open', 'Read', 'Read'); 'HELD'; [Console]::In.ReadLine() | Out-Null; $file.Close()"], { stdio: ["pipe", "pipe", "inherit"], env: { ...process.env, TARVE_HOLD: lock } });
  const closed = new Promise(done => holder.once("exit", done));
  await new Promise<void>((held, fail) => {
    holder.stdout.once("data", () => held());
    holder.once("exit", code => fail(new Error(`the holder ended (${code}) before opening the lock`)));
  });
  let now = 0;
  let reads = 0;
  let waits = 0;
  try {
    await expect(withLock(lock, owners, async () => {}, {
      // Retrying without a wait reads the clock on and on: fail then.
      now: () => {
        if (++reads > 10) throw new Error("retried without waiting");
        return now;
      },
      pause: async () => {
        waits++;
        now += 31_000;
      },
    })).rejects.toThrow(`waited 30 s for the lock ${lock}, which process 2147483646 left as it ended, and which cannot be removed`);
  } finally {
    holder.stdin.end("\n");
    await closed;
  }
  expect(waits).toBe(1);
  expect(readFileSync(lock, "utf8")).toBe(ended);
  expect(readdirSync(directory).filter(name => name.startsWith("i.lock"))).toEqual(["i.lock"]);
  rmSync(lock);
}, 30_000);

test("processes taking one lock many times at once, some ending while they hold it, never hold it together", async () => {
  const lock = join(directory, "f.lock");
  const log = join(directory, "f.log");
  const children = [
    ...Array.from({ length: 4 }, () => spawn(process.execPath, [helper, lock, "work", log, "25"], { stdio: ["pipe", "inherit", "inherit"] })),
    ...Array.from({ length: 3 }, () => spawn(process.execPath, [helper, lock, "crash-in", log], { stdio: ["pipe", "inherit", "inherit"] })),
  ];
  const ended = children.map(child => new Promise<number | null>(done => child.once("exit", done)));
  for (const child of children) child.stdin.end("go\n");
  expect(await Promise.all(ended)).toEqual(children.map(() => 0));
  const lines = readFileSync(log, "utf8").trim().split("\n");
  const overlaps: string[] = [];
  let holder: string | undefined;
  for (const line of lines) {
    const [event, pid] = line.split(" ");
    if (event === "exit" ? holder !== pid : holder !== undefined) overlaps.push(`${line} while ${holder} held it`);
    holder = event === "enter" ? pid : undefined;
  }
  expect(overlaps).toEqual([]);
  expect(lines.filter(line => line.startsWith("enter ")).length).toBe(4 * 25);
  expect(lines.filter(line => line.startsWith("crash ")).length).toBe(3);
  // The lock of a process that ended last holding it is broken by the next to take it.
  await withLock(lock, owners, async () => {});
  expect(readdirSync(directory).filter(name => name.startsWith("f.lock"))).toEqual([]);
}, 120_000);
