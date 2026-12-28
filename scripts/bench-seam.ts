// The JS<->native boundary on every runtime: runs scripts/bench-seam-entry.ts under Bun, then built
// as a Node.js and a txiki.js executable, and prints best / median of each case. The native side of
// the same paths (the bytes Events::push queues, the base64 or byte handles of images and pastes):
//
//   bun run bench:seam
//   cargo test --manifest-path native/Cargo.toml -p tarve_native --release --lib seam_bench -- --ignored --nocapture
//
// TARVE_SEAM_RUNTIMES picks runtimes (default bun,node,txiki), TARVE_SEAM_ROUNDS the timed rounds.
// tarve_send and tarve_poll_events run in the library nativePath() finds (TARVE_NATIVE overrides it):
// compare optimized builds. The event crossing needs one built with its queue:
//
//   cargo build --manifest-path native/Cargo.toml --release --lib --features seam-bench
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { build } from "../packages/core/build";
import { nativePath } from "../packages/core/src/bridge/runtime";
import type { SeamReport, Stat } from "./bench-seam-entry";

const root = resolve(import.meta.dir, "..");
const entry = join(root, "scripts/bench-seam-entry.ts");
const fixtures = join(root, "tests/fixtures/seam");
const runtimes = (process.env.TARVE_SEAM_RUNTIMES ?? "bun,node,txiki").split(",");
const directory = await mkdtemp(join(tmpdir(), "tarve-bench-seam-"));
try {
  const nativeLibrary = nativePath();
  const run = async (name: string, command: string[]) => {
    const file = join(directory, `${name}.json`);
    const child = Bun.spawn([...command, file], { stdout: "inherit", stderr: "inherit", env: { ...process.env, TARVE_NATIVE: nativeLibrary, TARVE_SEAM_FIXTURES: fixtures } });
    if (await child.exited !== 0) throw new Error(`bench:seam: ${name} exited with ${child.exitCode}`);
    return JSON.parse(await readFile(file, "utf8")) as SeamReport;
  };
  const reports: SeamReport[] = [];
  for (const runtime of runtimes) {
    if (runtime === "bun") {
      reports.push(await run("bun", ["bun", entry]));
      continue;
    }
    if (runtime !== "node" && runtime !== "txiki") throw new Error(`bench:seam: unknown runtime ${runtime}`);
    const executable = join(directory, `bench-seam-${runtime}${process.platform === "win32" ? ".exe" : ""}`);
    await build({ entrypoint: entry, outfile: executable, runtime, nativeLibrary });
    reports.push(await run(runtime, [executable]));
  }
  /** A row per case and stage, in the first report's order, and a "best / median" column per runtime. */
  const table = <T extends { name: string }>(pick: (report: SeamReport) => T[], size: (item: T) => Record<string, number>, stages: [string, (item: T) => Stat][], digits: number) => {
    const cases = pick(reports[0]!);
    for (const report of reports) {
      if (pick(report).map(item => item.name).join() !== cases.map(item => item.name).join()) throw new Error(`bench:seam: ${report.runtime} measured other cases`);
    }
    const rows: Record<string, string | number>[] = [];
    cases.forEach((item, index) => {
      for (const [stage, get] of stages) {
        const row: Record<string, string | number> = { case: item.name, stage, ...size(item) };
        for (const report of reports) {
          const stat = get(pick(report)[index]!);
          row[report.runtime] = `${stat.best.toFixed(digits)} / ${stat.median.toFixed(digits)}`;
        }
        rows.push(row);
      }
    });
    console.table(rows);
  };
  const mb = (bytes: number) => Math.round(bytes / 1048576 * 10) / 10;
  console.log(`bench:seam: best / median; library ${nativeLibrary}`);
  console.log("\nNative->JS events, ns/event. drain: drainNativeEvents over a stand-in tarve_poll_events that copies batches out; copy: that copy alone.");
  table(report => report.events, item => ({ "bytes/event": Math.round(item.bytes) }), [["drain", item => item.drain], ["copy", item => item.copy]], 0);
  console.log("\nEvent crossing, ns/event, through the library's FFI (--features seam-bench): a call per event (before) or batches (tarve_poll_events).");
  console.log("burst: all queued, then drained. single: each queued alone, then drained; queue: the queueing alone, which single includes.");
  table(report => report.crossing, item => ({ events: item.count }), [
    ["burst, a call each", item => item.burstOne], ["burst, batched", item => item.burstBatch],
    ["single, a call each", item => item.singleOne], ["single, batched", item => item.singleBatch], ["single, queue alone", item => item.queue],
  ], 0);
  console.log("\nImage send, ms. serialize: serializeImageSource (sha256 key, a copy of the bytes); wire: encodeCommand (base64: the bytes as base64 in the frame; handle: tarve_bytes_put the first time) + release; tarve_send: native reads the frame (and the handle it names), then finds no app started. remount: the same source sent again.");
  table(report => report.send, item => ({ "frame MB": mb(item.frame) }), [["serialize", item => item.serialize], ["wire", item => item.wire], ["JS total", item => item.js], ["tarve_send", item => item.send]], 2);
  console.log("\nPaste receive, ms. poll: drainNativeEvents (TextDecoder, JSON.parse; handle: tarve_bytes_take too) over the stand-in; dispatch: onPaste's bytes (base64: decoded); copy: the stand-in's copy of the event (base64), tarve_bytes_take alone (handle).");
  table(report => report.paste, item => ({ "event MB": mb(item.event) }), [["poll", item => item.poll], ["dispatch", item => item.dispatch], ["JS total", item => item.js], ["copy", item => item.copy]], 2);
  console.log("\nFFI, ns/call: the crossing, the host lock and the error string; no event copied.");
  table(report => report.ffi, () => ({}), [["call", item => item.call]], 1);
} finally {
  await rm(directory, { recursive: true, force: true });
}
