import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "./bridge/runtime";
import { compileTree } from "./reconciler";
import { diffTrees } from "./reconciler/diff";
import { Window } from "./components";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import type { NativeCanvasList, NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { NativeBytes } from "./bridge/bytes";
import { Path2D } from "./canvas-path";
import { CanvasRenderingContext2D, ImageBitmap, ImageData, OffscreenCanvas, createImageBitmap, parseCanvasFont, type CanvasController } from "./canvas";
import { decodePng } from "./png";
import { tmpdir } from "node:os";
import { libraryCanvasEngine, type BitmapPixels } from "./canvas-engine";
import { canvasLibraryPath } from "./bridge/binding";

// Unit-test jobs run before `build:native`; the bitmap, text measuring and renderer tests need the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
/** An app file on its own; on macOS through tarve run, which gives its window the main thread (src/main-thread.ts). */
const appCommand = (file: string) => process.platform === "darwin" ? [process.execPath, resolve(import.meta.dirname, "../cli.ts"), "run", file] : [process.execPath, file];

/** One op of a list as native/src/canvas.rs reads it. */
type Op = Record<string, unknown> & { op: string };

/** Reads a list (the format native/src/canvas.rs documents) into plain ops. */
function decode(bytes: Uint8Array): { width: number; height: number; clears: boolean; opaque?: true; ops: Op[] } {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  const word = () => { const value = view.getUint32(at, true); at += 4; return value; };
  const float = () => { const value = view.getFloat32(at, true); at += 4; return Math.round(value * 1000) / 1000; };
  const colour = () => { const value = word(); return `#${[value & 255, (value >>> 8) & 255, (value >>> 16) & 255, value >>> 24].map(c => c.toString(16).padStart(2, "0")).join("")}`; };
  const string = () => { const length = word(); const text = new TextDecoder().decode(bytes.subarray(at, at + length)); at += (length + 3) & ~3; return text; };
  const paint = (): unknown => {
    const kind = word();
    if (kind === 0) return colour();
    if (kind === 3) {
      const index = word(), repeat = word();
      return { kind: "pattern", index, repeat: repeat & 255, sampling: repeat >>> 8, matrix: Array.from({ length: 6 }, float), alpha: float() };
    }
    const coords = Array.from({ length: kind === 1 ? 4 : kind === 4 ? 3 : 6 }, float);
    const alpha = float();
    const stops = Array.from({ length: word() }, () => [float(), colour()]);
    return { kind: kind === 1 ? "linear" : kind === 4 ? "conic" : "radial", coords, alpha, stops };
  };
  const path = () => {
    const count = word();
    const end = at + count * 4;
    let text = "";
    while (at < end) {
      const verb = word();
      text += "MLQCZ"[verb]!;
      const points = [1, 1, 2, 3, 0][verb]!;
      text += Array.from({ length: points * 2 }, float).join(" ");
    }
    return text;
  };
  expect(word()).toBe(0x4c435654);
  expect(word()).toBe(3);
  const width = word(), height = word(), flags = word();
  const ops: Op[] = [];
  while (at < bytes.length) {
    const header = word(), code = header & 255, a = (header >>> 8) & 255, b = (header >>> 16) & 255, c = header >>> 24;
    if (code === 1) ops.push({ op: "fill", rule: a ? "evenodd" : "nonzero", paint: paint(), path: path() });
    else if (code === 2) {
      const stroke = { op: "stroke", cap: a, join: b, paint: paint(), width: float(), miter: float(), dashOffset: float() } as Op;
      stroke.dashes = Array.from({ length: word() }, float);
      stroke.path = path();
      ops.push(stroke);
    } else if (code === 3) ops.push({ op: "text", align: a, baseline: b, flags: c, colour: colour(), x: float(), y: float(), size: float(), weight: float(), maxWidth: float(), lineWidth: float(), family: string(), text: string() });
    else if (code === 4) ops.push({ op: "image", flags: a, sampling: b, index: word(), alpha: float(), dest: [float(), float(), float(), float()], source: [float(), float(), float(), float()] });
    else if (code === 5) {
      const pixels = { op: "pixels", x: view.getInt32(at, true), y: view.getInt32(at + 4, true), width: view.getUint32(at + 8, true), height: view.getUint32(at + 12, true) } as Op & { width: number; height: number };
      at += 16;
      pixels.rgba = [...bytes.subarray(at, at + pixels.width * pixels.height * 4)];
      at += pixels.width * pixels.height * 4;
      ops.push(pixels);
    } else if (code === 6) ops.push({ op: "clear", quad: Array.from({ length: 8 }, float) });
    else if (code === 7) ops.push({ op: "transform", matrix: Array.from({ length: 6 }, float) });
    else if (code === 16) ops.push({ op: "clip", rule: a ? "evenodd" : "nonzero", path: path() });
    else if (code === 17) ops.push({ op: "unclip", count: word() });
    else if (code === 18) ops.push({ op: "textStyle", flags: a, caps: b, letterSpacing: float(), wordSpacing: float(), stretch: float() });
    else if (code === 19) ops.push({ op: "reveal", box: Array.from({ length: 4 }, float) });
    else if (code === 48) ops.push({ op: "composite", mode: a });
    else if (code === 32) ops.push({ op: "shadow", colour: colour(), blur: float(), x: float(), y: float() });
    else if (code === 33) {
      // Each function: its kind and numbers; a drop-shadow's colour last.
      const functions = Array.from({ length: word() }, () => { const kind = word(); return kind === 10 ? [kind, float(), float(), float(), colour()] : [kind, float()]; });
      ops.push({ op: "filter", functions });
    } else if (code === 34) ops.push({ op: "textPaint", paint: paint() });
    else throw new Error(`unknown op ${code}`);
  }
  return { width, height, clears: (flags & 1) === 1, ...(flags & 2 ? { opaque: true } : {}), ops };
}

const listOf = (canvas: NativeCanvasList | undefined) => decode((canvas!.list as NativeBytes).bytes);
/** The calls the context holds now, as native would draw them. */
const list = (ctx: CanvasRenderingContext2D) => listOf(ctx.payload());
const ops = (ctx: CanvasRenderingContext2D) => list(ctx).ops;

test("the recorder encodes canvas-space paths, user-space gradients and alpha", () => {
  const ctx = new CanvasRenderingContext2D(100, 50);
  ctx.translate(10, 5);
  ctx.fillStyle = "red";
  ctx.fillRect(0, 0, 20, 10);
  ctx.globalAlpha = 0.5;
  const g = ctx.createLinearGradient(0, 0, 10, 0);
  g.addColorStop(1, "#fff"); g.addColorStop(0, "#000");
  ctx.strokeStyle = g; ctx.lineWidth = 2; ctx.lineCap = "round"; ctx.setLineDash([4, 2]);
  ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(5, 5); ctx.stroke();
  expect(ops(ctx)).toEqual([
    { op: "fill", rule: "nonzero", paint: "#ff0000ff", path: "M10 5L30 5L30 15L10 15Z" },
    // The pen and the gradient are in user space: the transform goes with them.
    { op: "transform", matrix: [1, 0, 0, 1, 10, 5] },
    { op: "stroke", cap: 1, join: 0, paint: { kind: "linear", coords: [0, 0, 10, 0], alpha: 0.5, stops: [[0, "#000000ff"], [1, "#ffffffff"]] },
      width: 2, miter: 10, dashOffset: 0, dashes: [4, 2], path: "M10 5L15 10" },
  ]);
});

test("clearing the whole canvas starts the list over from a cleared bitmap; save/restore scopes state", () => {
  const ctx = new CanvasRenderingContext2D(40, 40);
  ctx.fillRect(0, 0, 10, 10);
  expect(list(ctx).clears).toBe(false);
  ctx.clearRect(0, 0, 40, 40);
  expect(list(ctx)).toEqual({ width: 40, height: 40, clears: true, ops: [] });
  ctx.save(); ctx.fillStyle = "blue"; ctx.scale(2, 2); ctx.restore();
  expect(ctx.fillStyle).toBe("#000000");
  expect(ctx.getTransform()).toEqual([1, 0, 0, 1, 0, 0]);
  // An invalid colour leaves the style as it was, as in HTML.
  ctx.fillStyle = "not a colour";
  expect(ctx.fillStyle).toBe("#000000");
});

test("an opaque fill over the whole canvas also starts over; a translucent one draws over", () => {
  const ctx = new CanvasRenderingContext2D(200, 100);
  ctx.fillRect(5, 5, 10, 10);
  ctx.fillStyle = "#101820";
  ctx.fillRect(0, 0, 200, 100);
  expect(list(ctx).clears).toBe(true);
  expect(ops(ctx).map(op => op.path)).toEqual(["M0 0L200 0L200 100L0 100Z"]);
  ctx.globalAlpha = 0.5;
  ctx.fillRect(0, 0, 200, 100);
  expect(ops(ctx)).toHaveLength(2);
});

test("a partial clear is an op on the bitmap, in canvas space", () => {
  const ctx = new CanvasRenderingContext2D(100, 100);
  ctx.fillStyle = "#0000ff";
  ctx.fillRect(0, 0, 50, 50);
  ctx.translate(50, 50);
  ctx.clearRect(-10, -10, 20, 20);
  ctx.fillRect(0, 0, 5, 5);
  expect(ops(ctx)).toEqual([
    { op: "fill", rule: "nonzero", paint: "#0000ffff", path: "M0 0L50 0L50 50L0 50Z" },
    { op: "clear", quad: [40, 40, 60, 40, 60, 60, 40, 60] },
    { op: "fill", rule: "nonzero", paint: "#0000ffff", path: "M50 50L55 50L55 55L50 55Z" },
  ]);
});

test("the clip is drawing state: drawings hold it, restore drops it, and the next list starts with it", () => {
  const ctx = new CanvasRenderingContext2D(100, 100);
  ctx.fillRect(0, 0, 10, 10);
  ctx.save();
  ctx.translate(10, 10);
  ctx.rect(0, 0, 50, 50); ctx.clip();
  ctx.beginPath(); ctx.rect(20, 20, 50, 50); ctx.clip("evenodd");
  // Clipped, neither covers the whole canvas: what was drawn before stays.
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillRect(0, 0, 100, 100);
  ctx.clearRect(0, 0, 100, 100);
  ctx.restore();
  ctx.fillRect(0, 0, 5, 5);
  const clips = [
    { op: "clip", rule: "nonzero", path: "M10 10L60 10L60 60L10 60Z" },
    { op: "clip", rule: "evenodd", path: "M30 30L80 30L80 80L30 80Z" },
  ];
  expect(list(ctx).clears).toBe(false);
  expect(ops(ctx)).toEqual([
    { op: "fill", rule: "nonzero", paint: "#000000ff", path: "M0 0L10 0L10 10L0 10Z" },
    ...clips,
    { op: "fill", rule: "nonzero", paint: "#000000ff", path: "M0 0L100 0L100 100L0 100Z" },
    { op: "clear", quad: [0, 0, 100, 0, 100, 100, 0, 100] },
    { op: "unclip", count: 2 },
    { op: "fill", rule: "nonzero", paint: "#000000ff", path: "M0 0L5 0L5 5L0 5Z" },
  ]);
  // A clip kept across frames: the next list sets it again before drawing.
  ctx.save(); ctx.beginPath(); ctx.rect(10, 10, 50, 50); ctx.clip();
  ctx.save(); ctx.beginPath(); ctx.rect(30, 30, 50, 50); ctx.clip("evenodd");
  ctx.takeChange();
  ctx.fillRect(0, 0, 1, 1);
  ctx.restore();
  ctx.fillRect(0, 0, 2, 2);
  expect(ops(ctx)).toEqual([
    ...clips,
    { op: "fill", rule: "nonzero", paint: "#000000ff", path: "M0 0L1 0L1 1L0 1Z" },
    { op: "unclip", count: 1 },
    { op: "fill", rule: "nonzero", paint: "#000000ff", path: "M0 0L2 0L2 2L0 2Z" },
  ]);
  expect(() => ctx.clip("inside" as never)).toThrow(TypeError);
});

test("Path2D draws SVG path data up to its first error, through the transform of the call that uses it", () => {
  const ctx = new CanvasRenderingContext2D(200, 200);
  const path = (data: string) => { ctx.fill(new Path2D(data)); return ops(ctx).at(-1)?.path; };
  expect(path("M 10,10 20 20 l 5-5 H 0 V 3 z m 1 1 L 2 2 x 9 9")).toBe("M10 10L20 20L25 15L0 15L0 3ZM11 11L2 2");
  // S and T reflect the last control point about the current point.
  expect(path("M0 0C10 0 20 10 20 20S30 40 40 40Q50 40 50 50T50 70")).toBe("M0 0C10 0 20 10 20 20C20 30 30 40 40 40Q50 40 50 50Q50 60 50 70");
  // A segment cut short is dropped; data that does not start with a moveto draws nothing.
  expect(path("M1 1L2 2L3")).toBe("M1 1L2 2");
  const count = ops(ctx).length;
  ctx.fill(new Path2D("L 10 10"));
  expect(ops(ctx)).toHaveLength(count);
  // An arc with the sweep flag set turns the positive-angle way: from (0, 0) to (20, 0) over y = -10.
  const arc = new Path2D("M0 0 A 10 10 0 0 1 20 0 Z");
  expect([ctx.isPointInPath(arc, 10, -9), ctx.isPointInPath(arc, 10, 1)]).toEqual([true, false]);
  ctx.translate(100, 50); ctx.scale(2, 2);
  expect(path("M0 0h10v10z")).toBe("M100 50L120 50L120 70Z");
});

test("Path2D addPath appends a copy through its matrix, and a new subpath starts at its last point", () => {
  const tile = new Path2D();
  tile.rect(0, 0, 10, 10);
  const all = new Path2D();
  all.addPath(tile, { a: 2, d: 2, e: 5, f: 5 });
  all.lineTo(100, 100);
  const copy = new Path2D(all);
  copy.lineTo(0, 100);
  const ctx = new CanvasRenderingContext2D(200, 200);
  ctx.stroke(all); ctx.stroke(copy);
  expect(ops(ctx).map(op => op.path)).toEqual(["M5 5L25 5L25 25L5 25ZM5 5L100 100", "M5 5L25 5L25 25L5 25ZM5 5L100 100L0 100"]);
  expect(() => all.addPath(tile, { a: 1, m11: 2 })).toThrow(TypeError);
});

test("roundRect takes up to four radii in border-radius order", () => {
  const ctx = new CanvasRenderingContext2D(100, 100);
  ctx.roundRect(0, 0, 40, 20, [0, 10]);
  ctx.fill();
  expect(ops(ctx)[0]!.path).toBe("M0 0L30 0C35.523 0 40 4.477 40 10L40 20L10 20C4.477 20 0 15.523 0 10L0 0Z");
  expect(() => ctx.roundRect(0, 0, 10, 10, [1, 2, 3, 4, 5])).toThrow(RangeError);
  expect(() => ctx.roundRect(0, 0, 10, 10, -1)).toThrow(RangeError);
});

test("isPointInPath tests the area the path encloses, in canvas space", () => {
  const ctx = new CanvasRenderingContext2D(200, 200);
  ctx.rect(20, 20, 80, 60); ctx.rect(40, 35, 40, 30);
  expect([ctx.isPointInPath(30, 30), ctx.isPointInPath(60, 50), ctx.isPointInPath(60, 50, "evenodd"), ctx.isPointInPath(10, 10)]).toEqual([true, true, false, false]);
  // On the edge counts in; the path stays where it was built when the transform moves.
  ctx.translate(500, 0);
  expect([ctx.isPointInPath(100, 50), ctx.isPointInPath(100.5, 50)]).toEqual([true, false]);
  // An open subpath is closed for its area: the triangle (0,100) (40,100) (0,140).
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.beginPath(); ctx.moveTo(0, 100); ctx.lineTo(40, 100); ctx.lineTo(0, 140);
  expect([ctx.isPointInPath(10, 110), ctx.isPointInPath(30, 130)]).toEqual([true, false]);
  // Curves: a circle of radius 10 at (150, 150), drawn under a scale of 2.
  ctx.scale(2, 2); ctx.beginPath(); ctx.arc(75, 75, 5, 0, Math.PI * 2);
  expect([ctx.isPointInPath(159.9, 150), ctx.isPointInPath(160.1, 150), ctx.isPointInPath(150, 140.2)]).toEqual([true, false, true]);
  const square = new Path2D(); square.rect(0, 0, 10, 10);
  expect([ctx.isPointInPath(square, 15, 15), ctx.isPointInPath(square, 25, 5)]).toEqual([true, false]);
  expect([ctx.isPointInPath(NaN, 0), ctx.isPointInPath(square, 1, Infinity)]).toEqual([false, false]);
  ctx.scale(0, 1);
  expect(ctx.isPointInPath(square, 0, 0)).toBe(false);
});

test("isPointInStroke follows the line width, caps, joins, miter limit and dashes, in user space", () => {
  const ctx = new CanvasRenderingContext2D(200, 200);
  ctx.moveTo(20, 105); ctx.lineTo(80, 105); ctx.lineTo(80, 90);
  ctx.lineWidth = 6;
  // Butt caps end at the ends; the miter fills the outer corner to (83, 108).
  expect([[50, 107], [50, 109], [18, 105], [82.5, 107.5], [84, 106], [80, 88]].map(([x, y]) => ctx.isPointInStroke(x!, y!))).toEqual([true, false, false, true, false, false]);
  ctx.lineCap = "square";
  expect([ctx.isPointInStroke(18, 105), ctx.isPointInStroke(80, 88), ctx.isPointInStroke(16, 105)]).toEqual([true, true, false]);
  ctx.lineJoin = "round";
  expect([ctx.isPointInStroke(82.5, 107.5), ctx.isPointInStroke(82, 107)]).toEqual([false, true]);
  ctx.lineJoin = "bevel";
  expect([ctx.isPointInStroke(82.4, 105.4), ctx.isPointInStroke(82.6, 107.4)]).toEqual([true, false]);
  // A right angle's miter is √2 half widths long: past a miter limit of 1.4 it bevels.
  ctx.lineJoin = "miter"; ctx.miterLimit = 1.4;
  expect(ctx.isPointInStroke(82.5, 107.5)).toBe(false);
  // Dashes: on 10, off 10, from 5 along.
  ctx.beginPath(); ctx.moveTo(0, 10); ctx.lineTo(100, 10); ctx.lineCap = "butt"; ctx.lineWidth = 4;
  ctx.setLineDash([10, 10]); ctx.lineDashOffset = 5;
  expect([2, 10, 20, 30, 40].map(x => ctx.isPointInStroke(x, 11))).toEqual([true, false, true, false, true]);
  ctx.setLineDash([]);
  // The pen is in user space: under a scale of 2 the line is twice as wide.
  ctx.scale(2, 2);
  expect([ctx.isPointInStroke(50, 13.5), ctx.isPointInStroke(50, 14.5)]).toEqual([true, false]);
  // A curve: a circle of radius 20 at (50, 50), 2 px wide.
  ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.lineWidth = 2;
  const ring = new Path2D(); ring.arc(50, 50, 20, 0, Math.PI * 2);
  expect([70, 70.9, 71.1, 50].map(x => ctx.isPointInStroke(ring, x, 50))).toEqual([true, true, false, false]);
  expect(ctx.isPointInStroke(ring, 50 + 20 * Math.cos(1), 50 + 20 * Math.sin(1))).toBe(true);
});

/** The current path a 2000 px line through (80, 60), 6 px wide with `dash`; `along(s)`: its point `s` px along. */
function longLine(dash: number[]) {
  const ctx = new CanvasRenderingContext2D(160, 120);
  ctx.lineWidth = 6; ctx.setLineDash(dash);
  ctx.moveTo(-720, -540); ctx.lineTo(880, 660);
  const along = (s: number): [number, number] => [-720 + 0.8 * s, -540 + 0.6 * s];
  return { ctx, along };
}

test("isPointInStroke gives up dashing past a million dashes at once, as Chromium does", () => {
  const started = performance.now();
  // 10⁷ dashes: a lone butt-capped line of them holds nothing, any other stroke is whole.
  const { ctx, along } = longLine([0.0001]);
  const hits = () => [[80, 60], along(1000.00005), along(-2)].map(([x, y]) => ctx.isPointInStroke(x!, y!));
  expect(hits()).toEqual([false, false, false]);
  ctx.lineCap = "round";
  expect(hits()).toEqual([true, true, true]);
  // Two lines of 6×10⁵ dashes each: too many together, so a point between dashes is in the stroke.
  ctx.lineCap = "butt"; ctx.setLineDash([0.001]);
  ctx.beginPath(); ctx.moveTo(-400, -300); ctx.lineTo(560, 420); ctx.moveTo(-400, 420); ctx.lineTo(560, -300);
  expect(ctx.isPointInStroke(-400 + 0.8 * 300.0015, -300 + 0.6 * 300.0015)).toBe(true);
  expect(performance.now() - started).toBeLessThan(100);
});

test("isPointInStroke cuts a million dashes without holding them", () => {
  const { ctx, along } = longLine([0.001]);
  const before = process.memoryUsage().rss;
  expect([along(1000.0005), along(1000.0015), [80, 70]].map(([x, y]) => ctx.isPointInStroke(x!, y!))).toEqual([true, false, false]);
  expect(process.memoryUsage().rss - before).toBeLessThan(100e6);
});

test("canvas compiles to one sized native canvas node whose list draws the whole bitmap", () => {
  const tree = compileTree(<Window><canvas id="c" width={200} height={100} onDraw={ctx => {
    ctx.fillRect(0, 0, 10, 10);
    ctx.font = "bold 20px Inter, sans-serif"; ctx.textAlign = "center"; ctx.textBaseline = "top"; ctx.fillStyle = "#123456";
    ctx.fillText("Hi", 100, 40);
  }} /></Window>);
  const node = tree.nodes.get("c")!;
  expect(node.kind).toBe("canvas");
  expect(node.children).toEqual([]);
  expect(node.style).toMatchObject({ width: 200, height: 100, overflow: "hidden" });
  const drawn = listOf(node.canvas);
  expect([drawn.width, drawn.height, drawn.clears]).toEqual([200, 100, true]);
  expect(drawn.ops[1]).toEqual({ op: "text", align: 4, baseline: 1, flags: 0, colour: "#123456ff", x: 100, y: 40, size: 20, weight: 700, maxWidth: 0, lineWidth: 1, family: "Inter, sans-serif", text: "Hi" });
  expect(listOf(compileTree(<Window><canvas id="d" /></Window>).nodes.get("d")!.canvas)).toEqual({ width: 300, height: 150, clears: true, ops: [] });
});

test("drawing the same again sends no patch; drawing something else patches the canvas alone", () => {
  let x = 0;
  const view = () => <Window><canvas id="c" width={50} height={50} onDraw={ctx => ctx.fillRect(x, 0, 10, 10)} /></Window>;
  const first = compileTree(view());
  expect(diffTrees(first, compileTree(view()))).toEqual([]);
  x = 5;
  const patched = diffTrees(first, compileTree(view()))!;
  expect(patched.map(node => node.id)).toEqual(["c"]);
  expect(listOf(patched[0]!.canvas).ops).toEqual([{ op: "fill", rule: "nonzero", paint: "#000000ff", path: "M5 0L15 0L15 10L5 10Z" }]);
});

test("drawImage names each source once and keeps its crop and alpha", () => {
  const ctx = new CanvasRenderingContext2D(100, 100);
  const pixels = { rgba: new Uint8Array(16).fill(255), width: 2, height: 2 };
  ctx.drawImage(pixels, 1, 2);
  ctx.globalAlpha = 0.5;
  ctx.drawImage(pixels, 0, 0, 1, 1, 10, 20, 30, 40);
  ctx.drawImage("https://example.com/a.png", 5, 6, 7, 8);
  const payload = ctx.payload();
  expect(payload.images).toHaveLength(2);
  expect(payload.images![1]).toEqual({ path: "https://example.com/a.png" });
  // RGBA pixels sample as pixels; an image file as Chromium draws a decoded one (sampling bit 2).
  expect(listOf(payload).ops).toEqual([
    { op: "image", flags: 0, sampling: 0, index: 0, alpha: 1, dest: [1, 2, 0, 0], source: [0, 0, 0, 0] },
    { op: "image", flags: 3, sampling: 0, index: 0, alpha: 0.5, dest: [10, 20, 30, 40], source: [0, 0, 1, 1] },
    { op: "image", flags: 2, sampling: 4, index: 1, alpha: 0.5, dest: [5, 6, 7, 8], source: [0, 0, 0, 0] },
  ]);
  // Only a mounted canvas has a bitmap to draw from.
  expect(() => ctx.drawImage(new CanvasRenderingContext2D(10, 10), 0, 0)).toThrow(/mounted canvas/);
});

test("putImageData replaces its dirty rect with the pixels, untransformed", () => {
  const ctx = new CanvasRenderingContext2D(10, 10);
  const image = ctx.createImageData(3, 2);
  expect([image.width, image.height, image.data.length]).toEqual([3, 2, 24]);
  expect(ctx.createImageData(image).data.length).toBe(24);
  image.data.set([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24]);
  ctx.putImageData(image, 1, 1);
  ctx.fillRect(0, 0, 10, 5);
  ctx.scale(2, 2);
  ctx.globalAlpha = 0.5;
  // Only the dirty rect (the second column), and nothing past the canvas's edge.
  ctx.putImageData(image, 8, 4, 1, 0, 5, 2);
  expect(ops(ctx)).toEqual([
    { op: "pixels", x: 1, y: 1, width: 3, height: 2, rgba: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24] },
    { op: "fill", rule: "nonzero", paint: "#000000ff", path: "M0 0L10 0L10 5L0 5Z" },
    { op: "pixels", x: 9, y: 4, width: 1, height: 2, rgba: [5, 6, 7, 8, 17, 18, 19, 20] },
  ]);
  expect(() => new ImageData(2, 2, new Uint8ClampedArray(3))).toThrow(RangeError);
  // An element's own drawing has no bitmap in JS to read.
  expect(() => ctx.getImageData(0, 0, 1, 1)).toThrow(/mounted canvas/);
  expect(() => ctx.getImageData(0, 0, 0, 1)).toThrow(RangeError);
});

test("globalCompositeOperation goes before the fills, strokes, texts and images it composites, as state save and restore scope", () => {
  const ctx = new CanvasRenderingContext2D(40, 40);
  ctx.fillRect(0, 0, 10, 10);
  ctx.save();
  ctx.globalCompositeOperation = "destination-out";
  ctx.globalCompositeOperation = "not a mode";
  expect(ctx.globalCompositeOperation).toBe("destination-out");
  // An opaque fill over the whole canvas hides nothing under destination-out: the list goes on.
  ctx.fillRect(0, 0, 40, 40);
  ctx.strokeRect(1, 1, 5, 5);
  // putImageData and clearRect replace pixels whatever the mode.
  ctx.putImageData(ctx.createImageData(1, 1), 0, 0);
  ctx.clearRect(0, 0, 1, 1);
  ctx.restore();
  expect(ctx.globalCompositeOperation).toBe("source-over");
  ctx.fillRect(0, 0, 2, 2);
  expect(list(ctx).clears).toBe(false);
  expect(ops(ctx).map(op => op.op === "composite" ? `composite ${op.mode}` : op.op)).toEqual(
    ["fill", "composite 6", "fill", "stroke", "pixels", "clear", "composite 0", "fill"]);
  ctx.globalCompositeOperation = "normal";
  expect(ctx.globalCompositeOperation).toBe("source-over");
});

/** The premultiplied RGBA of pixel (`x`, `y`) of pixels a list names (an OffscreenCanvas's as drawn, an ImageBitmap's). */
function heldPixel(image: unknown, x: number, y: number): number[] {
  const pixels = image as BitmapPixels;
  const at = (y * pixels.width + x) * 4;
  return [...pixels.engine.pixels(pixels.handle, pixels.width * pixels.height * 4).subarray(at, at + 4)];
}
/** RGBA rows as one [r, g, b, a] per pixel. */
const rgbaPixels = (data: ArrayLike<number>) => Array.from({ length: data.length / 4 }, (_, index) => Array.from({ length: 4 }, (_, channel) => data[index * 4 + channel]!));
/** The engine OffscreenCanvases draw on here: the native library, as no @tarve/headless runtime loaded. */
const engine = () => libraryCanvasEngine(canvasLibraryPath());
/** Each step's least time over `turns` runs, the steps taking turns: stalls do not reach it, nor does a cost only some runs have. */
function leastTimes(turns: number, ...steps: (() => void)[]): number[] {
  const times = steps.map(() => Infinity);
  for (let turn = 0; turn < turns; turn++) {
    steps.forEach((step, index) => {
      const started = performance.now();
      step();
      times[index] = Math.min(times[index]!, performance.now() - started);
    });
  }
  return times;
}

test.skipIf(!hasNative)("drawImage of an OffscreenCanvas takes its pixels as they are then: one image while it draws nothing more", () => {
  const sprite = new OffscreenCanvas(20, 10);
  const s = sprite.getContext("2d");
  expect(s.canvas).toBe(sprite);
  expect(sprite.getContext("webgl")).toBeNull();
  s.fillStyle = "#ff0000"; s.fillRect(0, 0, 5, 5);
  const ctx = new CanvasRenderingContext2D(40, 40);
  ctx.drawImage(sprite, 1, 2);
  ctx.drawImage(sprite, 3, 4);
  s.fillRect(5, 5, 5, 5);
  ctx.drawImage(sprite, 5, 6);
  const images = ctx.payload().images!;
  // Drawn unchanged, it is one image; drawn on since, another, and each holds its own pixels.
  expect(images).toHaveLength(2);
  expect(ops(ctx).map(op => op.index)).toEqual([0, 0, 1]);
  expect([heldPixel(images[0], 1, 1), heldPixel(images[0], 7, 7)]).toEqual([[255, 0, 0, 255], [0, 0, 0, 0]]);
  expect(heldPixel(images[1], 7, 7)).toEqual([255, 0, 0, 255]);
  // Its bitmap reads back, putImageData replaces its pixels, and a new size empties it and resets the state, as in HTML.
  s.fillStyle = "rgba(0, 0, 255, 0.5)"; s.fillRect(10, 0, 2, 2);
  const put = s.createImageData(1, 1); put.data.set([10, 20, 30, 255]); s.putImageData(put, 3, 3);
  expect(rgbaPixels(s.getImageData(10, 0, 1, 1).data)).toEqual([[0, 0, 255, 128]]);
  expect(rgbaPixels(s.getImageData(3, 3, 1, 1).data)).toEqual([[10, 20, 30, 255]]);
  sprite.height = 12;
  expect(s.fillStyle).toBe("#000000");
  expect(rgbaPixels(s.getImageData(0, 0, 20, 12).data).every(pixel => pixel.every(channel => channel === 0))).toBe(true);
});

test.skipIf(!hasNative)("transferToImageBitmap hands an OffscreenCanvas's pixels to an ImageBitmap and empties the canvas; close lets them go", () => {
  const sprite = new OffscreenCanvas(20, 10);
  const s = sprite.getContext("2d");
  s.fillStyle = "#00ff00";
  s.fillRect(0, 0, 5, 5);
  const before = engine().stats().images;
  const ctx = new CanvasRenderingContext2D(40, 40);
  ctx.drawImage(sprite, 0, 0);
  ctx.drawImage(sprite, 0, 0);
  expect(ctx.payload().images).toHaveLength(1);
  const bitmap = sprite.transferToImageBitmap();
  expect([bitmap.width, bitmap.height]).toEqual([20, 10]);
  ctx.drawImage(bitmap, 0, 0);
  expect(heldPixel(ctx.payload().images![1], 1, 1)).toEqual([0, 255, 0, 255]);
  // The canvas starts over transparent; its state stays.
  expect(rgbaPixels(s.getImageData(1, 1, 1, 1).data)).toEqual([[0, 0, 0, 0]]);
  expect(s.fillStyle).toBe("#00ff00");
  bitmap.close();
  expect([bitmap.width, bitmap.height]).toEqual([0, 0]);
  expect(() => ctx.drawImage(bitmap, 0, 0)).toThrow(/closed ImageBitmap/);
  // The drawing that took its pixels keeps them; dropped unsent, it lets them go.
  expect(heldPixel(ctx.payload().images![1], 1, 1)).toEqual([0, 255, 0, 255]);
  ctx.clearRect(0, 0, 40, 40);
  expect(engine().stats().images).toBe(before);
  sprite.width = 0;
  expect(() => ctx.drawImage(sprite, 0, 0)).toThrow(/empty canvas/);
  expect(() => new OffscreenCanvas(-1, 5)).toThrow(TypeError);
  expect(() => new OffscreenCanvas(5, 5).transferToImageBitmap()).toThrow(/no context/);
  // A render drawing it again unchanged is the same canvas: nothing to patch.
  const view = () => <Window><canvas id="c" width={50} height={50} onDraw={ctx => ctx.drawImage(bitmapSprite, 0, 0)} /></Window>;
  const bitmapSprite = new OffscreenCanvas(5, 5);
  bitmapSprite.getContext("2d").fillRect(0, 0, 2, 2);
  expect(diffTrees(compileTree(view()), compileTree(view()))).toEqual([]);
});

test.skipIf(!hasNative)("an OffscreenCanvas drawn on itself 1,000 times draws what it held before each call, holding one image at a time", () => {
  const colours = [[255, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 255]];
  // A shift register: each step draws the canvas 1 px right of itself, then its colour at x = 0.
  const register = () => {
    const canvas = new OffscreenCanvas(24, 1), context = canvas.getContext("2d");
    let steps = 0;
    const paint = () => { context.fillStyle = `rgb(${colours[steps % 3]!.slice(0, 3).join(", ")})`; context.fillRect(0, 0, 1, 1); };
    paint();
    return { context, get steps() { return steps; }, step: () => { steps++; context.drawImage(canvas, 1, 0); paint(); } };
  };
  const feedback = register(), fresh = register();
  const before = engine().stats();
  while (feedback.steps < 900) feedback.step();
  // A call's cost does not grow with the calls before it on its canvas: the last 100 against a new canvas's first 100.
  const [late, early] = leastTimes(100, feedback.step, fresh.step);
  // x = k holds the colour of k steps before the last: each drawing took the pixels as they
  // were before its call, and none drawn after it.
  expect(rgbaPixels(feedback.context.getImageData(0, 0, 24, 1).data)).toEqual(Array.from({ length: 24 }, (_, x) => colours[(feedback.steps - x) % 3]));
  fresh.context.getImageData(0, 0, 1, 1);
  const after = engine().stats();
  expect([after.bitmaps, after.images]).toEqual([before.bitmaps, before.images]);
  expect(late).toBeLessThan(early! * 3);
});

test.skipIf(!hasNative)("500 frames drawn onto a trail through transferToImageBitmap: each ImageBitmap holds its frame alone, and goes once closed", () => {
  const colour = (frame: number) => [frame & 255, (frame * 7) & 255, 255 - (frame & 255), 255];
  const film = () => {
    const frames = new OffscreenCanvas(64, 1), trail = new OffscreenCanvas(64, 1);
    const f = frames.getContext("2d"), t = trail.getContext("2d");
    let count = 0;
    const next = () => {
      f.fillStyle = `rgb(${colour(count).slice(0, 3).join(", ")})`;
      f.fillRect(count % 64, 0, 1, 1);
      const bitmap = frames.transferToImageBitmap();
      t.drawImage(bitmap, 0, 0);
      count++;
      return bitmap;
    };
    return { f, t, get count() { return count; }, next, frame: () => next().close() };
  };
  const shown = film(), fresh = film(), check = new OffscreenCanvas(64, 1), c = check.getContext("2d");
  const before = engine().stats();
  let kept: ImageBitmap | undefined;
  while (shown.count < 400) {
    if (shown.count === 250) kept = shown.next();
    else shown.frame();
  }
  // A frame's cost does not grow with the frames before it on its trail: the last 100 against a new trail's first 100.
  const [late, early] = leastTimes(100, shown.frame, fresh.frame);
  // x holds the last frame that drew there.
  expect(rgbaPixels(shown.t.getImageData(0, 0, 64, 1).data)).toEqual(Array.from({ length: 64 }, (_, x) => colour(499 - ((499 - x) % 64))));
  // A bitmap holds its frame's dot alone: the transfer left the canvas transparent.
  c.drawImage(kept!, 0, 0);
  expect(rgbaPixels(c.getImageData(0, 0, 64, 1).data).map((pixel, x) => pixel[3] ? x : -1).filter(x => x >= 0)).toEqual([250 % 64]);
  expect(rgbaPixels(shown.f.getImageData(0, 0, 64, 1).data).some(pixel => pixel[3] !== 0)).toBe(false);
  kept!.close();
  fresh.t.getImageData(0, 0, 1, 1);
  const after = engine().stats();
  expect([after.bitmaps, after.images]).toEqual([before.bitmaps, before.images]);
  expect(late).toBeLessThan(early! * 3);
});

test.skipIf(!hasNative)("convertToBlob writes an OffscreenCanvas's pixels as they are when called: as PNG, exactly as getImageData reads them", async () => {
  const canvas = new OffscreenCanvas(4, 3);
  const c = canvas.getContext("2d");
  c.fillStyle = "rgba(0, 128, 255, 0.5)"; c.fillRect(1, 1, 2, 1);
  c.fillStyle = "#ff0000"; c.fillRect(0, 0, 1, 1);
  const read = [...c.getImageData(0, 0, 4, 3).data];
  const png = canvas.convertToBlob();
  // Drawn on after the call, the file has what the canvas had then.
  c.clearRect(0, 0, 4, 3);
  const file = await png;
  expect(file.type).toBe("image/png");
  const decoded = decodePng(new Uint8Array(await file.arrayBuffer()));
  expect([decoded.width, decoded.height, [...decoded.rgba]]).toEqual([4, 3, read]);
  // JPEG and WebP as asked; a type Tarve cannot write is PNG, as HTML allows.
  const asked = [{ type: "image/jpeg", quality: 0.5 }, { type: "IMAGE/WEBP" }, { type: "image/avif" }];
  expect(await Promise.all(asked.map(async options => (await canvas.convertToBlob(options)).type))).toEqual(["image/jpeg", "image/webp", "image/png"]);
  canvas.width = 0;
  await expect(canvas.convertToBlob()).rejects.toMatchObject({ name: "IndexSizeError" });
});

test.skipIf(!hasNative)("createImageBitmap takes an ImageData, an OffscreenCanvas, an ImageBitmap, a Blob and an image file, cropped, scaled and flipped as asked", async () => {
  /** An ImageBitmap's pixels, drawn on a canvas of its size. */
  const pixelsOf = (bitmap: ImageBitmap) => {
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height), c = canvas.getContext("2d");
    c.drawImage(bitmap, 0, 0);
    return rgbaPixels(c.getImageData(0, 0, bitmap.width, bitmap.height).data);
  };
  const [R, G, B, W, _] = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255], [0, 0, 0, 0]];
  const data = new ImageData(2, 2, Uint8ClampedArray.from([R, G, B, W].flat()));
  expect(pixelsOf(await createImageBitmap(data))).toEqual([R, G, B, W]);
  // A rect reaching off the image is transparent there; a negative width reaches left.
  const crop = await createImageBitmap(data, 1, -1, -2, 2);
  expect([crop.width, crop.height, pixelsOf(crop)]).toEqual([2, 2, [_, _, _, R]]);
  // A size asked on one side keeps the rect's proportions; pixelated takes the nearest pixel.
  const scaled = await createImageBitmap(data, 0, 0, 2, 1, { resizeHeight: 2, resizeQuality: "pixelated" });
  expect([scaled.width, scaled.height, pixelsOf(scaled)]).toEqual([4, 2, [R, R, G, G, R, R, G, G]]);
  expect(pixelsOf(await createImageBitmap(data, { imageOrientation: "flipY" }))).toEqual([B, W, R, G]);
  // An OffscreenCanvas as it is when called, and an ImageBitmap of that.
  const canvas = new OffscreenCanvas(3, 1), c = canvas.getContext("2d");
  c.fillStyle = "#0000ff"; c.fillRect(1, 0, 1, 1);
  const fromCanvas = await createImageBitmap(canvas);
  c.fillStyle = "#ff0000"; c.fillRect(0, 0, 3, 1);
  expect(pixelsOf(fromCanvas)).toEqual([_, B, _]);
  expect(pixelsOf(await createImageBitmap(fromCanvas, 1, 0, 2, 1))).toEqual([B, _]);
  // An image file, as a Blob, a data: URL and a path.
  const blob = await canvas.convertToBlob();
  expect(pixelsOf(await createImageBitmap(blob))).toEqual([R, R, R]);
  const bytes = new Uint8Array(await blob.arrayBuffer());
  expect(pixelsOf(await createImageBitmap(`data:image/png;base64,${Buffer.from(bytes).toString("base64")}`))).toEqual([R, R, R]);
  const directory = mkdtempSync(join(tmpdir(), "canvas-files-"));
  try {
    writeFileSync(join(directory, "red.png"), bytes);
    expect(pixelsOf(await createImageBitmap({ src: join(directory, "red.png") }, 2, 0, 1, 1))).toEqual([R]);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
  // What HTML rejects, as it does.
  const closed = await createImageBitmap(data);
  closed.close();
  await expect(createImageBitmap(closed)).rejects.toMatchObject({ name: "InvalidStateError" });
  await expect(createImageBitmap(new OffscreenCanvas(0, 4))).rejects.toMatchObject({ name: "InvalidStateError" });
  await expect(createImageBitmap(new Blob([Uint8Array.from([1, 2, 3])]))).rejects.toMatchObject({ name: "InvalidStateError" });
  await expect(createImageBitmap(data, { resizeWidth: 0 })).rejects.toMatchObject({ name: "InvalidStateError" });
  await expect(createImageBitmap(data, { resizeWidth: 16385, resizeHeight: 1 })).rejects.toMatchObject({ name: "InvalidStateError" });
  await expect(createImageBitmap(data, 0, 0, 0, 1)).rejects.toBeInstanceOf(RangeError);
  await expect(createImageBitmap(data, { resizeQuality: "best" as never })).rejects.toBeInstanceOf(TypeError);
  await expect((createImageBitmap as (...args: unknown[]) => Promise<ImageBitmap>)(data, 0, 0)).rejects.toBeInstanceOf(TypeError);
  await expect(createImageBitmap(42 as never)).rejects.toBeInstanceOf(TypeError);
  // HTML's ImageOrientation has no "none" any more: a WebIDL enum rejects it.
  await expect(createImageBitmap(data, { imageOrientation: "none" as never })).rejects.toBeInstanceOf(TypeError);
});

test.skipIf(!hasNative)("createImageBitmap's rect of an image its EXIF turns is the rect drawImage shows of the turned image, and of an ImageBitmap of it", async () => {
  /** RGBA rows of `width`×`height` an ImageBitmap shows, drawn at its own size. */
  const pixelsOf = (bitmap: ImageBitmap) => {
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height), c = canvas.getContext("2d");
    c.drawImage(bitmap, 0, 0);
    return c.getImageData(0, 0, bitmap.width, bitmap.height).data;
  };
  // 32×16 stored, turned a quarter clockwise (6) and counterclockwise (8): 16×32 shown.
  for (const orientation of [6, 8]) {
    const file = resolve(import.meta.dir, `../../../tests/fixtures/exif-orientation-${orientation}.jpg`);
    const shown = new OffscreenCanvas(16, 32), c = shown.getContext("2d");
    c.drawImage(file, 0, 0);
    const whole = await createImageBitmap(file);
    expect([whole.width, whole.height]).toEqual([16, 32]);
    expect(pixelsOf(whole)).toEqual(c.getImageData(0, 0, 16, 32).data);
    const blob = new Blob([await Bun.file(file).arrayBuffer()], { type: "image/jpeg" });
    // An offset rect, one reaching off two sides, and one a negative width reaches left with.
    for (const [sx, sy, sw, sh] of [[2, 10, 8, 10], [-4, 26, 12, 10], [14, 0, -6, 9]] as const) {
      // getImageData reads transparent black off the canvas, as the crop puts it off the image.
      const expected = c.getImageData(Math.min(sx, sx + sw), Math.min(sy, sy + sh), Math.abs(sw), Math.abs(sh)).data;
      const what = `${orientation}: ${[sx, sy, sw, sh]}`;
      expect(pixelsOf(await createImageBitmap(file, sx, sy, sw, sh)), what).toEqual(expected);
      expect(pixelsOf(await createImageBitmap(blob, sx, sy, sw, sh)), `${what} of a Blob`).toEqual(expected);
      expect(pixelsOf(await createImageBitmap(whole, sx, sy, sw, sh)), `${what} of its ImageBitmap`).toEqual(expected);
    }
    whole.close();
  }
});

/** A 1×1 PNG of `colour`. */
async function pngOf(colour: string): Promise<Uint8Array<ArrayBuffer>> {
  const canvas = new OffscreenCanvas(1, 1), c = canvas.getContext("2d");
  c.fillStyle = colour; c.fillRect(0, 0, 1, 1);
  return new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
}

test.skipIf(!hasNative)("a remote image an OffscreenCanvas draws loads as on a <canvas>: the calls from the one naming it wait for it, then draw in order", async () => {
  const [R, G, B, _] = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]];
  const url = "https://tarve.test/offscreen-blue.png", png = await pngOf("#0000ff");
  const fetched: string[] = [];
  let respond!: (response: Response) => void;
  const originalFetch = globalThis.fetch;
  globalThis.fetch = ((input: RequestInfo | URL) => {
    fetched.push(String(input));
    return new Promise<Response>(resolve => { respond = resolve; });
  }) as typeof fetch;
  try {
    const canvas = new OffscreenCanvas(2, 1), c = canvas.getContext("2d");
    c.fillStyle = "#ff0000"; c.fillRect(0, 0, 2, 1);
    c.drawImage(url, 1, 0);
    // Read while it loads: the bitmap without the calls waiting, the later ones too.
    expect(rgbaPixels(c.getImageData(0, 0, 2, 1).data)).toEqual([_, _]);
    c.fillStyle = "#00ff00"; c.fillRect(0, 0, 1, 1);
    expect(rgbaPixels(c.getImageData(0, 0, 2, 1).data)).toEqual([_, _]);
    expect(fetched).toEqual([url]);
    respond(new Response(png, { headers: { "content-type": "image/png" } }));
    await c.loaded();
    expect(rgbaPixels(c.getImageData(0, 0, 2, 1).data)).toEqual([G, B]);
    // Loaded once, it draws at once from loadImageSource's cache, on any OffscreenCanvas.
    const other = new OffscreenCanvas(1, 1).getContext("2d");
    other.drawImage({ src: url }, 0, 0);
    expect(rgbaPixels(other.getImageData(0, 0, 1, 1).data)).toEqual([B]);
    // A list that clears the bitmap leaves nothing of the lists waiting before it.
    const later = "https://tarve.test/offscreen-later.png";
    c.drawImage(later, 0, 0);
    c.getImageData(0, 0, 1, 1);
    c.clearRect(0, 0, 2, 1);
    c.fillStyle = "#ff0000"; c.fillRect(1, 0, 1, 1);
    respond(new Response(await pngOf("#00ff00")));
    await c.loaded();
    expect(rgbaPixels(c.getImageData(0, 0, 2, 1).data)).toEqual([_, R]);
    expect(fetched).toEqual([url, later]);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test.skipIf(!hasNative)("a remote image that fails to load, or with no fetch to load it, is one not decoded: it draws nothing and says to draw createImageBitmap(blob)", async () => {
  const R = [255, 0, 0, 255], _ = [0, 0, 0, 0];
  const missing = "https://tarve.test/offscreen-missing.png", unfetched = "https://tarve.test/offscreen-unfetched.png";
  let fetches = 0;
  const originalFetch = globalThis.fetch, originalWarn = console.warn, warnings: string[] = [];
  globalThis.fetch = (async () => (fetches++, new Response("gone", { status: 404 }))) as unknown as typeof fetch;
  console.warn = (message: unknown) => { warnings.push(String(message)); };
  try {
    const c = new OffscreenCanvas(2, 1).getContext("2d");
    c.fillStyle = "#ff0000"; c.fillRect(0, 0, 1, 1);
    c.drawImage(missing, 1, 0);
    await c.loaded();
    expect(rgbaPixels(c.getImageData(0, 0, 2, 1).data)).toEqual([R, _]);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain(missing);
    expect(warnings[0]).toContain("HTTP 404");
    expect(warnings[0]).toContain("createImageBitmap(blob)");
    // Failed, it draws nothing at once, as a <canvas>'s does: no wait, no fetch again.
    c.clearRect(0, 0, 2, 1);
    c.drawImage(missing, 0, 0);
    c.fillRect(1, 0, 1, 1);
    expect(rgbaPixels(c.getImageData(0, 0, 2, 1).data)).toEqual([_, R]);
    expect([fetches, warnings.length]).toEqual([1, 1]);
    // A runtime with no fetch: nothing here loads it.
    (globalThis as { fetch?: typeof fetch }).fetch = undefined;
    c.drawImage(unfetched, 0, 0);
    expect(rgbaPixels(c.getImageData(0, 0, 2, 1).data)).toEqual([_, R]);
    expect(warnings[1]).toContain(unfetched);
    expect(warnings[1]).toContain("no fetch");
    expect(warnings[1]).toContain("createImageBitmap(blob)");
  } finally {
    globalThis.fetch = originalFetch;
    console.warn = originalWarn;
  }
});

test("each take holds the calls since the last; a clearing list like the last one taken is not sent again", () => {
  const ctx = new CanvasRenderingContext2D(40, 40);
  expect(ctx.takeChange()).toBeUndefined();
  ctx.fillRect(0, 0, 5, 5);
  expect(listOf(ctx.takeChange()).ops.map(op => op.path)).toEqual(["M0 0L5 0L5 5L0 5Z"]);
  expect(ctx.takeChange()).toBeUndefined();
  // The same calls again draw again on the bitmap (a translucent dot builds up): they go.
  ctx.fillRect(0, 0, 5, 5);
  expect(listOf(ctx.takeChange()).clears).toBe(false);
  // A frame that clears and draws what the last one did leaves the same pixels: it does not go.
  const frame = (x: number) => { ctx.clearRect(0, 0, 40, 40); ctx.scale(2, 2); ctx.fillRect(x, 0, 5, 5); ctx.setTransform(1, 0, 0, 1, 0, 0); };
  frame(1);
  expect(listOf(ctx.takeChange())).toEqual({ width: 40, height: 40, clears: true, ops: [
    { op: "fill", rule: "nonzero", paint: "#000000ff", path: "M2 0L12 0L12 10L2 10Z" },
  ] });
  frame(1);
  expect(ctx.takeChange()).toBeUndefined();
  frame(2);
  expect(listOf(ctx.takeChange()).ops).toHaveLength(1);
  // Native drew another list meanwhile (the element's own): the same frame goes again.
  ctx.forgetTaken();
  frame(2);
  expect(ctx.takeChange()).toBeDefined();
});

test("text with an infinite or NaN maxWidth draws nothing, as in HTML", () => {
  const ctx = new CanvasRenderingContext2D(100, 50);
  ctx.fillText("a", 0, 10, Infinity);
  ctx.strokeText("a", 0, 10, NaN);
  expect(ops(ctx)).toEqual([]);
});

test.skipIf(!hasNative)("measureText reports native advance and ink, from the alignment point and baseline", () => {
  const ctx = new CanvasRenderingContext2D(100, 100);
  ctx.font = "10px sans-serif";
  const small = ctx.measureText("Hello");
  ctx.font = "20px sans-serif";
  const large = ctx.measureText("Hello");
  expect(large.width).toBeGreaterThan(0);
  expect(large.width / small.width).toBeCloseTo(2, 1);
  expect(large.actualBoundingBoxAscent).toBeGreaterThan(0);
  expect(large.actualBoundingBoxAscent).toBeLessThanOrEqual(large.fontBoundingBoxAscent + 0.5);
  expect(ctx.measureText("").width).toBe(0);
  // Moving the alignment point and the baseline moves the box, not its size.
  ctx.textAlign = "center"; ctx.textBaseline = "top";
  const moved = ctx.measureText("Hello");
  expect(moved.width).toBe(large.width);
  expect(moved.actualBoundingBoxLeft + moved.actualBoundingBoxRight).toBeCloseTo(large.actualBoundingBoxLeft + large.actualBoundingBoxRight, 3);
  expect(moved.actualBoundingBoxLeft).toBeCloseTo(large.actualBoundingBoxLeft + large.width / 2, 3);
  // `top` is the em box's top, and the em box is the font's size.
  expect(moved.emHeightAscent).toBeCloseTo(0, 3);
  expect(moved.emHeightAscent + moved.emHeightDescent).toBeCloseTo(20, 3);
  expect(moved.fontBoundingBoxAscent + moved.fontBoundingBoxDescent).toBeCloseTo(large.fontBoundingBoxAscent + large.fontBoundingBoxDescent, 3);
  expect(moved.actualBoundingBoxAscent + moved.actualBoundingBoxDescent).toBeCloseTo(large.actualBoundingBoxAscent + large.actualBoundingBoxDescent, 3);
});

test("the text state takes what Chromium takes, and the font sets its caps and width", () => {
  const ctx = new CanvasRenderingContext2D(10, 10);
  const set = (key: "letterSpacing" | "direction" | "fontKerning" | "fontStretch" | "fontVariantCaps" | "textRendering", values: string[]) =>
    values.map(value => { (ctx as unknown as Record<string, string>)[key] = value; return ctx[key]; });
  expect(set("letterSpacing", ["2px", " 3px ", "1.5EM", "0", "-0px", "1e-7px", "123456789px", "10%", "1constructor", "1Q"]))
    .toEqual(["2px", "2px", "1.5em", "1.5em", "0px", "1.00000e-7px", "1.23457e+8px", "1.23457e+8px", "1.23457e+8px", "1q"]);
  expect(set("direction", ["rtl", "toString", "RTL"])).toEqual(["rtl", "rtl", "rtl"]);
  expect(set("fontStretch", ["condensed", "constructor"])).toEqual(["condensed", "condensed"]);
  ctx.fontKerning = "none"; ctx.fontVariantCaps = "unicase";
  ctx.font = "italic small-caps condensed bold 16px serif";
  expect([ctx.fontVariantCaps, ctx.fontStretch, ctx.fontKerning, ctx.letterSpacing]).toEqual(["small-caps", "condensed", "none", "1q"]);
  ctx.font = "bold bold 16px serif";
  expect(ctx.font).toBe("italic small-caps condensed bold 16px serif");
  ctx.save(); ctx.textRendering = "optimizeSpeed"; ctx.restore();
  expect(ctx.textRendering as string).toBe("auto");
});

test("texts carry the text state they shape with, spacing in the font as it draws them", () => {
  const ctx = new CanvasRenderingContext2D(100, 50);
  ctx.font = "10px sans-serif";
  ctx.fillText("plain", 0, 10);
  ctx.direction = "rtl"; ctx.fontKerning = "none"; ctx.textRendering = "optimizeSpeed"; ctx.fontVariantCaps = "all-small-caps";
  ctx.letterSpacing = "0.5em"; ctx.wordSpacing = "1in"; ctx.fontStretch = "expanded";
  ctx.fillText("styled", 0, 20);
  // A font sets the caps and the width again, and an em is the new font's.
  ctx.font = "20px sans-serif";
  ctx.fillText("larger", 0, 30);
  ctx.fillText("same", 0, 40);
  const styles = ops(ctx).filter(op => op.op === "textStyle");
  expect(styles).toEqual([
    { op: "textStyle", flags: 7, caps: 2, letterSpacing: 5, wordSpacing: 96, stretch: 1.25 },
    { op: "textStyle", flags: 7, caps: 0, letterSpacing: 10, wordSpacing: 96, stretch: 1 },
  ]);
  expect(ops(ctx).map(op => op.op)).toEqual(["text", "textStyle", "text", "textStyle", "text", "text"]);
});

test.skipIf(!hasNative)("measureText measures with the text state, start and end following the direction", () => {
  const ctx = new CanvasRenderingContext2D(100, 100);
  ctx.font = "20px sans-serif";
  const plain = ctx.measureText("Hi there");
  ctx.letterSpacing = "5px";
  // Each of the 8 characters is followed by the spacing.
  expect(ctx.measureText("Hi there").width).toBeCloseTo(plain.width + 40, 3);
  ctx.letterSpacing = "0px"; ctx.direction = "rtl";
  const start = ctx.measureText("Hi there");
  expect(start.actualBoundingBoxLeft).toBeCloseTo(plain.actualBoundingBoxLeft + plain.width, 3);
  ctx.textAlign = "end";
  expect(ctx.measureText("Hi there").actualBoundingBoxLeft).toBeCloseTo(plain.actualBoundingBoxLeft, 3);
});

test.skipIf(!hasNative)("getContext settings make the context: an opaque one's lists say so and start opaque", () => {
  const ctx = new CanvasRenderingContext2D(10, 10);
  expect(ctx.getContextAttributes()).toEqual({ alpha: true, colorSpace: "srgb", colorType: "unorm8", desynchronized: false, willReadFrequently: false });
  expect(ctx.isContextLost()).toBe(false);
  const opaque = new OffscreenCanvas(10, 10).getContext("2d", { alpha: 0 as unknown as boolean, desynchronized: true, willReadFrequently: "yes" as unknown as boolean, colorSpace: "display-p3" });
  expect(opaque.getContextAttributes()).toEqual({ alpha: false, colorSpace: "srgb", colorType: "unorm8", desynchronized: true, willReadFrequently: true });
  expect(() => new CanvasRenderingContext2D(1, 1, { colorSpace: "rec2020" as "srgb" })).toThrow(TypeError);
  const held = list(opaque);
  expect([held.opaque, held.clears]).toEqual([true, true]);
  opaque.fillRect(0, 0, 1, 1);
  expect(list(opaque).opaque).toBe(true);
});

test("reset clears the bitmap and starts the state, saved states and path over", () => {
  const ctx = new CanvasRenderingContext2D(10, 10);
  ctx.fillStyle = "red"; ctx.translate(2, 2); ctx.letterSpacing = "3px"; ctx.save();
  ctx.rect(0, 0, 5, 5); ctx.clip(); ctx.fillRect(0, 0, 5, 5); ctx.beginPath(); ctx.rect(0, 0, 9, 9);
  ctx.reset();
  ctx.restore();
  expect([ctx.fillStyle, ctx.letterSpacing, ctx.getTransform(), ctx.isPointInPath(1, 1)]).toEqual(["#000000", "0px", [1, 0, 0, 1, 0, 0], false]);
  const after = list(ctx);
  expect([after.clears, after.ops]).toEqual([true, []]);
});

test("drawFocusIfNeeded draws nothing, a Tarve canvas having no fallback content, and checks its arguments", () => {
  const ctx = new CanvasRenderingContext2D(10, 10);
  ctx.rect(1, 1, 5, 5);
  ctx.drawFocusIfNeeded({});
  ctx.drawFocusIfNeeded(new Path2D("M0 0h4v4z"), {});
  expect(ops(ctx)).toEqual([]);
  expect(ctx.isPointInPath(2, 2)).toBe(true);
  for (const args of [[], [null], [new Path2D()], [{}, {}]]) {
    expect(() => (ctx.drawFocusIfNeeded as (...args: unknown[]) => void)(...args)).toThrow(TypeError);
  }
});

test.skipIf(!hasNative)("scrollPathIntoView asks native to show the path's box in bitmap pixels, curves at their extremes", () => {
  const ctx = new CanvasRenderingContext2D(100, 100);
  ctx.scale(2, 2);
  ctx.moveTo(10, 10); ctx.quadraticCurveTo(20, 30, 30, 10);
  ctx.scrollPathIntoView();
  ctx.scrollPathIntoView(new Path2D("M5 5h5v5h-5z"));
  ctx.beginPath(); ctx.scrollPathIntoView();
  const boxes = ops(ctx).map(op => op.op === "reveal" ? op.box as number[] : op.op);
  expect(boxes).toHaveLength(2);
  // The curve flattened within a hundredth of a pixel reaches y 40 at its turn.
  (boxes[0] as number[]).forEach((value, index) => expect(value).toBeCloseTo([20, 20, 60, 40][index]!, 1));
  expect(boxes[1]).toEqual([10, 10, 20, 20]);
  const offscreen = new OffscreenCanvas(10, 10).getContext("2d");
  offscreen.rect(0, 0, 5, 5); offscreen.scrollPathIntoView();
  expect(list(offscreen).ops).toEqual([]);
});

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  /** What `canvasRead` answers with. */
  pixels: Uint8Array | string = new Uint8Array(0);
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  requestSync(command: NativeCommand & { requestId: string }): NativeEvent | undefined {
    this.commands.push(command);
    if (command.type !== "canvasRead") return undefined;
    return typeof this.pixels === "string" ? { type: "canvasPixels", requestId: command.requestId, error: this.pixels } : { type: "canvasPixels", requestId: command.requestId, rgba: this.pixels };
  }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
}

describe("app.canvas(id)", () => {
  const sent = (bridge: FakeBridge, type: string) => bridge.commands.filter(command => command.type === type);
  const tick = () => new Promise(resolve => setTimeout(resolve, 0));

  test("drawing is sent once per frame as one list, without a render", async () => {
    const bridge = new FakeBridge();
    let renders = 0;
    const app = createApp(() => { renders++; return <Window><canvas id="c" width={80} height={60} /></Window>; }, { bridge });
    await app.ready;
    const rendered = renders, before = bridge.commands.length;
    const ctx = app.canvas("c").getContext("2d");
    expect(app.canvas("c").getContext("2d")).toBe(ctx);
    expect(app.canvas("c").id).toBe("c");
    expect([ctx.width, ctx.height]).toEqual([80, 60]);
    ctx.fillStyle = "#ff0000";
    ctx.fillRect(0, 0, 10, 10);
    ctx.fillRect(20, 0, 10, 10);
    // Nothing goes until the frame: a frame is asked for.
    expect(sent(bridge, "canvas")).toEqual([]);
    expect(sent(bridge, "frameCallbacks").at(-1)).toEqual({ type: "frameCallbacks", enabled: true });
    bridge.emit({ type: "frame", frames: 1 });
    const commits = sent(bridge, "canvas") as Extract<NativeCommand, { type: "canvas" }>[];
    expect(commits).toHaveLength(1);
    expect(commits[0]!.id).toBe("c");
    expect(listOf(commits[0]!.canvas).ops.map(op => op.op)).toEqual(["fill", "fill"]);
    // An idle canvas keeps no frames coming.
    expect(sent(bridge, "frameCallbacks").at(-1)).toEqual({ type: "frameCallbacks", enabled: false });
    expect(renders).toBe(rendered);
    expect(bridge.commands.slice(before).every(command => command.type === "canvas" || command.type === "frameCallbacks")).toBe(true);
    app.close();
  });

  test("drawing in a frame callback is sent in that frame; a cleared frame drawn the same again is not sent", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><canvas id="c" width={40} height={40} /></Window>, { bridge });
    await app.ready;
    const ctx = app.canvas("c").getContext("2d");
    let x = 0;
    const draw = () => { ctx.clearRect(0, 0, 40, 40); ctx.fillRect(x, 0, 5, 5); };
    app.requestAnimationFrame(draw);
    bridge.emit({ type: "frame", frames: 1 });
    expect(sent(bridge, "canvas")).toHaveLength(1);
    app.requestAnimationFrame(draw);
    bridge.emit({ type: "frame", frames: 2 });
    expect(sent(bridge, "canvas")).toHaveLength(1);
    x = 10;
    app.requestAnimationFrame(draw);
    bridge.emit({ type: "frame", frames: 3 });
    const commits = sent(bridge, "canvas") as Extract<NativeCommand, { type: "canvas" }>[];
    expect(commits).toHaveLength(2);
    expect(listOf(commits[1]!.canvas)).toEqual({ width: 40, height: 40, clears: true, ops: [{ op: "fill", rule: "nonzero", paint: "#000000ff", path: "M10 0L15 0L15 5L10 5Z" }] });
    expect(() => app.canvas("missing").getContext("2d")).toThrow(/no <canvas>/);
    app.close();
  });

  test("what is drawn before a frame and in its callbacks goes as one list after them", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><canvas id="c" width={40} height={40} /></Window>, { bridge });
    await app.ready;
    const ctx = app.canvas("c").getContext("2d");
    ctx.fillRect(0, 0, 5, 5);
    app.requestAnimationFrame(() => ctx.fillRect(10, 0, 5, 5));
    bridge.emit({ type: "frame", frames: 1 });
    const commits = sent(bridge, "canvas") as Extract<NativeCommand, { type: "canvas" }>[];
    expect(commits).toHaveLength(1);
    expect(listOf(commits[0]!.canvas).ops.map(op => op.op)).toEqual(["fill", "fill"]);
    app.close();
  });

  test("a context the app holds draws at the canvas's new size", async () => {
    const bridge = new FakeBridge();
    let width = 40;
    const app = createApp(() => <Window><canvas id="c" width={width} height={30} /></Window>, { bridge });
    await app.ready;
    const ctx = app.canvas("c").getContext("2d");
    ctx.fillStyle = "#ff0000";
    ctx.fillRect(0, 0, 5, 5);
    bridge.emit({ type: "frame", frames: 1 });
    width = 80; app.update(); await tick();
    expect([ctx.width, ctx.height]).toEqual([80, 30]);
    // As in HTML, the resized bitmap starts empty (the element's list of the new size clears it)
    // and the state starts over.
    expect(ctx.fillStyle).toBe("#000000");
    ctx.fillRect(60, 0, 5, 5);
    bridge.emit({ type: "frame", frames: 2 });
    const commits = sent(bridge, "canvas") as Extract<NativeCommand, { type: "canvas" }>[];
    expect(commits).toHaveLength(2);
    expect(listOf(commits[1]!.canvas)).toEqual({ width: 80, height: 30, clears: false, ops: [{ op: "fill", rule: "nonzero", paint: "#000000ff", path: "M60 0L65 0L65 5L60 5Z" }] });
    expect(app.canvas("c").getContext("2d")).toBe(ctx);
    app.close();
  });

  test("a drawing sent before goes again once a render put the canvas's own list back", async () => {
    const bridge = new FakeBridge();
    let shown = true, mark = 0;
    const app = createApp(() => <Window>{shown ? <canvas id="c" width={40} height={40} onDraw={ctx => { if (mark) ctx.fillRect(0, 0, mark, mark); }} /> : null}</Window>, { bridge });
    await app.ready;
    const draw = () => { const ctx = app.canvas("c").getContext("2d"); ctx.clearRect(0, 0, 40, 40); ctx.fillRect(10, 10, 5, 5); };
    draw();
    bridge.emit({ type: "frame", frames: 1 });
    expect(sent(bridge, "canvas")).toHaveLength(1);
    // Mounted again, the canvas shows its element's empty list.
    shown = false; app.update(); await tick();
    shown = true; app.update(); await tick();
    draw();
    bridge.emit({ type: "frame", frames: 2 });
    expect(sent(bridge, "canvas")).toHaveLength(2);
    // A new onDraw drawing replaces the context's.
    mark = 3; app.update(); await tick();
    draw();
    bridge.emit({ type: "frame", frames: 3 });
    expect(sent(bridge, "canvas")).toHaveLength(3);
    app.close();
  });

  test("getImageData sends the calls so far, then reads the bitmap back synchronously", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><canvas id="c" width={40} height={40} /></Window>, { bridge });
    await app.ready;
    const ctx = app.canvas("c").getContext("2d");
    ctx.fillRect(0, 0, 5, 5);
    bridge.pixels = Uint8Array.from([1, 2, 3, 4, 5, 6, 7, 8]);
    const data = ctx.getImageData(3, 4, -2, 1);
    expect([data.width, data.height, [...data.data]]).toEqual([2, 1, [1, 2, 3, 4, 5, 6, 7, 8]]);
    const order = bridge.commands.filter(command => command.type === "canvas" || command.type === "canvasRead");
    expect(order.map(command => command.type)).toEqual(["canvas", "canvasRead"]);
    // A negative width reaches left of the point, as in HTML.
    expect(order[1]).toMatchObject({ id: "c", x: 1, y: 4, width: 2, height: 1 });
    // Sent already: the frame sends nothing more.
    bridge.emit({ type: "frame", frames: 1 });
    expect(sent(bridge, "canvas")).toHaveLength(1);
    bridge.pixels = "No <canvas> with id 'c'";
    expect(() => ctx.getImageData(0, 0, 1, 1)).toThrow(/No <canvas>/);
    app.close();
  });

  test("drawImage of a canvas sends the source's calls, then its own up to that call", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><canvas id="a" width={40} height={40} /><canvas id="b" width={40} height={40} /></Window>, { bridge });
    await app.ready;
    const a = app.canvas("a").getContext("2d"), b = app.canvas("b").getContext("2d");
    a.fillRect(0, 0, 5, 5);
    b.fillRect(10, 10, 5, 5);
    b.drawImage(app.canvas("a"), 20, 20);
    b.drawImage(a, 0, 20);
    a.fillRect(30, 30, 5, 5);
    const commits = sent(bridge, "canvas") as Extract<NativeCommand, { type: "canvas" }>[];
    expect(commits.map(commit => [commit.id, listOf(commit.canvas).ops.map(op => op.op)])).toEqual([
      ["a", ["fill"]], ["b", ["fill", "image"]], ["b", ["image"]],
    ]);
    expect(commits[1]!.canvas.images).toEqual([{ canvas: "a" }]);
    bridge.emit({ type: "frame", frames: 1 });
    expect(sent(bridge, "canvas").map(command => (command as { id: string }).id)).toEqual(["a", "b", "b", "a"]);
    app.close();
  });

  test("ctx.canvas is the canvas the context draws, so drawImage(ctx.canvas) draws it on itself", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><canvas id="c" width={40} height={40} /></Window>, { bridge });
    await app.ready;
    const ctx = app.canvas("c").getContext("2d");
    const canvas = ctx.canvas;
    expect(canvas && "id" in canvas ? canvas.id : undefined).toBe("c");
    expect(canvas?.getContext("2d")).toBe(ctx);
    ctx.fillRect(0, 0, 5, 5);
    ctx.drawImage(canvas!, 10, 0);
    const commits = sent(bridge, "canvas") as Extract<NativeCommand, { type: "canvas" }>[];
    expect(commits.map(commit => listOf(commit.canvas).ops.map(op => op.op))).toEqual([["fill"], ["image"]]);
    expect(commits[1]!.canvas.images).toEqual([{ canvas: "c" }]);
    app.close();
  });

  test("createPattern of a mounted canvas holds its pixels as they are then, as in HTML", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><canvas id="a" width={2} height={1} /><canvas id="b" width={40} height={40} /></Window>, { bridge });
    await app.ready;
    const a = app.canvas("a").getContext("2d"), b = app.canvas("b").getContext("2d");
    a.fillRect(0, 0, 1, 1);
    bridge.pixels = Uint8Array.from([0, 0, 0, 255, 0, 0, 0, 0]);
    const pattern = b.createPattern(app.canvas("a"), "repeat")!;
    a.clearRect(0, 0, 2, 1);
    b.fillStyle = pattern;
    b.fillRect(0, 0, 40, 40);
    bridge.emit({ type: "frame", frames: 1 });
    // a's drawing goes before it is read; b's list holds what was read, not the canvas.
    const order = bridge.commands.filter(command => command.type === "canvas" || command.type === "canvasRead");
    expect(order.slice(0, 2).map(command => [command.type, (command as { id: string }).id])).toEqual([["canvas", "a"], ["canvasRead", "a"]]);
    const drawn = (sent(bridge, "canvas") as Extract<NativeCommand, { type: "canvas" }>[]).find(command => command.id === "b")!;
    expect(drawn.canvas.images).toMatchObject([{ image: { kind: "rgba", width: 2, height: 1 } }]);
    app.close();
  });

  test.skipIf(!hasNative)("toDataURL and toBlob write the pixels getImageData reads, its calls drawn first; createImageBitmap takes them too", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><canvas id="c" width={3} height={2} /><canvas id="z" width={0} height={2} /></Window>, { bridge });
    await app.ready;
    const canvas = app.canvas("c"), ctx = canvas.getContext("2d");
    const rgba = Uint8Array.from([255, 0, 0, 255, 10, 200, 30, 77, 0, 0, 0, 0, 255, 255, 255, 1, 0, 255, 0, 255, 0, 0, 0, 128]);
    bridge.pixels = rgba;
    ctx.fillRect(0, 0, 1, 1);
    const url = canvas.toDataURL();
    expect(bridge.commands.filter(command => command.type === "canvas" || command.type === "canvasRead").map(command => command.type)).toEqual(["canvas", "canvasRead"]);
    expect(url.slice(0, 22)).toBe("data:image/png;base64,");
    const png = decodePng(Buffer.from(url.slice(22), "base64"));
    expect([png.width, png.height, [...png.rgba]]).toEqual([3, 2, [...rgba]]);
    expect((ctx.canvas as CanvasController).toDataURL()).toBe(url);
    // JPEG and WebP as asked, at the quality asked (0.92 out of 0–1); any other type is PNG.
    const typeOf = (file: string) => file.slice(5, file.indexOf(";"));
    expect([canvas.toDataURL("image/gif"), canvas.toDataURL("IMAGE/JPEG", 0.5), canvas.toDataURL("image/webp")].map(typeOf)).toEqual(["image/png", "image/jpeg", "image/webp"]);
    expect(canvas.toDataURL("image/jpeg", 0.1)).not.toBe(canvas.toDataURL("image/jpeg", 1));
    expect(canvas.toDataURL("image/jpeg", 7)).toBe(canvas.toDataURL("image/jpeg", 0.92));
    expect(app.canvas("z").toDataURL()).toBe("data:,");
    // toBlob hands the file over in a later task; for a bitmap of no pixels, null.
    const blobs: (Blob | null)[] = [];
    canvas.toBlob(blob => blobs.push(blob));
    app.canvas("z").toBlob(blob => blobs.push(blob));
    expect(blobs).toEqual([]);
    await tick();
    expect(blobs[0]!.type).toBe("image/png");
    expect(new Uint8Array(await blobs[0]!.arrayBuffer())).toEqual(new Uint8Array(Buffer.from(url.slice(22), "base64")));
    expect(blobs[1]).toBeNull();
    // A translucent pixel of it reaches a canvas as putImageData puts it there.
    const bitmap = await createImageBitmap(canvas, 1, 0, 1, 1);
    const check = new OffscreenCanvas(2, 1), c = check.getContext("2d");
    c.drawImage(bitmap, 0, 0);
    c.putImageData(new ImageData(1, 1, Uint8ClampedArray.from([10, 200, 30, 77])), 1, 0);
    const [drawn, put] = rgbaPixels(c.getImageData(0, 0, 2, 1).data);
    expect(drawn).toEqual(put!);
    app.close();
  });
});

test("canvas font shorthand", () => {
  expect(parseCanvasFont("italic 600 14px/1.2 'Fira Code', monospace")).toEqual({ fontStyle: "italic", fontWeight: 600, fontSize: 14, fontFamily: "Fira Code" });
  expect(parseCanvasFont("12px sans-serif")).toEqual({ fontSize: 12, fontFamily: "sans-serif" });
});

test("shadows and filters go in the list as state: once per change, none while they show nothing", () => {
  const ctx = new CanvasRenderingContext2D(100, 50);
  // A colour alone casts nothing: the shadow is neither blurred nor offset.
  ctx.shadowColor = "red";
  ctx.fillRect(0, 0, 10, 10);
  ctx.shadowBlur = 4; ctx.shadowOffsetX = 2;
  ctx.fillRect(0, 0, 10, 10);
  ctx.strokeRect(20, 0, 10, 10);
  ctx.save();
  ctx.shadowColor = "rgba(0, 0, 0, 0)";
  ctx.fillRect(40, 0, 10, 10);
  ctx.restore();
  const filter = "blur(2px) drop-shadow(#0000ff80 1px 2px 4px) hue-rotate(0.5turn) opacity(50%) url(#f)";
  ctx.filter = filter;
  ctx.fillText("a", 60, 10);
  // Values that are not a filter, a blur or an offset are ignored, as in HTML.
  ctx.filter = "blur(-1px)"; ctx.filter = "sepia(1) nonsense"; ctx.shadowBlur = -1; ctx.shadowOffsetY = Number.NaN;
  expect([ctx.filter, ctx.shadowBlur, ctx.shadowOffsetY]).toEqual([filter, 4, 0]);
  ctx.filter = "none";
  ctx.drawImage("x.png", 80, 0);
  const red = { op: "shadow", colour: "#ff0000ff", blur: 4, x: 2, y: 0 };
  expect(ops(ctx).map(op => op.op === "shadow" || op.op === "filter" ? op : op.op)).toEqual([
    "fill", red, "fill", "stroke",
    { op: "shadow", colour: "#00000000", blur: 0, x: 0, y: 0 }, "fill",
    // A drop-shadow's blur is σ itself, not a radius as a shadow's is. url() filters nothing.
    red, { op: "filter", functions: [[1, 2], [10, 1, 2, 4, "#0000ff80"], [5, 180], [7, 0.5]] }, "text",
    { op: "filter", functions: [] }, "image",
  ]);
});

test("a filter keeps an opaque fill over the whole canvas from starting the list over; a shadow does not", () => {
  const ctx = new CanvasRenderingContext2D(50, 50);
  ctx.fillRect(5, 5, 10, 10);
  ctx.shadowColor = "black"; ctx.shadowBlur = 5;
  ctx.fillRect(0, 0, 50, 50);
  expect(list(ctx).clears).toBe(true);
  ctx.filter = "opacity(50%)";
  ctx.fillRect(0, 0, 50, 50);
  expect(ops(ctx).map(op => op.op)).toEqual(["shadow", "fill", "filter", "fill"]);
});

test("createPattern paints its image in user space through its matrix, naming the image once per list", () => {
  const ctx = new CanvasRenderingContext2D(100, 50);
  const tiles = ctx.createPattern("tile.png", "repeat-x")!;
  tiles.setTransform({ a: 2, d: 2, e: 5 });
  // Each entry by either of its names, the same if both; a matrix that is not finite is ignored.
  expect(() => tiles.setTransform({ a: 1, m11: 2 })).toThrow(TypeError);
  tiles.setTransform({ m11: Number.POSITIVE_INFINITY });
  ctx.translate(10, 0);
  ctx.fillStyle = tiles;
  expect(ctx.fillStyle).toBe(tiles);
  ctx.fillRect(0, 0, 10, 10);
  ctx.strokeStyle = ctx.createPattern("tile.png", null)!;
  ctx.strokeRect(0, 0, 5, 5);
  ctx.fillText("a", 0, 20);
  const across = { kind: "pattern", index: 0, repeat: 1, matrix: [2, 0, 0, 2, 5, 0], alpha: 1 };
  expect(ops(ctx)).toMatchObject([
    { op: "transform", matrix: [1, 0, 0, 1, 10, 0] },
    { op: "fill", paint: across, path: "M10 0L20 0L20 10L10 10Z" },
    { op: "stroke", paint: { kind: "pattern", index: 0, repeat: 3, matrix: [1, 0, 0, 1, 0, 0], alpha: 1 } },
    // Text paints its glyphs with the pattern.
    { op: "textPaint", paint: across },
    { op: "text", text: "a" },
  ]);
  expect(ctx.payload().images).toHaveLength(1);
  let error: unknown;
  try { ctx.createPattern("tile.png", "repeat-z"); } catch (thrown) { error = thrown; }
  expect((error as DOMException).name).toBe("SyntaxError");
});

test("imageSmoothingEnabled and imageSmoothingQuality are drawing state that images and patterns sample by", () => {
  const ctx = new CanvasRenderingContext2D(100, 50);
  const smoothing = () => `${ctx.imageSmoothingEnabled} ${ctx.imageSmoothingQuality}`;
  expect(smoothing()).toBe("true low");
  const pixels = { rgba: new Uint8Array(16).fill(255), width: 2, height: 2 };
  ctx.fillStyle = ctx.createPattern("tile.png", "repeat")!;
  ctx.drawImage("tile.png", 0, 0);
  ctx.save();
  ctx.imageSmoothingQuality = "high";
  // A value that is not a quality is ignored, as in HTML.
  ctx.imageSmoothingQuality = "best" as never;
  ctx.drawImage("tile.png", 0, 0);
  ctx.drawImage(pixels, 0, 0);
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage("tile.png", 0, 0);
  ctx.fillRect(0, 0, 10, 10);
  expect(smoothing()).toBe("false high");
  ctx.restore();
  expect(smoothing()).toBe("true low");
  ctx.imageSmoothingQuality = "medium";
  ctx.fillRect(0, 0, 10, 10);
  // The quality (0 low, 1 medium, 2 high, 3 unsmoothed), plus 4 for an image decoded from a file.
  expect(ops(ctx).map(op => op.op === "image" ? op.sampling : (op.paint as { sampling: number }).sampling)).toEqual([4, 6, 2, 7, 7, 5]);
  ctx.resize(100, 50);
  expect(smoothing()).toBe("true low");
});

test("createConicGradient sweeps its stops from a start angle around its centre, in user space", () => {
  const ctx = new CanvasRenderingContext2D(100, 50);
  const conic = ctx.createConicGradient(Math.PI / 2, 30, 20);
  conic.addColorStop(0, "red"); conic.addColorStop(1, "blue");
  ctx.translate(5, 0);
  ctx.fillStyle = conic;
  ctx.fillRect(0, 0, 10, 10);
  expect(ops(ctx)).toEqual([
    { op: "transform", matrix: [1, 0, 0, 1, 5, 0] },
    { op: "fill", rule: "nonzero", paint: { kind: "conic", coords: [1.571, 30, 20], alpha: 1, stops: [[0, "#ff0000ff"], [1, "#0000ffff"]] }, path: "M5 0L15 0L15 10L5 10Z" },
  ]);
  expect(() => ctx.createConicGradient(Number.NaN, 0, 0)).toThrow(TypeError);
});

describe("a canvas shows its bitmap pixel for pixel on each renderer, as getImageData reads it", () => {
  const root = resolve(import.meta.dirname, "../../..");
  // One native app per process: each renderer draws in a child of its own (hidden window).
  const entry = (core: string, renderer: string) => `import { join } from "node:path";
import { createTestRenderer, readPngRgba, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
// The bitmap is the box times the device pixel ratio: one bitmap pixel a device pixel.
let scale = 1;
const renderer = await createTestRenderer(() => jsx(Window, { width: 240, height: 160, style: { background: "#ffffff", padding: 8 },
  children: jsx("canvas", { id: "c", width: Math.round(200 * scale), height: Math.round(120 * scale), style: { width: 200, height: 120 } }) }),
  { headless: true, renderer: ${JSON.stringify(renderer)} });
const app = renderer.app;
await renderer.waitForIdle();
scale = (await renderer.inspect()).scale;
app.update();
await renderer.waitForIdle();
const ctx = app.canvas("c").getContext("2d");
const [W, H] = [ctx.width, ctx.height];
ctx.scale(scale, scale);
// Translucent gradients on fractional pixels, round strokes and text.
ctx.fillStyle = "#1e3a8a";
ctx.fillRect(0, 0, 120, 120);
for (let i = 0; i < 24; i++) {
  const gradient = ctx.createLinearGradient(i * 3.1, 0, 150 + i, 120);
  gradient.addColorStop(0, "rgba(" + (i * 53) % 256 + ", " + (i * 97) % 256 + ", 200, 0.35)");
  gradient.addColorStop(1, "rgba(255, 220, 0, 0.15)");
  ctx.fillStyle = gradient;
  ctx.fillRect(3.3 + i * 7.1, 2.6 + (i % 7) * 13.1, 23.4, 17.8);
}
ctx.strokeStyle = "rgba(220, 40, 90, 0.8)"; ctx.lineWidth = 3.5; ctx.lineJoin = "round"; ctx.lineCap = "round";
ctx.beginPath(); ctx.moveTo(10.5, 100); ctx.lineTo(60.2, 30.7); ctx.lineTo(110.9, 90.1); ctx.lineTo(190, 20); ctx.stroke();
ctx.font = "15px sans-serif";
ctx.fillStyle = "rgba(255, 255, 255, 0.85)";
ctx.fillText("Tarve gjpq", 6.5, 26.4);
ctx.clearRect(150, 80, 30, 30);
// getImageData sends the calls and reads the bitmap back.
const data = ctx.getImageData(0, 0, W, H);
await renderer.waitForIdle();
const path = join(process.cwd(), "shot.png");
await app.capture(path);
const shot = await readPngRgba(path);
const snapshot = await renderer.inspect();
const box = snapshot.nodes.find(node => node.id === "c")!;
const [left, top] = [Math.round(box.x * scale), Math.round(box.y * scale)];
let worst = 0, differing = 0, opaque = 0, clear = 0;
for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
  const from = (y * W + x) * 4, at = ((top + y) * shot.width + left + x) * 4;
  const alpha = data.data[from + 3]!;
  if (alpha === 255) opaque++;
  if (alpha === 0) clear++;
  for (let k = 0; k < 3; k++) {
    // The bitmap's straight-alpha pixel over the white window.
    const expected = (data.data[from + k]! * alpha + 255 * (255 - alpha)) / 255;
    const delta = Math.abs(shot.rgba[at + k]! - expected);
    worst = Math.max(worst, delta);
    if (delta > 2) differing++;
  }
}
console.log("RESULT " + JSON.stringify({ renderer: (snapshot as unknown as { renderer: string }).renderer, worst, differing, opaque, clear, size: [W, H] }));
renderer.close();
await app.closed;
process.exit(0);
`;
  // A GPU window starts on the CPU renderer until its device exists, unless TARVE_CPU_FIRST=0.
  // Forced Vello needs a real GPU adapter: TARVE_SMOKE_FORCED_WGPU=0 leaves it out, as the smokes do.
  const forcedWgpu = process.env.TARVE_SMOKE_FORCED_WGPU !== "0";
  const renderers = process.platform === "win32"
    ? [{ name: "CPU", renderer: "cpu", env: {}, backend: /^Cpu$/ }, { name: "D3D11", renderer: "gpu", env: { TARVE_CPU_FIRST: "0" }, backend: /^D3d11$/ },
      ...(forcedWgpu ? [{ name: "Vello", renderer: "gpu", env: { WGPU_BACKEND: "dx12" }, backend: /^Gpu\(/ }] : [])]
    : [{ name: "CPU", renderer: "cpu", env: {}, backend: /^Cpu$/ }, { name: "Vello", renderer: "gpu", env: {}, backend: /^Gpu\(/ }];
  for (const { name, renderer, env, backend } of renderers) {
    test.skipIf(!hasNative)(name, async () => {
      const work = join(root, "work");
      mkdirSync(work, { recursive: true });
      const directory = mkdtempSync(join(work, "canvas-bitmap-"));
      try {
        const file = join(directory, "bitmap.ts");
        writeFileSync(file, entry(import.meta.dirname.replaceAll("\\", "/"), renderer));
        const childEnv: Record<string, string> = { ...(env as Record<string, string>) };
        for (const [key, value] of Object.entries(process.env)) {
          if (value !== undefined && key !== "WGPU_BACKEND" && key !== "TARVE_RENDERER" && !(key in childEnv)) childEnv[key] = value;
        }
        const child = Bun.spawn(appCommand(file), { cwd: directory, env: childEnv, stdout: "pipe", stderr: "pipe" });
        const timer = setTimeout(() => child.kill(), 60_000);
        const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
        clearTimeout(timer);
        const line = output.split("\n").find(text => text.startsWith("RESULT "));
        expect(line, errors).toBeDefined();
        const result = JSON.parse(line!.slice(7)) as { renderer: string; worst: number; differing: number; opaque: number; clear: number };
        expect(result.renderer).toMatch(backend);
        // What was drawn reads back: the opaque fill, and the cleared rect.
        expect(result.opaque).toBeGreaterThan(1000);
        expect(result.clear).toBeGreaterThan(500);
        // Shown one bitmap pixel a device pixel: the window holds the bitmap but for rounding.
        expect(result.worst, `${result.differing} channels differ by more than 2`).toBeLessThanOrEqual(2);
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    }, 90_000);
  }
});
describe("a fillRect edge inside a device pixel covers the pixel by its area, on each renderer", () => {
  const root = resolve(import.meta.dirname, "../../..");
  const entry = (core: string, renderer: string) => `import { join } from "node:path";
import { createTestRenderer, readPngRgba, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
const renderer = await createTestRenderer(() => jsx(Window, { width: 120, height: 100, style: { background: "#ffffff", padding: 8 },
  children: jsx("canvas", { id: "c", width: 80, height: 80 }) }), { headless: true, renderer: ${JSON.stringify(renderer)} });
const app = renderer.app;
await renderer.waitForIdle();
const { scale } = await renderer.inspect();
const ctx = app.canvas("c").getContext("2d");
// 1.25 device pixels a unit whatever the display's scale.
ctx.setTransform(1.25 / scale, 0, 0, 1.25 / scale, 0, 0);
// Rows meeting edge to edge, the last one's bottom edge at device y 48.75...
ctx.fillStyle = "#ff0000";
for (let y = 0; y < 39; y++) ctx.fillRect(0, y, 60, 1);
// ...and rows 0.625 device px tall from device y 60, the blue ones first.
for (const row of [1, 3, 5, 7, 9, 11, 13, 15, 0, 2, 4, 6, 8, 10, 12, 14]) {
  ctx.fillStyle = row % 2 ? "#0000ff" : "#ff0000";
  ctx.fillRect(0, 48 + row * 0.5, 60, 0.5);
}
const canvas = ctx.takeChange();
if (canvas) app.debug({ type: "canvas", id: "c", canvas } as never);
await renderer.waitForIdle();
const path = join(process.cwd(), "edges.png");
await app.capture(path);
const image = await readPngRgba(path);
const snapshot = await renderer.inspect();
const box = snapshot.nodes.find(node => node.id === "c")!;
const pixel = (y: number) => {
  const at = ((Math.round(box.y * scale) + y) * image.width + Math.round(box.x * scale) + 30) * 4;
  return [0, 1, 2].map(k => image.rgba[at + k]!);
};
console.log("RESULT " + JSON.stringify({ renderer: (snapshot as unknown as { renderer: string }).renderer,
  edge: pixel(48), thin: Array.from({ length: 10 }, (_, y) => pixel(60 + y)) }));
renderer.close();
await app.closed;
process.exit(0);
`;
  // Each rect blended over what is there by the share of the device pixel's area it covers.
  const thin = Array.from({ length: 10 }, (_, y) => {
    let colour = [255, 255, 255];
    for (const row of [1, 3, 5, 7, 9, 11, 13, 15, 0, 2, 4, 6, 8, 10, 12, 14]) {
      const cover = Math.max(0, Math.min(y + 1, (row + 1) * 0.625) - Math.max(y, row * 0.625));
      const paint = row % 2 ? [0, 0, 255] : [255, 0, 0];
      colour = colour.map((value, k) => value * (1 - cover) + paint[k]! * cover);
    }
    return colour;
  });
  const renderers = process.platform === "win32"
    ? [{ name: "CPU", renderer: "cpu", env: {}, backend: /^Cpu$/ }, { name: "D3D11", renderer: "gpu", env: { TARVE_CPU_FIRST: "0" }, backend: /^D3d11$/ }]
    : [{ name: "CPU", renderer: "cpu", env: {}, backend: /^Cpu$/ }];
  for (const { name, renderer, env, backend } of renderers) {
    test.skipIf(!hasNative)(name, async () => {
      const work = join(root, "work");
      mkdirSync(work, { recursive: true });
      const directory = mkdtempSync(join(work, "canvas-edges-"));
      try {
        const file = join(directory, "edges.ts");
        writeFileSync(file, entry(import.meta.dirname.replaceAll("\\", "/"), renderer));
        const childEnv: Record<string, string> = { ...(env as Record<string, string>) };
        for (const [key, value] of Object.entries(process.env)) {
          if (value !== undefined && key !== "WGPU_BACKEND" && key !== "TARVE_RENDERER" && !(key in childEnv)) childEnv[key] = value;
        }
        const child = Bun.spawn(appCommand(file), { cwd: directory, env: childEnv, stdout: "pipe", stderr: "pipe" });
        const timer = setTimeout(() => child.kill(), 60_000);
        const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
        clearTimeout(timer);
        const line = output.split("\n").find(text => text.startsWith("RESULT "));
        expect(line, errors).toBeDefined();
        const result = JSON.parse(line!.slice(7)) as { renderer: string; edge: number[]; thin: number[][] };
        expect(result.renderer).toMatch(backend);
        // Within what canvas-parity lets an antialiased edge pixel differ by.
        const delta = (actual: number[], expected: number[]) => Math.max(...actual.map((value, k) => Math.abs(value - expected[k]!)));
        expect(delta(result.edge, [255, 63.75, 63.75]), `edge row ${result.edge}`).toBeLessThanOrEqual(48);
        for (const [y, colour] of result.thin.entries()) {
          expect(delta(colour, thin[y]!), `thin row ${y}: ${colour}`).toBeLessThanOrEqual(48);
        }
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    }, 90_000);
  }
});
