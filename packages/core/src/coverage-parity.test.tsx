import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "./bridge/runtime";
import { readPngRgba, type RgbaImage } from "./visual-testing";

const root = resolve(import.meta.dirname, "../../..");
const core = import.meta.dirname.replaceAll("\\", "/");
// Unit-test jobs run before `build:native`; these need the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const run = process.platform === "win32" && hasNative ? test : test.skip;

/** A directory under work/ for one test's child processes, removed after unless KEEP is set. */
async function inWork<T>(name: string, body: (directory: string) => Promise<T>): Promise<T> {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, name + "-"));
  try {
    return await body(directory);
  } finally {
    if (!process.env.KEEP) rmSync(directory, { recursive: true, force: true });
  }
}

/** Runs `source` in a Bun child of its own (one native app per process) and returns what it
 * prints after "RESULT ", with its stderr. */
async function child<T>(directory: string, name: string, source: string, env: Record<string, string>): Promise<T & { errors: string }> {
  const file = join(directory, name + ".ts");
  writeFileSync(file, source);
  const childEnv: Record<string, string> = { ...env };
  for (const [key, value] of Object.entries(process.env)) {
    if (value !== undefined && key !== "WGPU_BACKEND" && key !== "TARVE_RENDERER" && !(key in childEnv)) childEnv[key] = value;
  }
  const cwd = mkdtempSync(join(directory, name + "-"));
  const process_ = Bun.spawn([process.execPath, file], { cwd, env: childEnv, stdout: "pipe", stderr: "pipe" });
  const timer = setTimeout(() => process_.kill(), 60_000);
  const [output, errors] = await Promise.all([new Response(process_.stdout).text(), new Response(process_.stderr).text(), process_.exited]);
  clearTimeout(timer);
  const line = output.split("\n").find(text => text.startsWith("RESULT "));
  if (!line) throw new Error(`${name} failed: ${errors}`);
  return { ...JSON.parse(line.slice(7)) as T, errors };
}

describe("D3D11 covers an edge inside a device pixel by its area, as the CPU renderer does", () => {
  const panels = ["thin-1", "thin-1.25", "gradient-1", "gradient-1.25", "tail-1", "tail-1.25", "ring-1", "ring-1.25", "stroke-1", "stroke-1.25"] as const;
  // Each renderer draws the same panels in a hidden window. Each panel's content is at 1 or
  // 1.25 device px a unit whatever the display's scale, and 0.3, 0.6 device px off the grid.
  const entry = (renderer: string) => `import { join } from "node:path";
import { createTestRenderer, Column, Path, Row, Svg, View, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
let scale = 0;
const panel = (id: string, k: number, content: () => unknown) => jsx(View, { id, style: { width: 96, height: 76 },
  children: scale ? jsx(View, { style: { width: 72, height: 56, transformMatrix: [k / scale, 0, 0, k / scale, 0.3 / scale, 0.6 / scale] }, children: content() }) : null });
// Dots under two device px across, in one path.
const dots = Array.from({ length: 10 }, (_, i) => {
  const r = 0.55 + (i % 4) * 0.12, x = 4 + i * 6.37, y = 41.3 + (i % 3) * 0.29;
  return "M" + (x - r) + " " + y + "a" + r + " " + r + " 0 1 0 " + 2 * r + " 0a" + r + " " + r + " 0 1 0 " + -2 * r + " 0Z";
}).join("");
// A diagonal line, a curve and a hairline filled as outlines under a device pixel thick.
const thin = () => jsx(Svg, { width: 72, height: 56, viewBox: "0 0 72 56", fill: "#000000", stroke: "none", color: "#000000", children: [
  jsx(Path, { d: "M3 3L69 17L69 17.7L3 3.7Z" }),
  jsx(Path, { d: "M3 32Q36 14 69 32L69 32.6Q36 14.6 3 32.6Z" }),
  jsx(Path, { d: dots }),
  jsx(Path, { d: "M3 53L69 47L69 47.35L3 53.35Z" }),
] });
// Shapes thick overall, each one outline with a tail under a device pixel thick.
const tail = () => jsx(Svg, { width: 72, height: 56, viewBox: "0 0 72 56", fill: "#000000", stroke: "none", color: "#000000", children: [
  jsx(Path, { d: "M4 4L24 4L24 14L68 30L68 30.6L24 15L24 24L4 24Z" }),
  jsx(Path, { d: "M4 44C4 34 22 34 22 44L68 50L68 50.5L22 45C22 54 4 54 4 44Z" }),
] });
const circle = (x: number, y: number, r: number) => "M" + (x - r) + " " + y + "a" + r + " " + r + " 0 1 0 " + 2 * r + " 0a" + r + " " + r + " 0 1 0 " + -2 * r + " 0Z";
// Even-odd rings under a device pixel wide whose two outlines run the same way.
const ring = () => jsx(Svg, { width: 72, height: 56, viewBox: "0 0 72 56", fill: "#000000", stroke: "none", color: "#000000", children: [
  jsx(Path, { fillRule: "evenodd", d: "M4 4H40V30H4ZM4.6 4.6H39.4V29.4H4.6Z" }),
  jsx(Path, { fillRule: "evenodd", d: circle(56, 17, 12) + circle(56, 17, 11.4) }),
  jsx(Path, { fillRule: "evenodd", d: circle(20, 44, 9) + circle(20.2, 44.1, 8.5) }),
] });
// Strokes thinner and thicker than a pixel: miter and round joins, round caps, butt dashes.
const stroke = () => jsx(Svg, { width: 72, height: 56, viewBox: "0 0 72 56", fill: "none", stroke: "#000000", color: "#000000", children: [
  jsx(Path, { d: "M4 6L30 14L56 5L68 18", strokeWidth: 0.6 }),
  jsx(Path, { d: "M4 24Q36 8 68 28", strokeWidth: 1.4 }),
  jsx(Path, { d: "M6 44L17 31L28 44L39 31", strokeWidth: 3.3, strokeLinejoin: "miter" }),
  jsx(Path, { d: "M46 46L55 33L66 46", strokeWidth: 3.3, strokeLinejoin: "round", strokeLinecap: "round" }),
  jsx(Path, { d: "M4 53L68 51", strokeWidth: 1.2, strokeDasharray: "5 2.5" }),
] });
const ramp = "linear-gradient(90deg, #1e3a8a, #9f1239)";
// A gradient box, then one half a unit tall and one half a unit wide.
const gradient = () => jsx(Column, { gap: 3, children: [
  jsx(View, { style: { width: 60, height: 14, background: ramp } }),
  jsx(View, { style: { width: 60, height: 1, background: ramp, transformMatrix: [1, 0, 0, 0.5, 0, 0] } }),
  jsx(View, { style: { width: 1, height: 20, background: ramp, transformMatrix: [0.5, 0, 0, 1, 0, 0] } }),
] });
const renderer = await createTestRenderer(() => jsx(Window, { width: 1020, height: 100, style: { background: "#ffffff", padding: 8 },
  children: jsx(Row, { gap: 4, children: [panel("thin-1", 1, thin), panel("thin-1.25", 1.25, thin), panel("gradient-1", 1, gradient), panel("gradient-1.25", 1.25, gradient),
    panel("tail-1", 1, tail), panel("tail-1.25", 1.25, tail), panel("ring-1", 1, ring), panel("ring-1.25", 1.25, ring),
    panel("stroke-1", 1, stroke), panel("stroke-1.25", 1.25, stroke)] }) }),
  { headless: true, renderer: ${JSON.stringify(renderer)} });
const app = renderer.app;
await renderer.waitForIdle();
scale = (await renderer.inspect()).scale;
app.update();
await renderer.waitForIdle();
const path = join(process.cwd(), "coverage.png");
await app.capture(path);
const snapshot = await renderer.inspect();
const boxes = Object.fromEntries(${JSON.stringify(panels)}.map(id => {
  const node = snapshot.nodes.find(node => node.id === id)!;
  return [id, [node.x, node.y, node.width, node.height].map(value => Math.round(value * scale))];
}));
console.log("RESULT " + JSON.stringify({ renderer: (snapshot as unknown as { renderer: string }).renderer, path, boxes }));
renderer.close();
await app.closed;
process.exit(0);
`;
  type Capture = { renderer: string; path: string; boxes: Record<string, [number, number, number, number]> };
  let captures: Promise<{ cpu: Capture; d3d11: Capture; cpuImage: RgbaImage; d3d11Image: RgbaImage }> | undefined;
  // A GPU window starts on the CPU renderer until its device exists, unless TARVE_CPU_FIRST=0.
  const both = () => captures ??= inWork("coverage-parity", async directory => {
    const cpu = await child<Capture>(directory, "cpu", entry("cpu"), {});
    const d3d11 = await child<Capture>(directory, "gpu", entry("gpu"), { TARVE_CPU_FIRST: "0" });
    const [cpuImage, d3d11Image] = await Promise.all([readPngRgba(cpu.path), readPngRgba(d3d11.path)]);
    return { cpu, d3d11, cpuImage, d3d11Image };
  });
  // The largest channel difference in a panel, and how much ink (darkening of the white
  // background) D3D11 puts there for each unit the CPU renderer does.
  const differences = async (id: string) => {
    const { cpu, d3d11, cpuImage, d3d11Image } = await both();
    expect(cpu.renderer).toMatch(/^Cpu$/);
    expect(d3d11.renderer).toMatch(/^D3d11$/);
    const [x, y, width, height] = cpu.boxes[id]!;
    let worst = 0, cpuInk = 0, d3d11Ink = 0;
    for (let row = y; row < y + height; row++) for (let column = x; column < x + width; column++) {
      const at = (row * cpuImage.width + column) * 4;
      for (let k = 0; k < 3; k++) {
        worst = Math.max(worst, Math.abs(d3d11Image.rgba[at + k]! - cpuImage.rgba[at + k]!));
        cpuInk += 255 - cpuImage.rgba[at + k]!;
        d3d11Ink += 255 - d3d11Image.rgba[at + k]!;
      }
    }
    return { worst, ink: Math.round(d3d11Ink / cpuInk * 1000) / 1000 };
  };
  // Coverage and colours rounded to 8 bits on each renderer (the gradient's colour a few levels
  // apart between the CPU's lookup table and D3D11's interpolation); an edge pixel covered by
  // more than its area is off by tens of levels.
  const TOLERANCE = 8;
  const check = async (ids: string[]) => {
    const results = Object.fromEntries(await Promise.all(ids.map(async id => [id, await differences(id)] as const)));
    for (const id of ids) expect(results[id]!.worst, JSON.stringify(results)).toBeLessThanOrEqual(TOLERANCE);
  };
  run("thin filled paths at 1 and 1.25 device px a unit", () => check(["thin-1", "thin-1.25"]), 150_000);
  run("gradient box edges at 1 and 1.25 device px a unit", () => check(["gradient-1", "gradient-1.25"]), 150_000);
  run("thick filled shapes with a thin tail at 1 and 1.25 device px a unit", () => check(["tail-1", "tail-1.25"]), 150_000);
  run("even-odd rings whose outlines run the same way at 1 and 1.25 device px a unit", () => check(["ring-1", "ring-1.25"]), 150_000);
  run("thin, thick, joined, capped and dashed strokes at 1 and 1.25 device px a unit", () => check(["stroke-1", "stroke-1.25"]), 150_000);
});

describe("D3D11 path coverage beside cached glyphs", () => {
  // Text is drawn once, hidden while a path of 1600 dots moves a hundredth of a unit each frame
  // (a new outline, so new coverage, every frame), then shown again.
  const entry = `import { createTestRenderer, Column, Path, Svg, Text, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
let tick = 0, showText = true;
const dots = () => {
  let d = "";
  for (let i = 0; i < 1600; i++) {
    const x = 4 + (i % 80) * 9.5 + tick * 0.01, y = 4 + Math.floor(i / 80) * 9.5;
    d += "M" + (x - 2.5) + " " + y + "a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0Z";
  }
  return d;
};
const renderer = await createTestRenderer(() => jsx(Window, { width: 800, height: 260, style: { background: "#ffffff" }, children: jsx(Column, { children: [
  jsx(Svg, { width: 770, height: 200, viewBox: "0 0 770 200", fill: "#000000", stroke: "none", color: "#000000", children: jsx(Path, { d: dots() }) }),
  showText ? jsx(Text, { style: { fontSize: 18 }, children: "The quick brown fox jumps over the lazy dog 0123456789" }) : null,
] }) }), { headless: true, renderer: "gpu" });
const app = renderer.app;
const glyphs = async () => (await renderer.inspect() as unknown as { glyphRasterizations: number }).glyphRasterizations;
await renderer.waitForIdle();
const before = await glyphs();
showText = false;
for (; tick < 80; tick++) {
  app.update();
  await renderer.waitForIdle();
}
showText = true;
app.update();
await renderer.waitForIdle();
const after = await glyphs();
const snapshot = await renderer.inspect();
console.log("RESULT " + JSON.stringify({ renderer: (snapshot as unknown as { renderer: string }).renderer, before, after }));
renderer.close();
await app.closed;
process.exit(0);
`;
  run("animated paths leave the text's glyphs cached", async () => {
    const result = await inWork("glyph-pages", directory =>
      child<{ renderer: string; before: number; after: number }>(directory, "glyphs", entry, { TARVE_CPU_FIRST: "0" }));
    expect(result.renderer).toMatch(/^D3d11$/);
    expect(result.before).toBeGreaterThan(0);
    expect(result.after, "glyphs rasterized again after the paths animated").toBe(result.before);
  }, 150_000);
});

describe("D3D11 redraws only what changed beside a path larger than a path page", () => {
  // A crosshatch of hairlines over 560×960 (more edge pixels than a path page holds) left of a
  // legend, for 30 frames: with a dot moving in the same SVG (the hatch is painted again,
  // unchanged), or moving itself a hundredth of a unit each frame. The window is shown (a hidden
  // one presents no frames), off every monitor (TARVE_BACKGROUND=1). TARVE_TRACE_GPU=1 reports
  // the share of the window each frame redraws; TARVE_GPU_DAMAGE_CHECK=1 fails a partial redraw
  // that differs from a full one.
  const entry = (moving: boolean) => `import { createTestRenderer, Column, Path, Row, Svg, Text, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
let tick = 0;
const hatch = () => {
  const shift = ${moving} ? tick * 0.01 : 0;
  let d = "";
  for (let x = 2; x < 460; x += 6) {
    const a = x + shift, b = a + 0.5, c = a + 96.5, e = a + 96;
    d += "M" + a + " 0L" + b + " 0L" + c + " 960L" + e + " 960ZM" + e + " 0L" + c + " 0L" + b + " 960L" + a + " 960Z";
  }
  return d;
};
const dot = () => "M" + (280 + 200 * Math.cos(tick * 0.05)) + " " + (480 + 200 * Math.sin(tick * 0.05)) + "a6 6 0 1 0 12 0a6 6 0 1 0 -12 0Z";
const renderer = await createTestRenderer(() => jsx(Window, { width: 1280, height: 1000, style: { background: "#ffffff" }, children: jsx(Row, { style: { padding: 20, gap: 20 }, children: [
  jsx(Svg, { width: 560, height: 960, viewBox: "0 0 560 960", fill: "#64748b", stroke: "none", children: [
    jsx(Path, { d: hatch() }),
    ${moving} ? null : jsx(Path, { d: dot(), fill: "#dc2626" }),
  ] }),
  jsx(Column, { children: Array.from({ length: 30 }, (_, i) => jsx(Text, { children: "Legend row " + i })) }),
] }) }), { renderer: "gpu" });
const app = renderer.app;
await renderer.waitForIdle();
for (; tick < 30; tick++) {
  app.update();
  await renderer.waitForIdle();
}
const snapshot = await renderer.inspect();
console.log("RESULT " + JSON.stringify({ renderer: (snapshot as unknown as { renderer: string }).renderer }));
renderer.close();
await app.closed;
process.exit(0);
`;
  /** The median share of the window the last 20 frames redrew. */
  const redrawn = async (name: string, moving: boolean) => {
    const result = await inWork("path-tiles", directory => child<{ renderer: string }>(directory, name, entry(moving),
      { TARVE_CPU_FIRST: "0", TARVE_BACKGROUND: "1", TARVE_TRACE_GPU: "1", TARVE_GPU_DAMAGE_CHECK: "1" }));
    expect(result.renderer).toMatch(/^D3d11$/);
    expect(result.errors).not.toContain("differs from a full redraw");
    const shares = [...result.errors.matchAll(/redrawn=([\d.]+)/g)].map(match => Number(match[1])).slice(-20);
    expect(shares.length).toBe(20);
    return shares.sort((a, b) => a - b)[10]!;
  };
  run("the hatch painted again unchanged keeps its tiles", async () => {
    // The dot's tiles, under a tenth of the window.
    expect(await redrawn("unchanged", false)).toBeLessThan(0.1);
  }, 150_000);
  run("the hatch moving redraws its own tiles, not the legend's", async () => {
    // Its tiles are about half the window; a frame redrawn whole reports 1.
    expect(await redrawn("moving", true)).toBeLessThan(0.6);
  }, 150_000);
});

describe("D3D11 redraws only what changed as a picture's texture is made and freed", () => {
  // A 40×40 canvas beside a legend, filled and cleared on alternate frames for 30 frames: a
  // bitmap all transparent shows nothing, so each frame makes its texture or frees it. Traced
  // as in the hatch's tests above.
  const entry = `import { createTestRenderer, Column, Row, Text, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
let tick = 0;
type Context = { fillStyle: string; fillRect(x: number, y: number, w: number, h: number): void; clearRect(x: number, y: number, w: number, h: number): void };
const draw = (ctx: Context) => {
  if (tick % 2) return ctx.clearRect(0, 0, 40, 40);
  ctx.fillStyle = "#dc2626";
  ctx.fillRect(0, 0, 40, 40);
};
const renderer = await createTestRenderer(() => jsx(Window, { width: 1280, height: 1000, style: { background: "#ffffff" }, children: jsx(Row, { style: { padding: 20, gap: 20 }, children: [
  jsx("canvas", { id: "picture", width: 40, height: 40, onDraw: draw }),
  jsx(Column, { children: Array.from({ length: 30 }, (_, i) => jsx(Text, { children: "Legend row " + i })) }),
] }) }), { renderer: "gpu" });
const app = renderer.app;
await renderer.waitForIdle();
for (; tick < 30; tick++) {
  app.update();
  await renderer.waitForIdle();
}
const snapshot = await renderer.inspect();
console.log("RESULT " + JSON.stringify({ renderer: (snapshot as unknown as { renderer: string }).renderer }));
renderer.close();
await app.closed;
process.exit(0);
`;
  run("the legend keeps its tiles", async () => {
    const result = await inWork("picture-tiles", directory => child<{ renderer: string }>(directory, "picture", entry,
      { TARVE_CPU_FIRST: "0", TARVE_BACKGROUND: "1", TARVE_TRACE_GPU: "1", TARVE_GPU_DAMAGE_CHECK: "1" }));
    expect(result.renderer).toMatch(/^D3d11$/);
    expect(result.errors).not.toContain("differs from a full redraw");
    const shares = [...result.errors.matchAll(/redrawn=([\d.]+)/g)].map(match => Number(match[1])).slice(-20);
    expect(shares.length).toBe(20);
    // The canvas's tiles, a small share of the window; a frame redrawn whole reports 1.
    expect(Math.max(...shares), JSON.stringify(shares)).toBeLessThan(0.1);
  }, 150_000);
});

describe("D3D11 redraws a backdrop blurred at half resolution as a full redraw does", () => {
  // A backdrop blur whose region ends at an odd device row (the last row of its half-resolution
  // blur straddles that edge), and a second one painted after it across that edge over a box
  // whose colour changes each frame: each frame redraws both over the box's tiles. Traced as in
  // the hatch's tests above.
  const entry = `import { createTestRenderer, View, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
let tick = 0, scale = 1;
// Layout units a quarter device pixel past device row \`row\`: a plain blur ending there has its region end at \`row\`.
const past = (row: number) => (row + 0.25) / scale;
const renderer = await createTestRenderer(() => {
  const edge = past(2 * Math.round(60 * scale) + 1);
  return jsx(Window, { width: 800, height: 600, style: { background: "#ffffff" }, children: jsx(View, { style: { position: "relative", width: 400, height: 300 }, children: [
    jsx(View, { key: "upper", style: { position: "absolute", left: 40, top: 40, width: 200, height: edge - 40, backdropBlur: 12 } }),
    jsx(View, { key: "box", style: { position: "absolute", left: 40, top: edge, width: 200, height: 16, background: tick % 2 ? "#dc2626" : "#16a34a" } }),
    jsx(View, { key: "lower", style: { position: "absolute", left: 20, top: edge - 24, width: 240, height: 48, backdropBlur: 12 } }),
  ] }) });
}, { renderer: "gpu" });
const app = renderer.app;
await renderer.waitForIdle();
scale = (await renderer.inspect()).scale;
for (; tick < 12; tick++) {
  app.update();
  await renderer.waitForIdle();
}
const snapshot = await renderer.inspect();
console.log("RESULT " + JSON.stringify({ renderer: (snapshot as unknown as { renderer: string }).renderer }));
renderer.close();
await app.closed;
process.exit(0);
`;
  run("the blur over the changing box's edge matches a full redraw", async () => {
    const result = await inWork("half-blur", directory => child<{ renderer: string }>(directory, "half-blur", entry,
      { TARVE_CPU_FIRST: "0", TARVE_BACKGROUND: "1", TARVE_TRACE_GPU: "1", TARVE_GPU_DAMAGE_CHECK: "1" }));
    expect(result.renderer).toMatch(/^D3d11$/);
    expect(result.errors).not.toContain("differs from a full redraw");
    expect([...result.errors.matchAll(/partial=true/g)].length).toBeGreaterThanOrEqual(10);
  }, 150_000);
});
