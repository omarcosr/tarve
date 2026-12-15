// The CPU renderer and the GPU ones (D3D11 and Vello on Windows, Vello elsewhere) must draw the
// same scene alike: one window per renderer captures it and the frames are compared pixel by
// pixel. Edges and glyph anti-aliasing may differ a little; shapes, colors, shadows, backdrop
// blur and text placement may not.
//   bun run test:renderer-parity          # KEEP=1 keeps work/renderer-parity-*.png
//   PARITY_WGPU_BACKEND=vulkan            # Vello's backend on Windows (default dx12)
//   TARVE_SMOKE_FORCED_WGPU=0             # leaves Vello out on Windows (it needs a real GPU adapter)
import { Column, Row, Text, View, Window, compareRgbaImages, createApp, readPngRgba, type Renderer, type RgbaImage, type Style } from "@tarve/core";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { smokeRendererModes } from "./smoke-renderer-modes";

/** A channel may differ by this much before the pixel counts as different. */
const THRESHOLD = Number(process.env.THRESHOLD ?? 40);
/** Share of pixels allowed to differ beyond THRESHOLD (anti-aliased edges). */
const MAX_RATIO = Number(process.env.MAX_RATIO ?? 0.01);

/** Logical x ranges of the stripe bands in `BlurPairs`, from its left: under each box and between them. */
const BANDS = { left: [24, 158], gap: [208, 238], right: [288, 422] } as const;

const FADE = "linear-gradient(to bottom, black, transparent)";
/** A plain blur but for its merge key. */
const merged = (merge: string): Style => ({ glass: { blur: 12, merge, blend: 20 } });
/** Two blurred boxes over stripes, one masked to fade out downwards; their ids are `<name>-left` and `<name>-right`. */
interface Pair { name: string; left: Style; right: Style; masked: "left" | "right" }
const PAIRS: Pair[] = [
  { name: "backdrop", left: { backdropBlur: 12, maskImage: FADE }, right: { backdropBlur: 12 }, masked: "left" },
  // Glass that merges, under a mask or not: each box keeps its own masks, the unmasked one too.
  { name: "merged-first", left: { ...merged("first"), maskImage: FADE }, right: merged("first"), masked: "left" },
  { name: "merged-second", left: merged("second"), right: { ...merged("second"), maskImage: FADE }, masked: "right" },
];

/** Logical height of a pair's row: its boxes, with 20 px of stripes above and below. */
const ROW = 112;

/**
 * Stripes under the pairs' boxes, all painted before the first box: the CPU renderer shades
 * every glass box from what the frame painted before its first one. The stripes stop 24 px
 * inside each box's sides and run 20 px past its top and bottom: around its edges a blur sees
 * the same whether it repeats them or reads past them.
 */
function BlurPairs() {
  const stripes = Object.values(BANDS).flatMap(([from, to]) => Array.from({ length: (to - from + 2) / 4 }, (_, i) =>
    <View key={from + i * 4} style={{ position: "absolute", left: from + i * 4, top: 0, width: 2, height: ROW * PAIRS.length, background: "#000000" }} />));
  return (
    <View style={{ position: "relative", width: 448, height: ROW * PAIRS.length }}>
      {stripes}
      {PAIRS.flatMap((pair, row) => [
        <View key={`${pair.name}-left`} id={`${pair.name}-left`} style={{ position: "absolute", left: 0, top: row * ROW + 20, width: 184, height: 72, ...pair.left }} />,
        <View key={`${pair.name}-right`} id={`${pair.name}-right`} style={{ position: "absolute", left: 264, top: row * ROW + 20, width: 184, height: 72, ...pair.right }} />,
      ])}
    </View>
  );
}

function Scene() {
  return (
    <Window title="Renderer parity" width={480} height={700} resizable={false} style={{ background: "#f4f4f5" }}>
      <Column padding={16} gap={12}>
        <Row gap={12}>
          <View style={{ width: 80, height: 56, background: "#2563eb" }} />
          <View style={{ width: 80, height: 56, radius: 14, background: "#16a34a" }} />
          <View style={{ width: 80, height: 56, radius: 28, borderWidth: 4, borderColor: "#dc2626", background: "#ffffff" }} />
          <View style={{ width: 80, height: 56, radius: 10, background: "#f59e0b", boxShadow: { y: 6, blur: 14, color: "#00000059" } }} />
        </Row>
        <Row gap={12}>
          <View style={{ width: 172, height: 56, radius: 8, background: "linear-gradient(90deg, #7c3aed, #06b6d4)" }} />
          <View style={{ width: 172, height: 56, radius: 8, background: "#0f172a80", borderWidth: 1, borderColor: "#0f172a" }} />
        </Row>
        <canvas width={172} height={56} onDraw={ctx => {
          const linear = ctx.createLinearGradient(0, 0, 172, 0);
          linear.addColorStop(0, "#7c3aed"); linear.addColorStop(1, "#06b6d4");
          ctx.fillStyle = linear;
          ctx.beginPath(); ctx.moveTo(0, 56); ctx.quadraticCurveTo(86, -20, 172, 56); ctx.fill();
          // Paths with no area fill nothing, whatever the gradient.
          ctx.beginPath(); ctx.moveTo(0, 50); ctx.lineTo(172, 50); ctx.fill();
          const radial = ctx.createRadialGradient(86, 28, 0, 86, 28, 40);
          radial.addColorStop(0, "#dc2626"); radial.addColorStop(1, "#111827");
          ctx.fillStyle = radial;
          ctx.beginPath(); ctx.moveTo(0, 28); ctx.lineTo(172, 28); ctx.fill();
        }} />
        <Text style={{ fontSize: 22, fontWeight: 700, foreground: "#111827" }}>Tarve renders this twice</Text>
        <Text style={{ fontSize: 14, foreground: "#374151" }}>Regular text, numbers 0123456789 and punctuation: ,.;!?</Text>
        <BlurPairs />
      </Column>
    </Window>
  );
}

/** Logical x, y, width, height. */
type Box = [number, number, number, number];
/** What a child reports beside its capture: the backend that drew it and the blurred boxes by id. */
interface Capture { renderer: string; boxes: Record<string, Box> }

async function capture(renderer: Renderer, path: string): Promise<void> {
  const app = createApp(Scene, { debug: true, renderer });
  try {
    await app.ready;
    let previous = await app.inspect();
    for (let stable = 0; stable < 3;) {
      await sleep(50);
      const current = await app.inspect();
      stable = current.frames > 0 && current.frames === previous.frames ? stable + 1 : 0;
      previous = current;
    }
    await app.capture(path);
    const box = (id: string): Box => {
      const node = previous.nodes.find(node => node.id === id);
      if (!node) throw new Error(`no node ${id}`);
      return [node.x, node.y, node.width, node.height];
    };
    const boxes = Object.fromEntries(PAIRS.flatMap(pair => [`${pair.name}-left`, `${pair.name}-right`]).map(id => [id, box(id)]));
    // The snapshot names its backend beyond the typed fields.
    const report: Capture = { renderer: (previous as unknown as { renderer: string }).renderer, boxes };
    writeFileSync(path + ".json", JSON.stringify(report));
  } finally {
    app.close();
  }
}

// One native app per process: each renderer captures in a child of this script.
if (process.env.PARITY_RENDERER) {
  await capture(process.env.PARITY_RENDERER as Renderer, process.env.PARITY_OUT!);
  process.exit(0);
}

interface Target { name: string; renderer: Renderer; backend: RegExp; env: Record<string, string | undefined> }
// The smokes' renderer modes, CPU first. On Windows the default GPU renderer is D3D11, and a GPU
// window starts on the CPU renderer until its device exists, unless TARVE_CPU_FIRST=0; Vello draws
// there only with WGPU_BACKEND set.
const targets: Target[] = smokeRendererModes().map(({ renderer, wgpuBackend }): Target => {
  if (renderer === "cpu") return { name: "cpu", renderer, backend: /^Cpu$/, env: {} };
  if (wgpuBackend) return { name: "vello", renderer, backend: /^Gpu\(/, env: { WGPU_BACKEND: process.env.PARITY_WGPU_BACKEND ?? wgpuBackend } };
  return process.platform === "win32"
    ? { name: "d3d11", renderer, backend: /^D3d11$/, env: { TARVE_CPU_FIRST: "0", WGPU_BACKEND: undefined } }
    : { name: "vello", renderer, backend: /^Gpu\(/, env: {} };
});

function captureIn(target: Target, path: string): Capture {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries({ ...process.env, ...target.env, PARITY_RENDERER: target.renderer, PARITY_OUT: path })) {
    if (value !== undefined) env[key] = value;
  }
  const child = Bun.spawnSync([process.execPath, import.meta.path], { env, stdout: "inherit", stderr: "inherit" });
  if (child.exitCode !== 0) throw new Error(`${target.name} capture failed (exit ${child.exitCode})`);
  const report = JSON.parse(readFileSync(path + ".json", "utf8")) as Capture;
  if (!target.backend.test(report.renderer)) throw new Error(`${target.name} capture was drawn by ${report.renderer}`);
  return report;
}

/** Mean difference between neighbouring pixels along logical row `y`, from `x0` to `x1`. */
function contrast(image: RgbaImage, scale: number, x0: number, x1: number, y: number): number {
  const row = Math.round(y * scale) * image.width;
  let sum = 0, count = 0;
  for (let x = Math.round(x0 * scale); x < Math.round(x1 * scale) - 1; x++) {
    sum += Math.abs(image.rgba[(row + x) * 4 + 1]! - image.rgba[(row + x + 1) * 4 + 1]!);
    count++;
  }
  return sum / count;
}

/** The share of their contrast the stripes keep near the top and the bottom of `pair`'s box on `side`. */
function kept(image: RgbaImage, scale: number, report: Capture, pair: Pair, side: "left" | "right") {
  const [, y, , height] = report.boxes[`${pair.name}-${side}`]!;
  // `BlurPairs` starts where its left boxes do; between the two boxes the stripes are bare.
  const left = report.boxes[`${pair.name}-left`]![0];
  const [from, to] = BANDS[side];
  const share = (row: number) => contrast(image, scale, left + from + 8, left + to - 8, row) / contrast(image, scale, left + BANDS.gap[0], left + BANDS.gap[1], row);
  return { top: share(y + height * 0.1), bottom: share(y + height * 0.9) };
}

const out = resolve("work");
mkdirSync(out, { recursive: true });
const paths = targets.map(target => resolve(out, `renderer-parity-${target.name}.png`));
const reports = targets.map((target, index) => captureIn(target, paths[index]!));
const images = await Promise.all(paths.map(path => readPngRgba(path)));
const failures: string[] = [];
images.forEach((image, index) => {
  const name = targets[index]!.name, report = reports[index]!;
  // The mask keeps 90% of the blur near its top and 10% near its bottom: the stripes keep 10% and
  // 90% of their contrast there. Unmasked, the blur hides them all the way down.
  const scale = image.width / 480;
  for (const pair of PAIRS) {
    const masked = kept(image, scale, report, pair, pair.masked), plain = kept(image, scale, report, pair, pair.masked === "left" ? "right" : "left");
    console.log(JSON.stringify({ renderer: name, backend: report.renderer, pair: pair.name, masked, plain }));
    if (!(masked.top < 0.25 && masked.bottom > 0.75 && plain.bottom < 0.25)) {
      failures.push(`${name}: ${pair.name}: the masked box's blur keeps ${masked.top.toFixed(2)} of the stripes' contrast at its top and ${masked.bottom.toFixed(2)} at its bottom (unmasked ${plain.bottom.toFixed(2)})`);
    }
  }
  if (index === 0) return;
  const result = compareRgbaImages(image, images[0]!, { threshold: THRESHOLD });
  console.log(JSON.stringify({ renderer: name, ...result, threshold: THRESHOLD, maxRatio: MAX_RATIO }));
  if (result.differenceRatio > MAX_RATIO) {
    failures.push(`${name}: ${(result.differenceRatio * 100).toFixed(2)}% of pixels differ from cpu beyond ${THRESHOLD} (allowed ${(MAX_RATIO * 100).toFixed(2)}%); see ${paths[0]} and ${paths[index]}`);
  }
});
if (failures.length) {
  for (const failure of failures) console.error(`renderer parity: ${failure}`);
  process.exit(1);
}
if (process.env.KEEP !== "1") for (const path of paths) for (const file of [path, path + ".json"]) rmSync(file, { force: true });
console.log("renderer parity ok");
process.exit(0);
