// Typing latency and layout cost on a large document: the built-in <TextArea> against an editor
// drawn on the text client and text layout APIs (examples/editor-minimal), with the release
// library (native/target/release). Each runs in a process of its own (one native app per process):
//   bun scripts/bench-text-editing.tsx [--runs textarea,textarea-nowrap,client] [lines=3000] [samples=30]
// `textarea` wraps (its default), `textarea-nowrap` is wrap="off". The text area is controlled, as
// an app holding its value has it: each edit renders again with the new value. What a text area's
// key costs grows with its whole document, so the client alone runs on the largest documents:
//   bun scripts/bench-text-editing.tsx --runs client 100000 60
// Typing is timed from the debug input to the native frame notification (bridge, the app's
// answer, layout, paint and presentation scheduling), at the document's start and at its end;
// the first five keys of each place are left out. Writes work/bench-text-editing.json.
import { spawnSync } from "node:child_process";
import { cpus } from "node:os";
import { mkdir } from "node:fs/promises";
import { resolve } from "node:path";
import { BunFfiBridge, TextArea, Window, createApp, layoutText } from "@tarve/core";
import { hostBuildTarget, targetConfig } from "../packages/core/targets";
import { Editor, STYLE } from "../examples/editor-minimal/editor";
import { App, sampleDocument } from "../examples/editor-minimal/editor-minimal-view";

type Mode = "textarea" | "textarea-nowrap" | "client";
const args = process.argv.slice(2);
const modeAt = args.indexOf("--mode");
const mode = modeAt >= 0 ? args.splice(modeAt, 2)[1] as Mode : undefined;
const runsAt = args.indexOf("--runs");
const runs = (runsAt >= 0 ? args.splice(runsAt, 2)[1]!.split(",") : ["textarea", "textarea-nowrap", "client"]) as Mode[];
const lineCount = Number(args[0] ?? 3_000);
const sampleCount = Number(args[1] ?? 30);

function stats(values: number[]) {
  const sorted = [...values].sort((a, b) => a - b);
  const percentile = (p: number) => +sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * p) - 1)]!.toFixed(3);
  return { samples: values.length, medianMs: percentile(0.5), p95Ms: percentile(0.95), maxMs: percentile(1) };
}

if (!mode) {
  const report: Record<string, unknown> = {
    cpu: cpus()[0]?.model, bun: Bun.version, platform: `${process.platform}-${process.arch}`, lines: lineCount, samples: sampleCount,
    measurement: "Debug input to native frame notification; includes the bridge, the app's answer, layout, paint and presentation scheduling. First five samples of each place discarded.",
  };
  for (const run of runs) {
    const child = spawnSync(process.execPath, [import.meta.path, "--mode", run, String(lineCount), String(sampleCount)], { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], maxBuffer: 64 * 1024 * 1024 });
    const line = child.stdout.trim().split(/\r?\n/).at(-1) ?? "";
    if (child.status !== 0 || !line.startsWith("{")) throw new Error(`${run} run failed (${child.status}): ${child.stdout}`);
    report[run] = JSON.parse(line);
  }
  await mkdir("work", { recursive: true });
  await Bun.write("work/bench-text-editing.json", JSON.stringify(report, null, 2));
  console.log(JSON.stringify(report, null, 2));
  process.exit(0);
}

const target = hostBuildTarget();
if (!target) throw new Error(`Benchmark is not supported for ${process.platform}-${process.arch}`);
const library = resolve("native/target/release", targetConfig(target).nativeName);
// The editor lays its first lines out before the app starts, so layoutText finds the library itself.
process.env.TARVE_NATIVE = library;
const bridge = new BunFfiBridge({ libraryPath: library });
const document = sampleDocument(lineCount);
const editor = new Editor(document);
let value = document;
const started = performance.now();
const app = mode !== "client"
  ? createApp(() => (
    <Window title="Text editing benchmark" width={1024} height={760}>
      <TextArea id="editor" value={value} wrap={mode === "textarea-nowrap" ? "off" : "soft"} onChange={next => { value = next; app.update(); }} style={{ flex: 1, fontFamily: "monospace", fontSize: 14 }} />
    </Window>
  ), { debug: true, bridge })
  : createApp(() => <App editor={editor} />, { debug: true, bridge });
const errors: string[] = [];
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });

function nextFrame(action: () => void): Promise<number> {
  return new Promise((resolveFrame, reject) => {
    const begin = performance.now();
    const timer = setTimeout(() => { off(); reject(new Error("Frame timed out")); }, 10_000);
    const off = app.onEvent(event => {
      if (event.type === "frame") {
        clearTimeout(timer);
        off();
        resolveFrame(performance.now() - begin);
      }
    });
    action();
  });
}
async function typeAt(place: "ModHome" | "ModEnd"): Promise<number[]> {
  app.debug({ type: "input", action: "key", text: place });
  await app.inspect();
  const times: number[] = [];
  for (let index = 0; index < sampleCount + 5; index++) {
    const time = await nextFrame(() => app.debug({ type: "input", action: "text", text: "x" }));
    if (index >= 5) times.push(time);
  }
  return times;
}

try {
  const firstFrame = new Promise<void>(resolveFrame => { const off = app.onEvent(event => { if (event.type === "frame") { off(); resolveFrame(); } }); });
  await app.ready;
  await firstFrame;
  const openMs = performance.now() - started;
  const opened = await app.inspect();
  const openStats = await app.stats();
  const focused = new Promise<void>(resolveFocus => { const off = app.onEvent(event => { if (event.type === "focus") { off(); resolveFocus(); } }); });
  app.focus("editor");
  await focused;
  const before = await app.inspect();
  const start = await typeAt("ModHome");
  const end = await typeAt("ModEnd");
  const after = await app.inspect();
  const typed = await app.stats();
  const typedText = mode === "client" ? editor.text : value;
  if (typedText.length !== document.length + 2 * (sampleCount + 5)) throw new Error(`typing did not reach the document (${typedText.length - document.length} characters)`);
  const result: Record<string, unknown> = {
    openMs: +openMs.toFixed(1),
    openShapes: opened.shapes, openLayouts: opened.layouts,
    openWorkingSetMb: openStats.native.memory?.current?.workingSetMb,
    typingAtStart: stats(start), typingAtEnd: stats(end),
    shapesPerKey: +((after.shapes - before.shapes) / (2 * (sampleCount + 5))).toFixed(2),
    nativeLayoutP50Ms: typed.native.phases?.layout.p50, nativeLayoutP95Ms: typed.native.phases?.layout.p95,
    nativeFrameP50Ms: typed.native.phases?.frame.p50,
    jsUpdateP50Ms: typed.js.update.p50, jsUpdateP95Ms: typed.js.update.p95,
    typedWorkingSetMb: typed.native.memory?.current?.workingSetMb,
    errors,
  };
  if (mode === "client") {
    // What a keystroke lays out on the JS thread: one line, given its new text.
    const line = editor.lines[1_000]!;
    const layout = layoutText(line, { style: STYLE });
    const relayout: number[] = [];
    for (let index = 0; index < 2_000; index++) {
      const began = performance.now();
      layout.setText(index % 2 ? `${line}x` : line);
      relayout.push(performance.now() - began);
    }
    layout.free();
    const created: number[] = [];
    for (let index = 0; index < 2_000; index++) {
      const began = performance.now();
      layoutText(line, { style: STYLE }).free();
      created.push(performance.now() - began);
    }
    result.relayoutOneLine = stats(relayout);
    result.layoutOneLine = stats(created);
  }
  console.log(JSON.stringify(result));
} finally {
  app.close();
  await app.closed;
}
