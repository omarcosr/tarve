// The CPU renderer and the GPU ones (D3D11 and Vello on Windows, Vello elsewhere) must draw the
// same scene alike: one window per renderer captures it and the frames are compared pixel by
// pixel. Edges and glyph anti-aliasing may differ a little; shapes, colors, shadows, backdrop
// blur, text placement and the touch selection's handles and toolbar may not.
//   bun run test:renderer-parity          # KEEP=1 keeps work/renderer-parity-*.png
//   PARITY_WGPU_BACKEND=vulkan            # Vello's backend on Windows (default dx12)
//   TARVE_SMOKE_FORCED_WGPU=0             # leaves Vello out on Windows (it needs a real GPU adapter)
import { Column, Image, Row, Scroll, Svg, Text, View, Window, compareRgbaImages, createApp, darkTheme, readPngRgba, type Renderer, type RgbaImage, type Style } from "@tarve/core";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { smokeRendererModes } from "./smoke-renderer-modes";

/** A channel may differ by this much before the pixel counts as different. */
const THRESHOLD = Number(process.env.THRESHOLD ?? 40);
/** Share of pixels allowed to differ beyond THRESHOLD (anti-aliased edges). */
const MAX_RATIO = Number(process.env.MAX_RATIO ?? 0.01);

/** Logical width of the window: two columns of 448 px. */
const WIDTH = 944;
/** Logical x ranges of the stripe bands in `BlurPairs` and `GlassCases`, from their left: under each box and between them. */
const BANDS = { left: [24, 158], gap: [208, 238], right: [288, 422] } as const;

const FADE = "linear-gradient(to bottom, black, transparent)";
/** A plain blur but for its merge key. */
const merged = (merge: string): Style => ({ glass: { blur: 12, merge, blend: 20 } });
/** Merged glass that blends far: drawn as one surface, the second box lies well inside its reach. */
const fused = (merge: string): Style => ({ glass: { blur: 12, merge, blend: 40 } });
/** The bar `GlassCases` paints after its first box, under the second (logical, from the row's top left). */
const BAR = { left: 300, top: 46, width: 112, height: 20 } as const;
/** Where the clip around `GlassCases`' clipped pair ends, inside its second box. */
const CLIP = 356;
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
 * Stripes under `rows` rows of boxes, painted before the first box. They stop 24 px inside each
 * box's sides and run 20 px past its top and bottom: around its edges a blur sees the same
 * whether it repeats them or reads past them.
 */
function stripes(rows: number) {
  return Object.values(BANDS).flatMap(([from, to]) => Array.from({ length: (to - from + 2) / 4 }, (_, i) =>
    <View key={from + i * 4} style={{ position: "absolute", left: from + i * 4, top: 0, width: 2, height: ROW * rows, background: "#000000" }} />));
}

/** A box of a row: 184 × 72 px, 20 px below the row's top, at `left`. */
const box = (left: number, top: number, style: Style): Style => ({ position: "absolute", left, top: top + 20, width: 184, height: 72, ...style });

function BlurPairs() {
  return (
    <View style={{ position: "relative", width: 448, height: ROW * PAIRS.length + 48 }}>
      {stripes(PAIRS.length)}
      <View style={{ position: "absolute", left: 0, top: ROW * PAIRS.length, width: 176, height: 48, background: "linear-gradient(#f59e0b, #2563eb)" }} />
      {/* 2 px stripes under `staged`: a function before the blur clamps each pixel, not the blend of two. */}
      {Array.from({ length: 30 }, (_, i) =>
        <View key={`staged-${i}`} style={{ position: "absolute", left: 200 + i * 4, top: ROW * PAIRS.length, width: 2, height: 48, background: "#404040" }} />)}
      {PAIRS.flatMap((pair, row) => [
        <View key={`${pair.name}-left`} id={`${pair.name}-left`} style={box(0, row * ROW, pair.left)} />,
        <View key={`${pair.name}-right`} id={`${pair.name}-right`} style={box(264, row * ROW, pair.right)} />,
      ])}
      {/* Backdrop colour functions, over a gradient painted before the first glass box like the stripes. */}
      <View style={{ position: "absolute", left: 12, top: ROW * PAIRS.length + 8, width: 40, height: 32, backdropFilter: "grayscale(1) invert(1) brightness(1.2)" }} />
      {/* More functions than a few, each clamped; and functions on both sides of the blur. */}
      <View style={{ position: "absolute", left: 68, top: ROW * PAIRS.length + 8, width: 40, height: 32, backdropFilter: "brightness(2) brightness(2) brightness(2) brightness(2) brightness(0.5) sepia(0.5)" }} />
      <View style={{ position: "absolute", left: 124, top: ROW * PAIRS.length + 8, width: 40, height: 32, backdropFilter: "brightness(1.6) blur(4px) contrast(1.3)" }} />
      <View id="staged" style={{ position: "absolute", left: 236, top: ROW * PAIRS.length + 8, width: 40, height: 32, backdropFilter: "brightness(2) blur(8px)" }} />
    </View>
  );
}

/**
 * Glass each box of which blurs what was painted before it, as CSS `backdrop-filter`: a red bar
 * painted after the first box and under the second; then merged boxes drawn as one surface under
 * one mask and inside one clip that cuts the second box at `CLIP`.
 */
function GlassCases() {
  // Inside a parent where the row's boxes are.
  const pair = (name: string, style: Style) => [0, 264].map((left, index) =>
    <View key={index} id={`${name}-${index ? "right" : "left"}`} style={{ position: "absolute", left, top: 0, width: 184, height: 72, ...style }} />);
  return (
    <View style={{ position: "relative", width: 448, height: ROW * 3 }}>
      {stripes(3)}
      <View key="between-left" id="between-left" style={box(0, 0, { backdropBlur: 12 })} />
      <View key="between-bar" style={{ position: "absolute", ...BAR, background: "#dc2626" }} />
      <View key="between-right" id="between-right" style={box(264, 0, { backdropBlur: 12 })} />
      <View key="fused-masked" style={{ position: "absolute", left: 0, top: ROW + 20, width: 448, height: 72, maskImage: FADE }}>
        {pair("fused-masked", fused("masked"))}
      </View>
      <View key="fused-clipped" style={{ position: "absolute", left: 0, top: ROW * 2 + 20, width: CLIP, height: 72, overflow: "hidden" }}>
        {pair("fused-clipped", fused("clipped"))}
      </View>
    </View>
  );
}

/**
 * An SVG image whose `<style>` asks for the scheme (the window's theme is dark) and whose
 * `currentColor` is the node's colour: each renderer draws the same variant.
 */
const SCHEMED_SVG = new TextEncoder().encode(`<svg xmlns="http://www.w3.org/2000/svg" width="140" height="48"><style>
  .card { fill: #e5e7eb } text { fill: #111827 }
  @media (prefers-color-scheme: dark) { .card { fill: #1f2937 } text { fill: #f9fafb } }
</style><rect class="card" width="140" height="48" rx="8"/><circle cx="20" cy="24" r="10" fill="currentColor"/>
<text x="38" y="30" font-family="Arial, sans-serif" font-size="16" font-weight="bold">Scheme</text></svg>`);

/** SVG text: family, size, weight, style, anchor, letter-spacing, a transform, a stroke and a tspan. */
function SvgText() {
  return (
    <Svg width={290} height={48} viewBox="0 0 290 48" fill="#111827" stroke="none" color="#2563eb">
      <text x={4} y={20} fontFamily="Arial, sans-serif" fontSize={18} fontWeight={700}>Svg text <tspan fill="currentColor" fontStyle="italic">italic</tspan></text>
      <text x={286} y={20} textAnchor="end" fontFamily="'Courier New', monospace" fontSize={14} letterSpacing={2}>mono</text>
      <text x={4} y={44} fontFamily="Georgia, serif" fontSize={16} fill="none" stroke="#dc2626" strokeWidth={1}>Outlined</text>
      <text transform="translate(200 44) rotate(-12)" fontFamily="Arial, sans-serif" fontSize={13}>rotated</text>
    </Svg>
  );
}

/** A scroll view of two sections, each with a header sticky at its top, and a footer sticky at its bottom. */
const STICKY = { width: 300, height: 160, head: 24, row: 30, rows: 6, foot: 20 } as const;
const STICKY_SECTION = STICKY.head + STICKY.row * STICKY.rows;
/** Scroll offsets it is captured at: both headers in place, the first pushed out by the end of its section, the second at the top. */
const STICKY_SCROLLS = [0, 60, 190, 260];
const STICKY_COLORS = { "sticky-head-0": [0xdc, 0x26, 0x26], "sticky-head-1": [0x7c, 0x3a, 0xed], "sticky-foot": [0x25, 0x63, 0xeb] } as const;
const STICKY_IDS = ["sticky-list", "sticky-row-0", ...Object.keys(STICKY_COLORS)];

function StickyList() {
  return (
    <Scroll id="sticky-list" style={{ width: STICKY.width, height: STICKY.height, shrink: 0, background: "#ffffff", scrollbarWidth: "none" }}>
      {[0, 1].map(section => (
        <Column key={section} style={{ shrink: 0 }}>
          <View id={`sticky-head-${section}`} style={{ position: "sticky", top: 0, height: STICKY.head, shrink: 0, background: section ? "#7c3aed" : "#dc2626" }} />
          {Array.from({ length: STICKY.rows }, (_, row) => (
            <View key={row} id={`sticky-row-${section * STICKY.rows + row}`} style={{ height: STICKY.row, shrink: 0, background: row % 2 ? "#e5e7eb" : "#9ca3af" }} />
          ))}
        </Column>
      ))}
      <View id="sticky-foot" style={{ position: "sticky", bottom: 0, height: STICKY.foot, shrink: 0, background: "#2563eb" }} />
    </Scroll>
  );
}

function Scene() {
  return (
    <Window title="Renderer parity" width={WIDTH} height={840} resizable={false} theme={darkTheme} style={{ background: "#f4f4f5" }}>
      <Row padding={16} gap={16} align="start">
      <Column gap={12}>
        <Text id="touch-words" style={{ fontSize: 14, foreground: "#111827", userSelect: "text" }}>Touch selection handles and toolbar</Text>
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
        <Row gap={12}>
          {/* Colour filters: per draw on a solid box, through a layer with children, a gradient or a backdrop. */}
          <View style={{ width: 64, height: 48, radius: 8, background: "#dc2626", filter: "hue-rotate(120deg) saturate(2) brightness(0.9)" }} />
          <View style={{ width: 64, height: 48, radius: 8, background: "linear-gradient(90deg, #7c3aed, #06b6d4)", filter: "sepia(0.7) contrast(1.5)" }} />
          <View style={{ width: 64, height: 48, background: "#16a34a", filter: "invert(1) opacity(0.6)" }}>
            <View style={{ width: 32, height: 24, background: "#f59e0b" }} />
          </View>
          <View style={{ width: 64, height: 48, background: "#2563eb", filter: "grayscale(1) blur(2px)" }} />
          {/* A border a colour function clamps where it meets the background: through a layer. */}
          <View style={{ width: 64, height: 48, radius: 12, background: "#202020", borderWidth: 4, borderColor: "#e0e0e0", filter: "brightness(2)" }} />
        </Row>
        <Text style={{ fontSize: 22, fontWeight: 700, foreground: "#111827" }}>Tarve renders this twice</Text>
        <Text style={{ fontSize: 14, foreground: "#374151" }}>Regular text, numbers 0123456789 and punctuation: ,.;!?</Text>
        <Row gap={12}>
          <SvgText />
          <View style={{ foreground: "#16a34a" }}>
            <Image src={{ bytes: SCHEMED_SVG, mediaType: "image/svg+xml" }} width={140} height={48} />
          </View>
        </Row>
        <BlurPairs />
      </Column>
      <Column gap={12}>
        <GlassCases />
        <StickyList />
      </Column>
      </Row>
    </Window>
  );
}

/** The boxes whose places a capture reports, by id. */
const BOX_IDS = [...PAIRS.map(pair => pair.name), "between", "fused-masked", "fused-clipped"].flatMap(name => [`${name}-left`, `${name}-right`]);

/** Logical x, y, width, height. */
type Box = [number, number, number, number];
/**
 * What a child reports beside its capture: the backend that drew it, the blurred boxes by id and,
 * for each of `STICKY_SCROLLS` (captured to `stickyPath`), the sticky list's boxes.
 */
interface Capture { renderer: string; boxes: Record<string, Box>; sticky: Record<string, Box>[] }

const stickyPath = (path: string, index: number) => `${path}.sticky-${index}.png`;

async function capture(renderer: Renderer, path: string): Promise<void> {
  const app = createApp(Scene, { debug: true, renderer });
  try {
    await app.ready;
    let previous = await app.inspect();
    const settle = async () => {
      for (let stable = 0; stable < 3;) {
        await sleep(50);
        const current = await app.inspect();
        stable = current.frames > 0 && current.frames === previous.frames ? stable + 1 : 0;
        previous = current;
      }
    };
    // A finger's long press on a word: the touch selection's handles and floating toolbar.
    const words = previous.nodes.find(node => node.id === "touch-words");
    if (!words) throw new Error("no node touch-words");
    app.debug({ type: "input", action: "move", pointerType: "touch", x: words.x + 4, y: words.y + words.height / 2 });
    app.debug({ type: "input", action: "down", pointerType: "touch", clickCount: 1, longPress: true });
    app.debug({ type: "input", action: "up", pointerType: "touch" });
    const touch = (await app.inspect()).touchSelection;
    if (!touch?.toolbar || touch.handles.length !== 2) throw new Error(`the long press shows no handles and toolbar: ${JSON.stringify(touch)}`);
    await settle();
    await app.capture(path);
    const box = (id: string): Box => {
      const node = previous.nodes.find(node => node.id === id);
      if (!node) throw new Error(`no node ${id}`);
      return [node.x, node.y, node.width, node.height];
    };
    const boxes = Object.fromEntries([...BOX_IDS, "staged"].map(id => [id, box(id)]));
    // The snapshot names its backend beyond the typed fields.
    const report: Capture = { renderer: (previous as unknown as { renderer: string }).renderer, boxes, sticky: [] };
    const [listX, listY] = box("sticky-list");
    app.debug({ type: "input", action: "move", x: listX + STICKY.width / 2, y: listY + STICKY.height / 2 } as never);
    for (const [index, scroll] of STICKY_SCROLLS.entries()) {
      if (index > 0) {
        app.debug({ type: "input", action: "wheel", deltaY: scroll - STICKY_SCROLLS[index - 1]! } as never);
        await settle();
      }
      await app.capture(stickyPath(path, index));
      report.sticky.push(Object.fromEntries(STICKY_IDS.map(id => [id, box(id)])));
    }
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

/** Mean green level of the logical rectangle `x, y, width, height`. */
function mean(image: RgbaImage, scale: number, x: number, y: number, width: number, height: number): number {
  let sum = 0, count = 0;
  for (let row = Math.round(y * scale); row < Math.round((y + height) * scale); row++) {
    for (let column = Math.round(x * scale); column < Math.round((x + width) * scale); column++) {
      sum += image.rgba[(row * image.width + column) * 4 + 1]!;
      count++;
    }
  }
  return sum / count;
}

/**
 * The share of their contrast the stripes keep along logical row `y` over `band` (8 px in from
 * each end) of the row whose boxes are `name`-left and `name`-right, against the bare stripes
 * between the boxes.
 */
function share(image: RgbaImage, scale: number, report: Capture, name: string, [from, to]: readonly [number, number], y: number) {
  // The stripes start where the row's left box does.
  const left = report.boxes[`${name}-left`]![0];
  return contrast(image, scale, left + from + 8, left + to - 8, y) / contrast(image, scale, left + BANDS.gap[0], left + BANDS.gap[1], y);
}

/** The share of their contrast the stripes keep near the top and the bottom of `name`'s box on `side`. */
function kept(image: RgbaImage, scale: number, report: Capture, name: string, side: "left" | "right") {
  const [, y, , height] = report.boxes[`${name}-${side}`]!;
  const row = (at: number) => share(image, scale, report, name, BANDS[side], at);
  return { top: row(y + height * 0.1), bottom: row(y + height * 0.9) };
}

/** Red over green at the pixel of logical `x`, `y`. */
function redness(image: RgbaImage, scale: number, x: number, y: number): number {
  const at = (Math.round(y * scale) * image.width + Math.round(x * scale)) * 4;
  return image.rgba[at]! - image.rgba[at + 1]!;
}

/** The red, green and blue of the pixel at logical `x`, `y`. */
function rgbAt(image: RgbaImage, scale: number, x: number, y: number): number[] {
  const at = (Math.round(y * scale) * image.width + Math.round(x * scale)) * 4;
  return [image.rgba[at]!, image.rgba[at + 1]!, image.rgba[at + 2]!];
}

/** The largest step of red over green between neighbouring pixels down logical column `x`, from `y0` to `y1`. */
function redStep(image: RgbaImage, scale: number, x: number, y0: number, y1: number): number {
  let worst = 0;
  for (let y = Math.round(y0 * scale); y < Math.round(y1 * scale); y++) {
    worst = Math.max(worst, Math.abs(redness(image, 1, x * scale, y + 1) - redness(image, 1, x * scale, y)));
  }
  return worst;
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
  const scale = image.width / WIDTH;
  for (const pair of PAIRS) {
    const masked = kept(image, scale, report, pair.name, pair.masked), plain = kept(image, scale, report, pair.name, pair.masked === "left" ? "right" : "left");
    console.log(JSON.stringify({ renderer: name, backend: report.renderer, pair: pair.name, masked, plain }));
    if (!(masked.top < 0.25 && masked.bottom > 0.75 && plain.bottom < 0.25)) {
      failures.push(`${name}: ${pair.name}: the masked box's blur keeps ${masked.top.toFixed(2)} of the stripes' contrast at its top and ${masked.bottom.toFixed(2)} at its bottom (unmasked ${plain.bottom.toFixed(2)})`);
    }
  }
  // The bar painted after the first box shows through the second one, blurred: its edges step by
  // a few levels, and its middle stays red.
  const [left, top] = report.boxes["between-left"]!, [, y, , height] = report.boxes["between-right"]!;
  const barX = left + BAR.left + BAR.width / 2;
  const between = { step: redStep(image, scale, barX, y + 8, y + height - 8), middle: redness(image, scale, barX, top - 20 + BAR.top + BAR.height / 2) };
  console.log(JSON.stringify({ renderer: name, case: "between", ...between }));
  if (!(between.step < 40 && between.middle > 60)) {
    failures.push(`${name}: between: under the second box the bar's edge steps by ${between.step} and its middle is ${between.middle} redder than green`);
  }
  // Merged boxes fused into one surface under one mask: each fades with it.
  const fusedMasked = { left: kept(image, scale, report, "fused-masked", "left"), right: kept(image, scale, report, "fused-masked", "right") };
  console.log(JSON.stringify({ renderer: name, case: "fused-masked", ...fusedMasked }));
  for (const [side, { top, bottom }] of Object.entries(fusedMasked)) {
    if (!(top < 0.25 && bottom > 0.75)) failures.push(`${name}: fused-masked: the ${side} box's blur keeps ${top.toFixed(2)} of the stripes' contrast at its top and ${bottom.toFixed(2)} at its bottom`);
  }
  // Merged boxes fused into one surface inside one clip: the second box's glass ends where the clip does.
  const [, clippedY, , clippedHeight] = report.boxes["fused-clipped-right"]!, middle = clippedY + clippedHeight / 2;
  const fusedClipped = {
    first: share(image, scale, report, "fused-clipped", BANDS.left, middle),
    inside: share(image, scale, report, "fused-clipped", [BANDS.right[0], CLIP], middle),
    outside: share(image, scale, report, "fused-clipped", [CLIP, BANDS.right[1]], middle),
  };
  console.log(JSON.stringify({ renderer: name, case: "fused-clipped", ...fusedClipped }));
  if (!(fusedClipped.first < 0.25 && fusedClipped.inside < 0.25 && fusedClipped.outside > 0.75)) {
    failures.push(`${name}: fused-clipped: the stripes keep ${fusedClipped.first.toFixed(2)} of their contrast under the first box, ${fusedClipped.inside.toFixed(2)} under the second inside the clip and ${fusedClipped.outside.toFixed(2)} past the clip`);
  }
  if (index === 0) return;
  // Too few pixels for the image-wide ratio to see: the inside of `staged` on its own.
  const staged = (picture: RgbaImage) => {
    const [x, y, width, height] = reports[0]!.boxes.staged!;
    return mean(picture, scale, x + 8, y + 8, width - 16, height - 16);
  };
  const stagedGap = Math.abs(staged(image) - staged(images[0]!));
  if (stagedGap > 6) failures.push(`${name}: the backdrop brightened before its blur averages ${staged(image).toFixed(1)} inside \`staged\`, cpu ${staged(images[0]!).toFixed(1)} (allowed 6 apart)`);
  const result = compareRgbaImages(image, images[0]!, { threshold: THRESHOLD });
  console.log(JSON.stringify({ renderer: name, ...result, threshold: THRESHOLD, maxRatio: MAX_RATIO }));
  if (result.differenceRatio > MAX_RATIO) {
    failures.push(`${name}: ${(result.differenceRatio * 100).toFixed(2)}% of pixels differ from cpu beyond ${THRESHOLD} (allowed ${(MAX_RATIO * 100).toFixed(2)}%); see ${paths[0]} and ${paths[index]}`);
  }
});
// The sticky list at each scroll: its headers and footer where CSS puts them, painted there (a later
// one over an earlier), and alike on every renderer.
const stickyShots = await Promise.all(paths.map(path => Promise.all(STICKY_SCROLLS.map((_, index) => readPngRgba(stickyPath(path, index))))));
stickyShots.forEach((shots, target) => {
  const name = targets[target]!.name, report = reports[target]!;
  shots.forEach((image, index) => {
    const boxes = report.sticky[index]!;
    const [listX, listY] = boxes["sticky-list"]!;
    const top = (id: string) => boxes[id]![1] - listY;
    const scroll = STICKY.head - top("sticky-row-0");
    const expected: [keyof typeof STICKY_COLORS, number, number][] = [
      ["sticky-head-0", Math.min(0, STICKY_SECTION - STICKY.head - scroll), STICKY.head],
      ["sticky-head-1", Math.max(0, STICKY_SECTION - scroll), STICKY.head],
      ["sticky-foot", Math.min(2 * STICKY_SECTION - scroll, STICKY.height - STICKY.foot), STICKY.foot],
    ];
    console.log(JSON.stringify({ renderer: name, case: "sticky", scroll, ...Object.fromEntries(expected.map(([id]) => [id, top(id)])) }));
    if (Math.abs(scroll - STICKY_SCROLLS[index]!) > 0.5) failures.push(`${name}: sticky: the list scrolled to ${scroll}, not ${STICKY_SCROLLS[index]}`);
    const scale = image.width / WIDTH;
    expected.forEach(([id, y, height], order) => {
      if (Math.abs(top(id) - y) > 0.5) failures.push(`${name}: sticky at ${scroll}: ${id} is ${top(id)} px from the list's top, not ${y}`);
      const middle = y + height / 2;
      if (middle < 0 || middle >= STICKY.height || expected.slice(order + 1).some(([, other, size]) => other <= middle && middle < other + size)) return;
      const pixel = rgbAt(image, scale, listX + STICKY.width / 2, listY + middle);
      if (pixel.some((value, channel) => Math.abs(value - STICKY_COLORS[id][channel]!) > THRESHOLD)) {
        failures.push(`${name}: sticky at ${scroll}: ${id} is not painted where it shows (${pixel.join(", ")} at ${middle} px)`);
      }
    });
    if (target === 0) return;
    const result = compareRgbaImages(image, stickyShots[0]![index]!, { threshold: THRESHOLD });
    console.log(JSON.stringify({ renderer: name, case: "sticky", scroll, ...result, threshold: THRESHOLD, maxRatio: MAX_RATIO }));
    if (result.differenceRatio > MAX_RATIO) {
      failures.push(`${name}: sticky at ${scroll}: ${(result.differenceRatio * 100).toFixed(2)}% of pixels differ from cpu beyond ${THRESHOLD}; see ${stickyPath(paths[0]!, index)} and ${stickyPath(paths[target]!, index)}`);
    }
  });
});
if (failures.length) {
  for (const failure of failures) console.error(`renderer parity: ${failure}`);
  process.exit(1);
}
if (process.env.KEEP !== "1") {
  for (const path of paths) for (const file of [path, path + ".json", ...STICKY_SCROLLS.map((_, index) => stickyPath(path, index))]) rmSync(file, { force: true });
}
console.log("renderer parity ok");
process.exit(0);
