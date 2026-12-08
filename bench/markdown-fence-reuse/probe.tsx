import { setTimeout as sleep } from "node:timers/promises";
import { Markdown, Scroll, Window, createApp, type Renderer } from "@tarve/core";

const initial = Number(process.env.MARKDOWN_BLOCKS ?? 600);
const changes = Number(process.env.MARKDOWN_CHANGES ?? 30);
const period = Number(process.env.MARKDOWN_PERIOD_MS ?? 0);
const chunk = (i: number) => `### Step ${i}\n\nStreaming **answer** text with \`inline code\`, a [link](https://example.com/${i}) and enough words to wrap across the line.\n\n\`\`\`ts\nexport function step${i}(value: number): number {\n  return value * ${i} + ${i % 7};\n}\n\`\`\`\n\n`;
let source = Array.from({ length: initial }, (_, i) => chunk(i)).join("");
const started = performance.now();
const app = createApp(() => <Window title="Tarve Markdown benchmark" width={800} height={620}>
  <Scroll id="list" flex={1}><Markdown id="stream" source={source} /></Scroll>
</Window>, { debug: true, renderer: (process.env.R ?? "cpu") as Renderer });
const errors: string[] = [];
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });

function nextFrame(action: () => void, expectedText?: string): Promise<number> {
  return new Promise((resolve, reject) => {
    const began = performance.now();
    let checking = false;
    let pending = false;
    let finished = false;
    const finish = (error?: unknown) => {
      if (finished) return;
      finished = true;
      clearTimeout(timeout);
      off();
      if (error !== undefined) reject(error);
      else resolve(performance.now() - began);
    };
    const timeout = setTimeout(() => {
      finish(new Error("Markdown frame timed out"));
    }, 10_000);
    const verify = async () => {
      checking = true;
      try {
        while (pending && !finished) {
          pending = false;
          const view = await app.inspect();
          if (view.nodes.find(node => node.id === "stream")?.text.includes(expectedText!)) finish();
        }
      } catch (error) {
        finish(error);
      } finally {
        checking = false;
      }
    };
    const off = app.onEvent(event => {
      if (event.type !== "frame") return;
      if (expectedText === undefined) finish();
      else {
        pending = true;
        if (!checking) void verify();
      }
    });
    action();
  });
}

async function mark(name: string) {
  console.log(`@mark ${name}`);
  await sleep(250);
}

try {
  await app.ready;
  const firstFrameMs = Math.round(performance.now() - started);
  await sleep(500);
  await mark("idle-start");
  await mark("idle-end");
  await mark("busy-start");
  await app.stats({ reset: true });
  const before = await app.inspect();
  const began = performance.now();
  const latency = [];
  for (let i = 0; i < changes; i++) {
    latency.push(await nextFrame(() => {
      source += chunk(initial + i);
      app.update();
      app.flush();
    }, `export function step${initial + i}(`));
    const remaining = began + (i + 1) * period - performance.now();
    if (remaining > 0) await sleep(remaining);
  }
  const busyMs = performance.now() - began;
  await mark("busy-end");
  const after = await app.inspect();
  const text = after.nodes.find(node => node.id === "stream")?.text;
  if (!text?.includes(`export function step${initial + changes - 1}(`)) {
    throw new Error("The last Markdown update never reached the retained node");
  }
  if (errors.length) throw new Error(errors.join("\n"));
  const { native } = await app.stats();
  const timings = latency.sort((a, b) => a - b);
  const markdownMs = [0.5, 0.95, 0.99].map(p =>
    +timings[Math.ceil(p * timings.length) - 1]!.toFixed(3));
  const capture = process.env.AUDIT_CAPTURE_PATH;
  if (capture) {
    await app.capture(`${capture}-top.png`);
    await nextFrame(() => app.scrollTo("list", { y: "end" }));
    const offset = (await app.inspect()).nodes.find(node => node.id === "list")?.scroll ?? 0;
    if (offset <= 0) throw new Error("The bottom capture did not scroll");
    await app.capture(`${capture}-bottom.png`);
  }
  console.log(JSON.stringify({
    firstFrameMs, busyMs, markdownMs, changes, finalLength: text.length,
    busyFrames: after.frames - before.frames, presents: native.phases?.present?.count,
  }));
} finally {
  app.close();
  await app.closed;
}
