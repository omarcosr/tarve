// Canvas 2D parity with Chromium. Each drawing runs once on a real <canvas> in
// Chromium (recorded to tests/fixtures/canvas-parity.json) and once through
// Tarve's <canvas> in a hidden window; pixels must agree within anti-aliasing
// noise, and what a drawing returns (getImageData bytes, hit tests) must be equal.
//   bun scripts/canvas-parity.ts serve   # open http://localhost:4798 in Chromium to record:
//                                        #   chrome --headless=new --disable-gpu --disable-accelerated-2d-canvas http://localhost:4798
//                                        # adds drawings not recorded yet, `serve --all` re-records all
// Record with the 2D canvas on the CPU, as above: Skia's analytic anti-aliasing. A GPU canvas
// draws complex paths with MSAA, whose edge coverage comes in quarters or eighths.
//   bun scripts/canvas-parity.ts check
// Pending drawings: a drawing marked `pending: "<api>"` needs an API Tarve does not implement
// yet. `check` still runs it and prints `todo` (fails) or `ok?` (matches Chromium already), but it
// fails nothing. CANVAS_ENFORCE=<api>[,<api>…] (or `all`) checks those drawings as required, as
// they are once the mark is dropped: drop it when the API lands.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import type { CanvasRenderingContext2D as Ctx } from "../packages/core/src/canvas";

const fixture = join(import.meta.dirname, "..", "tests", "fixtures", "canvas-parity.json");
const W = 160, H = 120;
const imageFile = join(import.meta.dirname, "..", "examples", "assets", "studio.png");
const interFile = join(import.meta.dirname, "..", "packages", "headless", "fonts", "InterVariable.ttf");
/** The image drawings use: a loaded <img> in Chromium, a path in Tarve. */
declare const IMG: string & HTMLImageElement;
(globalThis as Record<string, unknown>).IMG = imageFile;
/** A 211×157 image of single-pixel stripes, checks and rings, for how images drawn smaller sample. */
const detailFile = join(import.meta.dirname, "..", "tests", "fixtures", "canvas-detail.png");
declare const DETAIL: string & HTMLImageElement;
(globalThis as Record<string, unknown>).DETAIL = detailFile;
/** A 32×16 JPEG of red and green over blue and yellow with each EXIF orientation, 1 to 8. */
const rotatedFile = (orientation: number | string) => join(import.meta.dirname, "..", "tests", "fixtures", `exif-orientation-${orientation}.jpg`);
declare const ROTATED: (string & HTMLImageElement)[];
(globalThis as Record<string, unknown>).ROTATED = [1, 2, 3, 4, 5, 6, 7, 8].map(rotatedFile);
/** Upright text uses hinted glyph bitmaps whose edge pixels differ from Chromium's;
 * those drawings allow more edge pixels but must put the ink at the same place. */
const tolerance: Record<string, number> = { "text alignment and baselines": 0.04 };
/** Hinted upright glyphs snap their baseline to a device pixel. The fixture was
 * recorded at 1x; at a fractional scale (125%) the snap lands up to one device
 * pixel elsewhere, so those drawings allow that much more drift. */
const snapsBaseline = new Set(["text alignment and baselines"]);

/** The HTML canvas context the frames drawings are written against: Chromium's, and Tarve's as it grows. */
type Html = globalThis.CanvasRenderingContext2D;
/** Chromium gets a frame's source alone, so it reads no closure: `param` is how a frame is told more. */
type Frame = (ctx: Html, param: unknown) => unknown;
interface Drawing {
  /**
   * Drawn in turn on one canvas through `app.canvas(id)`, each committed as its own frame;
   * `{ width, height }` between them resizes the canvas, as setting canvas.width/height does.
   * What the frames return (getImageData bytes, hit tests) must equal what Chromium's return.
   */
  frames: (Frame | { width: number; height: number })[];
  /** The API this needs that Tarve does not implement yet (see the header): its result fails nothing. */
  pending?: string;
  /** The share of pixels that may differ (default 0.005). */
  tolerance?: number;
  /** The channel delta past which a pixel differs (default 48). */
  maxDelta?: number;
  /** How far each number the frames return may be from Chromium's (default 0: equal). */
  valueDelta?: number;
  param?: unknown;
  /** The settings the canvas's context is made with: `getContext("2d", settings)`. */
  settings?: CanvasRenderingContext2DSettings;
}

export const drawings: Record<string, ((ctx: Ctx) => void) | Drawing> = {
  "fill and stroke rects": ctx => {
    ctx.fillStyle = "#3b82f6"; ctx.fillRect(10, 10, 60, 40);
    ctx.strokeStyle = "#ef4444"; ctx.lineWidth = 4; ctx.strokeRect(90, 20, 50, 70);
  },
  "path with lines and curves": ctx => {
    ctx.beginPath(); ctx.moveTo(10, 100); ctx.lineTo(50, 20); ctx.quadraticCurveTo(80, 0, 110, 40);
    ctx.bezierCurveTo(130, 70, 150, 90, 120, 110); ctx.closePath();
    ctx.fillStyle = "rgba(34, 197, 94, 0.8)"; ctx.fill();
    ctx.lineWidth = 3; ctx.lineJoin = "round"; ctx.strokeStyle = "#111827"; ctx.stroke();
  },
  "arcs and circles": ctx => {
    ctx.beginPath(); ctx.arc(40, 60, 30, 0, Math.PI * 2); ctx.fillStyle = "#f97316"; ctx.fill();
    ctx.beginPath(); ctx.arc(115, 60, 30, Math.PI * 0.25, Math.PI * 1.5); ctx.lineWidth = 6; ctx.strokeStyle = "#6366f1"; ctx.stroke();
  },
  "transforms": ctx => {
    ctx.translate(80, 60); ctx.rotate(Math.PI / 6); ctx.scale(1.5, 1);
    ctx.fillStyle = "#14b8a6"; ctx.fillRect(-30, -20, 60, 40);
    ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.fillStyle = "#000000"; ctx.fillRect(4, 4, 10, 10);
  },
  "save restore and alpha": ctx => {
    ctx.save(); ctx.globalAlpha = 0.5; ctx.fillStyle = "#ef4444"; ctx.fillRect(20, 20, 80, 60); ctx.restore();
    ctx.fillStyle = "#3b82f6"; ctx.fillRect(60, 40, 80, 60);
  },
  "linear and radial gradients": ctx => {
    const linear = ctx.createLinearGradient(0, 0, 160, 0);
    linear.addColorStop(0, "#ef4444"); linear.addColorStop(1, "#3b82f6");
    ctx.fillStyle = linear; ctx.fillRect(0, 0, 160, 50);
    const radial = ctx.createRadialGradient(80, 90, 0, 80, 90, 30);
    radial.addColorStop(0, "#ffffff"); radial.addColorStop(1, "#22c55e");
    ctx.fillStyle = radial; ctx.fillRect(50, 60, 60, 60);
  },
  "round rect, dashes and caps": ctx => {
    ctx.beginPath(); ctx.roundRect(10, 10, 80, 50, 12); ctx.fillStyle = "#a855f7"; ctx.fill();
    ctx.beginPath(); ctx.setLineDash([8, 4]); ctx.lineWidth = 4; ctx.lineCap = "butt"; ctx.moveTo(10, 90); ctx.lineTo(150, 90); ctx.strokeStyle = "#111827"; ctx.stroke();
    ctx.setLineDash([]); ctx.lineCap = "round"; ctx.lineWidth = 10; ctx.beginPath(); ctx.moveTo(110, 20); ctx.lineTo(140, 50); ctx.stroke();
  },
  "even-odd fill": ctx => {
    ctx.beginPath(); ctx.rect(20, 20, 120, 80); ctx.rect(50, 40, 60, 40); ctx.fillStyle = "#0ea5e9"; ctx.fill("evenodd");
  },
  "arcTo corners": ctx => {
    ctx.beginPath(); ctx.moveTo(20, 20); ctx.arcTo(140, 20, 140, 100, 30); ctx.arcTo(140, 100, 20, 100, 15); ctx.lineTo(20, 100);
    ctx.lineWidth = 5; ctx.strokeStyle = "#dc2626"; ctx.stroke();
  },
  "partial clearRect cuts earlier drawing": ctx => {
    ctx.fillStyle = "#2563eb"; ctx.fillRect(10, 10, 140, 100);
    ctx.fillStyle = "#f97316"; ctx.beginPath(); ctx.arc(80, 60, 40, 0, Math.PI * 2); ctx.fill();
    ctx.clearRect(40, 30, 50, 40);
    ctx.translate(120, 90); ctx.rotate(Math.PI / 4); ctx.clearRect(-10, -10, 20, 20);
    ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.fillStyle = "#16a34a"; ctx.fillRect(60, 50, 20, 20);
  },
  "drawImage scaled and cropped": ctx => {
    ctx.drawImage(IMG, 10, 10, 60, 40);
    ctx.drawImage(IMG, 0, 0, 40, 40, 80, 10, 70, 70);
    ctx.fillStyle = "#dc2626"; ctx.fillRect(20, 60, 30, 30);
    ctx.globalAlpha = 0.5; ctx.drawImage(IMG, 30, 70, 60, 40);
  },
  "rotated and scaled text": ctx => {
    ctx.font = "600 22px 'Inter Variable'"; ctx.fillStyle = "#111827";
    ctx.translate(30, 90); ctx.rotate(-Math.PI / 8); ctx.fillText("Tarve", 0, 0);
    ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.scale(1.5, 1); ctx.font = "16px 'Inter Variable'"; ctx.fillStyle = "#b91c1c"; ctx.fillText("wide", 50, 30);
  },
  "text alignment and baselines": ctx => {
    ctx.font = "18px 'Inter Variable'"; ctx.fillStyle = "#1e3a8a";
    ctx.textAlign = "center"; ctx.textBaseline = "middle"; ctx.fillText("center", 80, 30);
    ctx.textAlign = "right"; ctx.textBaseline = "alphabetic"; ctx.fillText("right", 150, 80);
    ctx.textAlign = "left"; ctx.textBaseline = "top"; ctx.fillText("top", 10, 90);
  },
  "ellipse rotated": ctx => {
    ctx.beginPath(); ctx.ellipse(80, 60, 60, 25, Math.PI / 5, 0, Math.PI * 2); ctx.fillStyle = "#eab308"; ctx.fill();
  },

  // The bitmap: what earlier frames drew stays until cleared, and so does the state.
  "frames: drawing accumulates without clearing": { frames: [
    ctx => { ctx.translate(5, 5); ctx.fillStyle = "#2563eb"; ctx.fillRect(5, 5, 80, 60); },
    ctx => { ctx.beginPath(); ctx.arc(85, 55, 35, 0, Math.PI * 2); ctx.fillStyle = "rgba(249, 115, 22, 0.6)"; ctx.fill(); },
    ctx => {
      ctx.lineWidth = 6; ctx.strokeStyle = "#111827"; ctx.beginPath(); ctx.moveTo(5, 105); ctx.lineTo(145, 15); ctx.stroke();
      ctx.fillRect(110, 80, 30, 20);
    },
  ] },
  "frames: partial clearRect then redraw": { frames: [
    ctx => { ctx.fillStyle = "#1d4ed8"; ctx.fillRect(0, 0, 160, 120); ctx.fillStyle = "#f97316"; ctx.beginPath(); ctx.arc(80, 60, 40, 0, Math.PI * 2); ctx.fill(); },
    ctx => { ctx.clearRect(30, 20, 60, 50); },
    ctx => { ctx.fillStyle = "rgba(220, 38, 38, 0.5)"; ctx.fillRect(50, 40, 70, 50); ctx.fillStyle = "#16a34a"; ctx.fillRect(35, 25, 12, 12); },
  ] },
  "frames: clearing the whole canvas leaves the last frame": { frames: [
    ctx => { ctx.fillStyle = "#7c3aed"; ctx.fillRect(10, 10, 40, 40); },
    ctx => { ctx.clearRect(0, 0, 160, 120); ctx.fillRect(50, 30, 40, 40); },
    ctx => { ctx.clearRect(0, 0, 160, 120); ctx.fillRect(100, 60, 40, 40); },
  ] },
  "resize resets the bitmap and the state": { frames: [
    ctx => {
      ctx.fillStyle = "#dc2626"; ctx.translate(30, 20); ctx.lineWidth = 8; ctx.globalAlpha = 0.5; ctx.save();
      ctx.fillRect(0, 0, 100, 80); ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(100, 80);
    },
    { width: 140, height: 100 },
    // No saved state to restore, no path to stroke; default fill, line width, alpha and transform.
    ctx => { ctx.restore(); ctx.stroke(); ctx.fillRect(10, 10, 40, 30); ctx.strokeRect(70.5, 20.5, 50, 50); },
  ] },
  "adjacent 1-px fillRects leave no seams": { maxDelta: 8, tolerance: 0, frames: [ctx => {
    ctx.fillStyle = "#7c3aed";
    for (let x = 0; x < 60; x++) ctx.fillRect(x, 0, 1, 120);
    for (let y = 0; y < 120; y++) ctx.fillRect(60, y, 50, 1);
    for (let y = 0; y < 120; y++) for (let x = 110; x < 160; x++) ctx.fillRect(x, y, 1, 1);
  }] },
  "putImageData then getImageData round trip": { frames: [ctx => {
    const image = ctx.createImageData(40, 20);
    const alphas = [255, 128, 1, 254, 0, 64, 3, 200, 17, 99];
    for (let i = 0; i < 40 * 20; i++) {
      image.data[i * 4] = (i * 37) % 256; image.data[i * 4 + 1] = (i * 91 + 13) % 256;
      image.data[i * 4 + 2] = (i * 53 + 101) % 256; image.data[i * 4 + 3] = alphas[i % alphas.length]!;
    }
    // Put replaces what is there, unblended, untransformed and without globalAlpha.
    ctx.fillStyle = "#1e40af"; ctx.fillRect(0, 0, 160, 120);
    ctx.putImageData(image, 10, 10);
    ctx.putImageData(image, 100, 60, 5, 4, 20, 10);
    ctx.putImageData(image, -20, 100);
    ctx.translate(30, 30); ctx.globalAlpha = 0.5; ctx.putImageData(image, 10, 50);
    const read = (x: number, y: number) => Array.from(ctx.getImageData(x, y, 40, 20).data);
    return [read(10, 10), read(100, 60), read(0, 100), read(10, 50)];
  }] },
  // The spec leaves how precisely compositing blends implementation-defined, and Chromium's own
  // canvases differ: its CPU canvas truncates each blend to bytes, its GPU canvas rounds.
  "getImageData reads drawn pixels": { valueDelta: 2, frames: [ctx => {
    ctx.fillStyle = "rgba(255, 0, 0, 0.5)"; ctx.fillRect(0, 0, 20, 20);
    ctx.fillStyle = "rgba(0, 0, 255, 0.6)"; ctx.fillRect(20, 0, 20, 20);
    ctx.fillStyle = "rgba(10, 200, 30, 0.3)"; ctx.fillRect(20, 0, 20, 20);
    ctx.globalAlpha = 0.25; ctx.fillStyle = "#ff8800"; ctx.fillRect(40, 0, 20, 20); ctx.globalAlpha = 1;
    ctx.fillStyle = "rgba(51, 102, 153, 0.7)"; ctx.fillRect(60, 0, 20, 20);
    ctx.fillStyle = "rgba(200, 100, 50, 0.004)"; ctx.fillRect(80, 0, 20, 20);
    ctx.fillStyle = "#336699"; ctx.fillRect(100, 0, 20, 20); ctx.fillStyle = "rgba(255, 255, 255, 0.5)"; ctx.fillRect(100, 0, 20, 20);
    ctx.fillStyle = "#123456"; ctx.fillRect(120, 0, 40, 20); ctx.clearRect(130, 5, 10, 10);
    for (let i = 0; i < 8; i++) {
      ctx.fillStyle = `rgba(${i * 30}, ${255 - i * 30}, 128, ${(i + 1) / 9})`; ctx.fillRect(i * 20, 30, 20, 20);
      ctx.fillStyle = "rgba(250, 250, 0, 0.35)"; ctx.fillRect(i * 20 + 10, 30, 10, 20);
    }
    const at = (x: number, y: number) => Array.from(ctx.getImageData(x, y, 1, 1).data);
    const cells = [10, 30, 50, 70, 90, 110, 125, 135].map(x => at(x, 10));
    const layered = [0, 1, 2, 3, 4, 5, 6, 7].flatMap(i => [at(i * 20 + 5, 40), at(i * 20 + 15, 40)]);
    return [cells, layered];
  }] },
  "getImageData outside the bitmap and with a negative size": { frames: [ctx => {
    // Opaque fills, whose bytes blending leaves exact.
    ctx.fillStyle = "#336699"; ctx.fillRect(0, 0, 20, 20);
    ctx.fillStyle = "#c2410c"; ctx.fillRect(20, 0, 20, 20);
    ctx.fillStyle = "#15803d"; ctx.fillRect(0, 20, 40, 20);
    ctx.fillStyle = "#7e22ce"; ctx.fillRect(150, 110, 10, 10);
    // Outside the canvas reads transparent black; a negative size reads the rect it spans back.
    const read = (x: number, y: number, w: number, h: number) => Array.from(ctx.getImageData(x, y, w, h).data);
    return [read(-2, -2, 4, 4), read(24, 22, -8, -4), read(158, 118, 4, 4)];
  }] },
  "drawImage of the canvas itself": { frames: [ctx => {
    ctx.fillStyle = "#0ea5e9"; ctx.fillRect(0, 0, 80, 60);
    ctx.fillStyle = "#f43f5e"; ctx.beginPath(); ctx.arc(40, 30, 20, 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = "#facc15"; ctx.fillRect(10, 40, 20, 12);
    ctx.drawImage(ctx.canvas, 0, 0, 80, 60, 80, 0, 80, 60);
    ctx.drawImage(ctx.canvas, 0, 0, 160, 60, 0, 70, 80, 30);
    ctx.globalAlpha = 0.5; ctx.drawImage(ctx.canvas, 100, 70);
  }] },
  "drawImage of an OffscreenCanvas": { frames: [ctx => {
    const sprite = new OffscreenCanvas(40, 30);
    const s = sprite.getContext("2d")!;
    s.fillStyle = "#22c55e"; s.fillRect(0, 0, 40, 30);
    s.fillStyle = "#1e293b"; s.beginPath(); s.arc(20, 15, 10, 0, Math.PI * 2); s.fill(); s.clearRect(30, 0, 10, 10);
    ctx.drawImage(sprite, 10, 10);
    ctx.drawImage(sprite, 60, 10, 80, 60);
    ctx.translate(40, 95); ctx.rotate(-Math.PI / 10); ctx.drawImage(sprite, 0, 0, 20, 15, -20, -15, 40, 30);
  }] },
  // Each step draws the canvas back onto itself shifted and faded (`copy` replaces what it held),
  // then a dot on top: a trail. Each transferred bitmap holds its frame's square alone.
  "OffscreenCanvas fed back onto itself, and frames through transferToImageBitmap": { frames: [ctx => {
    const colours = ["#ef4444", "#f59e0b", "#22c55e", "#06b6d4", "#6366f1", "#d946ef"];
    const feedback = new OffscreenCanvas(160, 120);
    const f = feedback.getContext("2d")!;
    for (let i = 0; i < 30; i++) {
      f.globalCompositeOperation = "copy"; f.globalAlpha = 0.88;
      f.drawImage(feedback, 3, 2);
      f.globalCompositeOperation = "source-over"; f.globalAlpha = 1;
      f.fillStyle = colours[i % colours.length]!;
      f.beginPath(); f.arc(20 + i * 2, 20 + (i % 5) * 4, 7, 0, Math.PI * 2); f.fill();
    }
    ctx.fillStyle = "#0f172a"; ctx.fillRect(0, 0, 160, 120);
    ctx.drawImage(feedback, 0, 0);
    const frame = new OffscreenCanvas(30, 30);
    const g = frame.getContext("2d")!;
    for (let i = 0; i < 5; i++) {
      g.fillStyle = colours[i]!; g.fillRect(i * 5, i * 5, 10, 10);
      const bitmap = frame.transferToImageBitmap();
      ctx.drawImage(bitmap, 5 + i * 31, 88);
      bitmap.close();
    }
  }] },
  // The canvas's file, decoded back through createImageBitmap and drawn beside it: opaque and
  // cleared pixels come back as getImageData read them.
  "toDataURL PNG decodes to the pixels getImageData reads": { frames: [async ctx => {
    ctx.fillStyle = "#0ea5e9"; ctx.fillRect(0, 0, 80, 60);
    ctx.fillStyle = "rgba(244, 63, 94, 0.5)"; ctx.beginPath(); ctx.arc(40, 30, 22, 0, Math.PI * 2); ctx.fill();
    ctx.clearRect(60, 0, 20, 20);
    ctx.fillStyle = "rgba(250, 204, 21, 0.6)"; ctx.fillRect(10, 70, 60, 40);
    const url = ctx.canvas.toDataURL();
    const bytes = Uint8Array.from(atob(url.slice(url.indexOf(",") + 1)), char => char.charCodeAt(0));
    const image = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
    ctx.drawImage(image, 0, 0, 80, 120, 80, 0, 80, 120);
    const left = ctx.getImageData(0, 0, 80, 60).data, right = ctx.getImageData(80, 0, 80, 60).data;
    return [url.slice(0, 22), image.width, image.height, left.every((value, index) => value === right[index])];
  }] },
  // A JPEG's artifacts are its encoder's (Chromium's halves the colour resolution, Tarve's keeps
  // it): smooth colours decode alike from both.
  "toBlob and toDataURL of smooth colours as JPEG and WebP at a quality, any other type as PNG": { frames: [async ctx => {
    const sky = ctx.createLinearGradient(0, 0, 160, 120);
    sky.addColorStop(0, "#ef4444"); sky.addColorStop(1, "#3b82f6");
    ctx.fillStyle = sky; ctx.fillRect(0, 0, 160, 120);
    const glow = ctx.createRadialGradient(40, 30, 0, 40, 30, 30);
    glow.addColorStop(0, "#facc15"); glow.addColorStop(1, "rgba(250, 204, 21, 0)");
    ctx.fillStyle = glow; ctx.fillRect(0, 0, 80, 60);
    const blob = (type: string, quality?: number) => new Promise<Blob>(resolve => ctx.canvas.toBlob(file => resolve(file!), type, quality));
    const jpeg = await blob("image/jpeg", 0.9), webp = await blob("image/webp", 1), other = await blob("image/bmp");
    ctx.drawImage(await createImageBitmap(jpeg), 0, 0, 80, 60, 80, 0, 80, 60);
    ctx.drawImage(await createImageBitmap(webp), 0, 0, 80, 60, 0, 60, 80, 60);
    ctx.drawImage(await createImageBitmap(other), 0, 0, 80, 60, 80, 60, 80, 60);
    return [jpeg.type, webp.type, other.type, ctx.canvas.toDataURL("image/jpeg", 0.5).slice(0, 23)];
  }] },
  // CSS image-orientation: from-image, the initial value: images show as their EXIF orientation says.
  "drawImage of JPEGs turned and mirrored as their EXIF orientation says, cropped, scaled and as a pattern": { frames: [ctx => {
    // At the size each shows at: 32×16, or 16×32 when turned a quarter (5 to 8).
    ROTATED.forEach((image, i) => ctx.drawImage(image, 4 + (i % 4) * 40, i < 4 ? 4 : 26));
    // The source rect is in the turned image's pixels.
    ctx.drawImage(ROTATED[5]!, 4, 4, 8, 24, 4, 64, 24, 48);
    ctx.drawImage(ROTATED[6]!, 40, 64, 24, 48);
    ctx.fillStyle = ctx.createPattern(ROTATED[7]!, "repeat")!; ctx.fillRect(72, 64, 84, 52);
  }] },
  // HTML crops an image as it shows, turned as its EXIF says, and "flipY" flips the result. Chromium
  // takes a rect of one its EXIF turns a quarter unmirrored (6, 8) from the opposite corner: those
  // crops are checked against drawImage instead (packages/core/src/canvas.test.tsx).
  "createImageBitmap of EXIF-turned JPEG images whole, flipped and resized, and crops of mirrored ones": { frames: [async ctx => {
    const sizes = [];
    for (const [column, image] of [ROTATED[5]!, ROTATED[6]!, ROTATED[7]!].entries()) {
      for (const [flip, imageOrientation] of (["from-image", "flipY"] as const).entries()) {
        const whole = await createImageBitmap(image, { imageOrientation });
        ctx.drawImage(whole, 2 + (column * 2 + flip) * 20, 2);
        sizes.push(whole.width, whole.height);
      }
    }
    for (const [row, image] of [ROTATED[4]!, ROTATED[6]!].entries()) {
      for (const [column, [sx, sy, sw, sh]] of ([[2, 10, 8, 10], [-4, 26, 12, 10]] as const).entries()) {
        for (const [flip, imageOrientation] of (["from-image", "flipY"] as const).entries()) {
          const crop = await createImageBitmap(image, sx, sy, sw, sh, { imageOrientation });
          ctx.drawImage(crop, 2 + (column * 2 + flip) * 16, 40 + row * 14);
          sizes.push(crop.width, crop.height);
        }
      }
    }
    const turned = await createImageBitmap(ROTATED[5]!, { imageOrientation: "flipY", resizeWidth: 24, resizeHeight: 36, resizeQuality: "pixelated" });
    const mirrored = await createImageBitmap(ROTATED[6]!, 2, 10, 8, 10, { imageOrientation: "flipY", resizeWidth: 24, resizeHeight: 30, resizeQuality: "pixelated" });
    const again = await createImageBitmap(await createImageBitmap(ROTATED[6]!), 2, 10, 8, 10);
    ctx.drawImage(turned, 2, 70); ctx.drawImage(mirrored, 30, 70); ctx.drawImage(again, 58, 70);
    return [...sizes, turned.width, turned.height, mirrored.width, mirrored.height, again.width, again.height];
  }] },
  "createImageBitmap of EXIF-turned JPEG Blobs whole and flipped, and crops of mirrored ones": { frames: [async ctx => {
    const sizes = [];
    for (const [column, image] of [ROTATED[4]!, ROTATED[5]!, ROTATED[6]!, ROTATED[7]!].entries()) {
      const blob = typeof image === "string" ? Bun.file(image) : await (await fetch((image as HTMLImageElement).src)).blob();
      for (const [flip, imageOrientation] of (["from-image", "flipY"] as const).entries()) {
        const bitmap = await createImageBitmap(blob, { imageOrientation });
        ctx.drawImage(bitmap, 2 + (column * 2 + flip) * 19, 2);
        sizes.push(bitmap.width, bitmap.height);
        if (column % 2 === 0) {
          const crop = await createImageBitmap(blob, 2, 10, 8, 10, { imageOrientation });
          ctx.drawImage(crop, 2 + (column * 2 + flip) * 19, 40);
          sizes.push(crop.width, crop.height);
        }
      }
    }
    return sizes;
  }] },
  "createImageBitmap crops, scales and flips ImageData, an image and the canvas": { frames: [async ctx => {
    const data = ctx.createImageData(4, 4);
    for (let i = 0; i < 16; i++) {
      const left = i % 4 < 2, top = i < 8;
      data.data.set(left ? (top ? [239, 68, 68, 255] : [34, 197, 94, 255]) : (top ? [59, 130, 246, 255] : [250, 204, 21, 255]), i * 4);
    }
    const whole = await createImageBitmap(data, { resizeWidth: 40, resizeHeight: 40, resizeQuality: "pixelated" });
    const crop = await createImageBitmap(data, 1, 1, 3, 2, { resizeWidth: 30, resizeQuality: "pixelated" });
    const outside = await createImageBitmap(data, -2, -2, 6, 6, { resizeWidth: 36, resizeHeight: 36, resizeQuality: "pixelated", imageOrientation: "flipY" });
    const photo = await createImageBitmap(IMG, 20, 10, 60, 40, { resizeWidth: 90, resizeQuality: "high" });
    ctx.drawImage(whole, 0, 0); ctx.drawImage(crop, 45, 0); ctx.drawImage(outside, 80, 0); ctx.drawImage(photo, 0, 60);
    const canvas = await createImageBitmap(ctx.canvas, 0, 0, 40, 40, { resizeWidth: 20, resizeQuality: "pixelated" });
    ctx.drawImage(canvas, 120, 0);
    return [whole.width, whole.height, crop.width, crop.height, outside.width, outside.height, photo.width, photo.height, canvas.width, canvas.height];
  }] },
  "createImageBitmap of an OffscreenCanvas, an ImageBitmap and a convertToBlob file; premultiplyAlpha when scaling": { frames: [async ctx => {
    const sprite = new OffscreenCanvas(40, 30);
    const s = sprite.getContext("2d")!;
    s.fillStyle = "#22c55e"; s.fillRect(0, 0, 40, 30);
    s.fillStyle = "rgba(30, 41, 59, 0.5)"; s.fillRect(10, 5, 20, 20);
    const half = await createImageBitmap(sprite, 0, 0, 20, 30);
    const bigger = await createImageBitmap(half, { resizeWidth: 40, resizeHeight: 60, resizeQuality: "pixelated" });
    const blob = await sprite.convertToBlob();
    ctx.drawImage(half, 0, 0); ctx.drawImage(bigger, 25, 0); ctx.drawImage(await createImageBitmap(blob), 70, 0);
    // Red beside transparent blue, scaled up. An ImageData's straight pixels mix in the blue
    // whatever premultiplyAlpha says; a canvas holds the blue as nothing, and mixes in black
    // when scaled with straight alpha (`"none"`), else fades in red.
    const edge = ctx.createImageData(2, 1);
    edge.data.set([255, 0, 0, 255, 0, 0, 255, 0]);
    const held = new OffscreenCanvas(2, 1);
    held.getContext("2d")!.putImageData(edge, 0, 0);
    const scaled = { resizeWidth: 80, resizeHeight: 12 };
    ctx.drawImage(await createImageBitmap(edge, scaled), 0, 63);
    ctx.drawImage(await createImageBitmap(edge, { ...scaled, premultiplyAlpha: "premultiply" }), 0, 77);
    ctx.drawImage(await createImageBitmap(held, scaled), 0, 91);
    ctx.drawImage(await createImageBitmap(held, { ...scaled, premultiplyAlpha: "none" }), 0, 105);
    return [blob.type, half.width, half.height, bigger.width, bigger.height];
  }] },

  // APIs Tarve implements next.
  "clip nested in save and restore": { frames: [ctx => {
    ctx.save();
    ctx.beginPath(); ctx.rect(20, 15, 120, 90); ctx.clip();
    ctx.fillStyle = "#1d4ed8"; ctx.fillRect(0, 0, 160, 120);
    ctx.save();
    ctx.beginPath(); ctx.arc(80, 60, 45, 0, Math.PI * 2); ctx.clip();
    ctx.fillStyle = "#f97316"; ctx.fillRect(0, 0, 160, 120);
    ctx.beginPath(); ctx.rect(60, 0, 100, 70); ctx.clip();
    ctx.fillStyle = "#facc15"; ctx.fillRect(0, 0, 160, 120);
    ctx.restore();
    ctx.fillStyle = "rgba(22, 163, 74, 0.6)"; ctx.fillRect(0, 50, 160, 20);
    ctx.restore();
    ctx.fillStyle = "#111827"; ctx.fillRect(0, 108, 160, 8);
  }] },
  "clip evenodd under a transform": { frames: [ctx => {
    ctx.translate(80, 60); ctx.rotate(Math.PI / 9);
    ctx.beginPath(); ctx.rect(-60, -40, 120, 80); ctx.rect(-30, -20, 60, 40); ctx.clip("evenodd");
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.drawImage(IMG, 0, 0, 160, 120);
    ctx.clearRect(0, 50, 160, 20);
    ctx.lineWidth = 10; ctx.strokeStyle = "#dc2626"; ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(160, 120); ctx.stroke();
    ctx.font = "600 22px 'Inter Variable'"; ctx.fillStyle = "#111827"; ctx.fillText("clip", 60, 30);
  }] },
  "Path2D from SVG path data": { frames: [ctx => {
    ctx.fillStyle = "#0891b2"; ctx.fill(new Path2D("M10 10 h70 v50 h-70 Z M25 20 l20 0 l-10 25 z"), "evenodd");
    const curve = new Path2D("M90 20 C 100 0, 140 0, 150 30 S 140 70, 120 60 Q 100 50 95 75 T 110 105 A 25 15 30 0 1 60 100 L 50 80 50 70 z");
    ctx.fillStyle = "rgba(234, 179, 8, 0.6)"; ctx.fill(curve);
    ctx.lineWidth = 3; ctx.strokeStyle = "#7c2d12"; ctx.stroke(curve);
    ctx.translate(0, 60); ctx.fillStyle = "#4338ca"; ctx.fill(new Path2D("m10 10 a 15 15 0 1 0 30 0 a 15 15 0 1 0 -30 0"));
  }] },
  "Path2D addPath with a transform": { frames: [ctx => {
    const tile = new Path2D();
    tile.rect(0, 0, 30, 20); tile.arc(15, 10, 7, 0, Math.PI * 2);
    const all = new Path2D();
    all.addPath(tile);
    all.addPath(tile, { a: 1, b: 0, c: 0, d: 1, e: 40, f: 5 });
    all.addPath(tile, { a: 1.5 * Math.cos(0.5), b: 1.5 * Math.sin(0.5), c: -Math.sin(0.5), d: Math.cos(0.5), e: 100, f: 10 });
    ctx.translate(5, 5);
    ctx.fillStyle = "#be185d"; ctx.fill(all, "evenodd");
    const copy = new Path2D(all);
    copy.roundRect(10, 60, 60, 40, 10); copy.ellipse(115, 85, 30, 15, 0.3, 0, Math.PI * 2);
    ctx.lineWidth = 2; ctx.strokeStyle = "#0f172a"; ctx.stroke(copy);
  }] },
  "Path2D clip and hit testing": { frames: [ctx => {
    const ring = new Path2D(); ring.arc(60, 60, 45, 0, Math.PI * 2); ring.arc(60, 60, 20, 0, Math.PI * 2);
    const bar = new Path2D("M100 10 L150 10 L150 110 L100 110 Z");
    ctx.save(); ctx.clip(ring, "evenodd"); ctx.fillStyle = "#16a34a"; ctx.fillRect(0, 0, 160, 120); ctx.restore();
    ctx.save(); ctx.clip(bar); ctx.lineWidth = 12; ctx.strokeStyle = "#9333ea"; ctx.beginPath(); ctx.moveTo(90, 0); ctx.lineTo(160, 120); ctx.stroke(); ctx.restore();
    ctx.lineWidth = 8;
    const points = [[60, 60], [60, 30], [60, 16], [85, 61], [5, 5], [125, 60], [148, 60], [152, 60], [158, 60]] as const;
    return points.map(([x, y]) => [ctx.isPointInPath(ring, x, y), ctx.isPointInPath(ring, x, y, "evenodd"), ctx.isPointInPath(bar, x, y),
      ctx.isPointInStroke(ring, x, y), ctx.isPointInStroke(bar, x, y)]);
  }] },
  "isPointInPath and isPointInStroke on the current path": { frames: [ctx => {
    ctx.beginPath(); ctx.rect(20, 20, 80, 60); ctx.rect(40, 35, 40, 30);
    ctx.fillStyle = "#93c5fd"; ctx.fill("evenodd");
    const fills = [[30, 30], [60, 50], [10, 10], [98, 78], [102, 50]].map(([x, y]) => [ctx.isPointInPath(x!, y!), ctx.isPointInPath(x!, y!, "evenodd")]);
    // A path keeps the transform it was built under; the point is in canvas space.
    ctx.translate(30, 10);
    const moved = [ctx.isPointInPath(30, 30), ctx.isPointInPath(110, 30)];
    ctx.setTransform(2, 0, 0, 2, 0, 0);
    ctx.beginPath(); ctx.arc(60, 50, 5, 0, Math.PI * 2);
    ctx.fillStyle = "#f87171"; ctx.fill();
    const scaled = [[120, 100], [128, 100], [132, 100], [60, 50]].map(([x, y]) => ctx.isPointInPath(x!, y!));
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.beginPath(); ctx.moveTo(20, 105); ctx.lineTo(80, 105); ctx.lineTo(80, 90);
    ctx.lineWidth = 6; ctx.lineCap = "butt"; ctx.lineJoin = "miter"; ctx.strokeStyle = "#1e293b"; ctx.stroke();
    const strokes = [[50, 107], [50, 109], [18, 105], [82.5, 107.5], [84, 106], [80, 85]].map(([x, y]) => ctx.isPointInStroke(x!, y!));
    ctx.lineCap = "square";
    const capped = [ctx.isPointInStroke(18, 105), ctx.isPointInStroke(80, 88.5)];
    ctx.lineJoin = "round";
    const joined = [ctx.isPointInStroke(82.5, 107.5)];
    return [fills, moved, scaled, strokes, capped, joined];
  }] },
  "dashes on closed subpaths across their start": { frames: [ctx => {
    ctx.lineWidth = 8; ctx.lineCap = "butt"; ctx.strokeStyle = "#1d4ed8";
    // Each starts inside a dash and ends inside one: the start corner joins them or caps both.
    ctx.lineJoin = "miter"; ctx.setLineDash([50, 10]); ctx.lineDashOffset = 20;
    ctx.beginPath(); ctx.rect(20, 20, 50, 40); ctx.stroke();
    const miter = [[17, 17], [21, 18], [18, 30], [17, 63], [55, 17]].map(([x, y]) => ctx.isPointInStroke(x!, y!));
    ctx.lineJoin = "bevel"; ctx.setLineDash([30, 10]); ctx.lineDashOffset = 5; ctx.strokeStyle = "#be185d";
    ctx.beginPath(); ctx.moveTo(100, 20); ctx.lineTo(150, 20); ctx.lineTo(150, 60); ctx.lineTo(100, 60); ctx.closePath(); ctx.stroke();
    const bevel = [[98, 18.5], [96.5, 16.5], [101, 17], [97, 25]].map(([x, y]) => ctx.isPointInStroke(x!, y!));
    // Starts in a gap: the start corner neither joins nor caps.
    ctx.lineJoin = "miter"; ctx.setLineDash([20, 20]); ctx.lineDashOffset = 30; ctx.strokeStyle = "#15803d";
    ctx.beginPath(); ctx.rect(20, 80, 50, 30); ctx.stroke();
    const gap = [[17, 77], [35, 80], [55, 80]].map(([x, y]) => ctx.isPointInStroke(x!, y!));
    // A curve: the dash across the start runs on round it.
    ctx.lineJoin = "round"; ctx.setLineDash([25, 8]); ctx.lineDashOffset = 10; ctx.strokeStyle = "#ea580c";
    ctx.beginPath(); ctx.arc(120, 95, 15, 0, Math.PI * 2); ctx.closePath(); ctx.stroke();
    const curve = [[137, 93], [137, 97], [124.48, 109.31]].map(([x, y]) => ctx.isPointInStroke(x!, y!));
    return [miter, bevel, gap, curve];
  }] },
  "line dashes past Skia's limit of a million": { frames: [ctx => {
    // Past 10⁶ dashes Skia gives up dashing: a lone butt-capped line then strokes nothing, any
    // other path whole. A drawing first leaves out what cannot show of an axis-aligned line.
    ctx.lineWidth = 6;
    const hit = (points: number[][]) => points.map(([x, y]) => ctx.isPointInStroke(x!, y!));
    // A 2000 px line in 10⁷ dashes: nothing.
    ctx.strokeStyle = "#ef4444"; ctx.setLineDash([0.0001]);
    ctx.beginPath(); ctx.moveTo(-720, -540); ctx.lineTo(880, 660); ctx.stroke();
    const butt = hit([[80, 60], [40, 30]]);
    // Round-capped: whole.
    ctx.strokeStyle = "#3b82f6"; ctx.lineCap = "round";
    ctx.beginPath(); ctx.moveTo(-720, -510); ctx.lineTo(880, 690); ctx.stroke();
    const round = hit([[80, 90], [40, 60]]);
    ctx.lineCap = "butt";
    // Two lines of 5.5×10⁵ dashes each, too many together: whole, between dashes too.
    ctx.strokeStyle = "#16a34a"; ctx.setLineDash([0.001]);
    ctx.beginPath(); ctx.moveTo(-470, 20); ctx.lineTo(630, 20); ctx.moveTo(-470, 110); ctx.lineTo(630, 110); ctx.stroke();
    const pair = hit([[80.0015, 20], [100.0015, 110]]);
    // A circle and a rect in 1.3×10⁶ and 1.4×10⁶ dashes: whole.
    ctx.strokeStyle = "#a855f7"; ctx.setLineDash([0.00005]);
    ctx.beginPath(); ctx.arc(130, 45, 20, 0, Math.PI * 2); ctx.stroke();
    const ring = hit([[150, 45], [110, 45]]);
    ctx.beginPath(); ctx.rect(15, 35, 40, 30); ctx.stroke();
    const box = hit([[15, 50], [35, 35]]);
    // A 2×10⁷ px line in 1.7×10⁶ dashes: drawn, what shows of it is dashed; hit, it is a line
    // past the limit.
    ctx.strokeStyle = "#0f172a"; ctx.setLineDash([8, 4]);
    ctx.beginPath(); ctx.moveTo(-1e7, 75); ctx.lineTo(1e7, 75); ctx.stroke();
    const long = hit([[12, 75], [6, 75]]);
    ctx.lineCap = "round";
    const longRound = hit([[12, 75], [6, 75]]);
    return [butt, round, pair, ring, box, long, longRound];
  }] },
  "line dashes up to Skia's limit of a million": { frames: [ctx => {
    // 10⁶ dashes, as many as Skia cuts a path into: hit tests find the dashes and the gaps. Not
    // stroked: Skia's coverage of dashes this much thinner than a pixel falls far short of their
    // area (alpha 9 to 81 where half the line is dash), which Tarve's rasterizer does not mimic.
    ctx.lineWidth = 6; ctx.setLineDash([0.001]);
    ctx.beginPath(); ctx.moveTo(-720, -540); ctx.lineTo(880, 660);
    const line = [1000.0005, 1000.0015, 500.0005, 500.0015, 1999.9995].map(s => ctx.isPointInStroke(-720 + 0.8 * s, -540 + 0.6 * s));
    // One of the two lines above alone, in 5.5×10⁵ dashes.
    ctx.beginPath(); ctx.moveTo(-470, 20); ctx.lineTo(630, 20);
    const one = [80.0005, 80.0015].map(x => ctx.isPointInStroke(x, 20));
    return [line, one];
  }] },
  "roundRect with a negative width or height": { frames: [ctx => {
    ctx.lineWidth = 2; ctx.strokeStyle = "#111827";
    const rects = [[70, 10, -60, 40], [80, 10, 60, 40], [70, 110, -60, -50], [140, 110, -60, -50]] as const;
    const radii = [[20, 0, 6, 0], [20, 0, 6, 0], [{ x: 20, y: 8 }, 0, 6, 0], [4, 14]];
    const colours = ["#16a34a", "#2563eb", "#dc2626", "#9333ea"];
    // A point 1 px and 3 px in from each corner of the rect as it shows: in or out tells which radius lies there.
    const corners = rects.map(([x, y, w, h], i) => {
      ctx.beginPath(); ctx.roundRect(x, y, w, h, radii[i]!); ctx.fillStyle = colours[i]!; ctx.fill(); ctx.stroke();
      const left = Math.min(x, x + w), right = Math.max(x, x + w), top = Math.min(y, y + h), bottom = Math.max(y, y + h);
      return [1, 3].flatMap(d => [[left + d, top + d], [right - d, top + d], [right - d, bottom - d], [left + d, bottom - d]])
        .map(([px, py]) => ctx.isPointInPath(px!, py!));
    });
    // Which way it winds: a rect inside it under nonzero is a hole only if they wind opposite ways.
    ctx.lineWidth = 3; ctx.strokeStyle = "#ca8a04";
    ctx.beginPath(); ctx.roundRect(70, 20, -50, 40, 10); ctx.rect(30, 30, 20, 20); ctx.roundRect(90, 60, 40, -40, 10); ctx.rect(100, 30, 20, 20);
    const wound = [ctx.isPointInPath(40, 40), ctx.isPointInPath(110, 40), ctx.isPointInPath(25, 55)];
    ctx.stroke();
    // Where the next subpath starts: each point lies on the line from one corner it could start at.
    ctx.beginPath(); ctx.roundRect(150, 10, -40, 30, 8); ctx.lineTo(60, 115); ctx.stroke();
    const tail = [[90, 80], [76.7, 80], [87.3, 80]].map(([x, y]) => ctx.isPointInStroke(x!, y!));
    ctx.beginPath(); ctx.roundRect(150, 115, -40, -30, 8); ctx.lineTo(60, 10); ctx.stroke();
    tail.push(...[[94.3, 50], [86.7, 50], [79, 50], [108, 50]].map(([x, y]) => ctx.isPointInStroke(x!, y!)));
    return [corners, wound, tail];
  }] },

  // The text state: each text has a bar under its ink box as measureText reports it, or under its advance.
  "text direction and textAlign start and end": { tolerance: 0.04, frames: [ctx => {
    ctx.font = "16px 'Inter Variable'"; ctx.fillStyle = "#1e3a8a";
    const show = (text: string, x: number, y: number) => {
      ctx.fillText(text, x, y);
      const m = ctx.measureText(text);
      ctx.fillRect(x - m.actualBoundingBoxLeft, y + 3, m.actualBoundingBoxLeft + m.actualBoundingBoxRight, 2);
    };
    ctx.direction = "rtl"; show("Hi there!", 150, 20);
    ctx.textAlign = "end"; show("(a) b, c.", 10, 44);
    ctx.textAlign = "left"; show("1, 2, 3!", 10, 68);
    ctx.textAlign = "center"; show("ok?", 80, 92);
    ctx.direction = "inherit"; ctx.textAlign = "end"; show("inherit!", 150, 114);
  }] },
  "letterSpacing and wordSpacing": { tolerance: 0.04, frames: [ctx => {
    ctx.font = "16px 'Inter Variable'"; ctx.fillStyle = "#111827";
    const show = (text: string, x: number, y: number) => {
      ctx.fillText(text, x, y);
      ctx.fillRect(x, y + 3, ctx.measureText(text).width, 2);
    };
    ctx.letterSpacing = "3px"; show("Spaced", 6, 17);
    ctx.letterSpacing = "-1px"; show("Tight text", 6, 37);
    // An em is the font's as the text draws.
    ctx.letterSpacing = "0.25em"; ctx.font = "20px 'Inter Variable'"; show("em", 6, 60);
    ctx.font = "16px 'Inter Variable'"; ctx.letterSpacing = "0px"; ctx.wordSpacing = "8px"; show("a b\u00a0c  d", 6, 81);
    ctx.wordSpacing = "0px"; ctx.letterSpacing = "2px";
    ctx.strokeStyle = "#9333ea"; ctx.lineWidth = 1; ctx.strokeText("Stroke", 90, 37);
    ctx.textAlign = "center"; ctx.fillText("centred", 80, 104);
    const m = ctx.measureText("centred"); ctx.fillRect(80 - m.actualBoundingBoxLeft, 107, m.actualBoundingBoxLeft + m.actualBoundingBoxRight, 2);
    ctx.textAlign = "start"; ctx.direction = "rtl"; ctx.letterSpacing = "4px"; ctx.fillText("Hi!", 154, 60);
    const r = ctx.measureText("Hi!"); ctx.fillRect(154 - r.actualBoundingBoxLeft, 63, r.actualBoundingBoxLeft + r.actualBoundingBoxRight, 2);
  }] },
  "fontKerning none, normal and auto": { tolerance: 0.04, frames: [ctx => {
    ctx.font = "16px 'Inter Variable'"; ctx.fillStyle = "#111827";
    const widths = ["auto", "none", "normal"].map((kerning, i) => {
      ctx.fontKerning = kerning as CanvasFontKerning; ctx.fillText("AVATAR To", 6, 28 + i * 36);
      const width = ctx.measureText("AVATAR To").width;
      ctx.fillRect(6, 32 + i * 36, width, 2);
      return width;
    });
    return [widths[1]! > widths[0]! + 4, widths[2] === widths[0]];
  }] },
  "fontVariantCaps synthesized in a font without caps features": { tolerance: 0.04, frames: [ctx => {
    ctx.fillStyle = "#111827";
    const widths = ["small-caps", "all-small-caps", "petite-caps", "unicase", "titling-caps", "normal"].map((caps, i) => {
      ctx.font = "16px 'Inter Variable'"; ctx.fontVariantCaps = caps as CanvasFontVariantCaps;
      const width = ctx.measureText("Hello World 12!").width;
      if (i < 5) { ctx.fillText("Hello World 12!", 4, 15 + i * 20); ctx.fillRect(4, 17 + i * 20, width, 1.5); }
      return width;
    });
    // The font sets it too.
    ctx.font = "small-caps 16px 'Inter Variable'"; ctx.fillText("Font Caps éa", 4, 115);
    // Petite caps fall back to small caps, titling caps to none.
    return [widths[2] === widths[0], widths[4] === widths[5], widths[0]! > widths[5]! + 2, widths[1]! < widths[5]! - 8, widths[3]! < widths[5]! - 8];
  }] },
  "fontStretch on a face without widths, and in the font": { tolerance: 0.04, frames: [ctx => {
    ctx.font = "18px 'Inter Variable'"; ctx.fillStyle = "#111827";
    const normal = ctx.measureText("Condensed").width;
    ctx.fontStretch = "condensed"; ctx.fillText("Condensed", 6, 24);
    const condensed = ctx.measureText("Condensed").width;
    ctx.fontStretch = "ultra-expanded"; ctx.fillText("Expanded", 6, 52);
    ctx.font = "semi-condensed 600 18px 'Inter Variable'"; ctx.fillText("In the font", 6, 80);
    const stretch = ctx.fontStretch;
    ctx.font = "18px 'Inter Variable'"; ctx.fillText("Normal", 6, 108);
    return [stretch, ctx.fontStretch, condensed === normal];
  }] },
  "textRendering optimizeSpeed turns contextual alternates off": { tolerance: 0.04, frames: [ctx => {
    ctx.font = "16px 'Inter Variable'"; ctx.fillStyle = "#111827";
    const widths = ["auto", "optimizeSpeed", "optimizeLegibility", "geometricPrecision"].map((rendering, i) => {
      ctx.textRendering = rendering as CanvasTextRendering; ctx.fillText("12:30 A-Z -> Ty", 6, 22 + i * 28);
      const width = ctx.measureText("12:30 A-Z -> Ty").width;
      ctx.fillRect(6, 26 + i * 28, width, 2);
      return width;
    });
    // Kerning stays: "Ty" kerns as before.
    ctx.textRendering = "optimizeSpeed"; const kerned = ctx.measureText("Ty").width; ctx.fontKerning = "none";
    return [widths[1]! > widths[0]! + 1, widths[2] === widths[0], widths[3] === widths[0], ctx.measureText("Ty").width > kerned + 0.5];
  }] },
  "text state attributes, reset, getContextAttributes and isContextLost": { frames: [ctx => {
    const c = ctx as unknown as Record<string, unknown>;
    const keys = ["direction", "letterSpacing", "wordSpacing", "fontKerning", "fontStretch", "fontVariantCaps", "textRendering"];
    const get = () => keys.map(key => c[key]);
    const set = (key: string, values: string[]) => values.map(value => { c[key] = value; return c[key]; });
    const out: unknown[] = [get()];
    out.push(set("letterSpacing", ["2px", " 3px ", "1.5em", "0", "-1px", "1e1px", "10%", "2PX", "1Q", "+2px", ".5px", "1.23456789px",
      "1e-7px", "123456789px", "1vw", "calc(1px + 2px)", "3px 4px", "1deg", "1px;", "-0px"]));
    out.push(set("wordSpacing", ["4px", "1em", "normal", "-2.50px"]));
    out.push(set("direction", ["rtl", "RTL", "ltr", "auto", "inherit"]));
    out.push(set("fontKerning", ["none", "NONE", "normal", "auto"]));
    out.push(set("fontStretch", ["condensed", "50%", "ultra-expanded", "normal"]));
    out.push(set("fontVariantCaps", ["small-caps", "x", "titling-caps", "normal"]));
    out.push(set("textRendering", ["optimizeSpeed", "optimizespeed", "geometricPrecision", "auto"]));
    // A font sets fontVariantCaps and fontStretch, not the rest.
    ctx.fontKerning = "none"; ctx.letterSpacing = "2px"; ctx.fontVariantCaps = "unicase"; ctx.fontStretch = "expanded";
    ctx.font = "16px serif"; out.push(get());
    ctx.font = "italic small-caps bold condensed 16px/2 serif"; out.push(get());
    ctx.font = "not a font"; out.push(get());
    // save and restore keep them; reset starts them over, the saved states too.
    ctx.save(); ctx.direction = "rtl"; ctx.wordSpacing = "5px"; ctx.textRendering = "optimizeLegibility"; ctx.restore(); out.push(get());
    ctx.fillStyle = "#ff0000"; ctx.lineWidth = 7; ctx.save(); ctx.reset(); ctx.restore();
    out.push(get(), [ctx.fillStyle, ctx.lineWidth, ctx.font]);
    // `colorType` is newer than TypeScript's DOM types.
    const attributes = ctx.getContextAttributes() as CanvasRenderingContext2DSettings & { colorType?: string };
    out.push([attributes.alpha, attributes.colorSpace, attributes.colorType, attributes.desynchronized, attributes.willReadFrequently, ctx.isContextLost()]);
    return out;
  }] },
  "reset clears the bitmap and the state": { frames: [ctx => {
    ctx.fillStyle = "#2563eb"; ctx.fillRect(10, 10, 140, 100);
    ctx.translate(20, 10); ctx.globalAlpha = 0.5; ctx.lineWidth = 9; ctx.font = "30px serif"; ctx.letterSpacing = "9px";
    ctx.beginPath(); ctx.rect(0, 0, 40, 40); ctx.clip(); ctx.save(); ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(80, 80);
  }, ctx => {
    ctx.reset();
    // No transform, clip, alpha or saved state; the path is empty, so this strokes nothing.
    ctx.restore(); ctx.lineTo(150, 110); ctx.stroke();
    const state = [ctx.font, ctx.letterSpacing, ctx.lineWidth, ctx.globalAlpha, ctx.isPointInPath(5, 5)];
    ctx.fillStyle = "#dc2626"; ctx.fillRect(100, 60, 50, 50);
    // Skia draws a line no wider than a pixel as a hairline, which Tarve does not mimic.
    ctx.lineWidth = 3; ctx.beginPath(); ctx.moveTo(10, 110); ctx.lineTo(60, 60); ctx.stroke();
    return state;
  }] },
  "an opaque canvas: alpha false": { settings: { alpha: false }, frames: [ctx => {
    ctx.fillStyle = "#facc15"; ctx.fillRect(0, 0, 160, 120);
  }, ctx => {
    // reset clears it to opaque black, as clearRect does; what an op leaves translucent shows over black.
    ctx.reset();
    ctx.fillStyle = "rgba(220, 38, 38, 0.5)"; ctx.fillRect(10, 10, 60, 40);
    ctx.fillStyle = "#2563eb"; ctx.fillRect(90, 10, 60, 40); ctx.clearRect(100, 20, 20, 20);
    ctx.globalCompositeOperation = "destination-out"; ctx.fillStyle = "rgba(0, 0, 0, 0.5)"; ctx.fillRect(130, 10, 20, 40);
    ctx.save(); ctx.beginPath(); ctx.rect(10, 60, 60, 50); ctx.clip();
    ctx.globalCompositeOperation = "copy"; ctx.fillStyle = "rgba(22, 163, 74, 0.5)"; ctx.beginPath(); ctx.arc(40, 85, 18, 0, Math.PI * 2); ctx.fill();
    ctx.restore();
    // Nothing shows behind an opaque canvas's pixels.
    ctx.globalCompositeOperation = "destination-over"; ctx.fillStyle = "#facc15"; ctx.fillRect(80, 60, 70, 50);
    ctx.globalCompositeOperation = "source-over"; ctx.fillRect(85, 65, 20, 20);
    ctx.globalCompositeOperation = "xor"; ctx.fillStyle = "#16a34a"; ctx.fillRect(115, 65, 30, 40);
    const pixel = (x: number, y: number) => Array.from(ctx.getImageData(x, y, 1, 1).data);
    const attributes = ctx.getContextAttributes();
    return [pixel(5, 5), pixel(110, 30), pixel(95, 75), pixel(140, 100), attributes.alpha];
  }] },
  "drawFocusIfNeeded draws nothing without fallback content": { frames: [ctx => {
    // A focused element that is not the canvas's fallback content (a Tarve canvas has none).
    const element = (typeof document === "object" ? document.body.appendChild(document.createElement("button")) : {}) as HTMLElement;
    element.focus?.();
    ctx.lineWidth = 4; ctx.strokeStyle = "#2563eb";
    ctx.beginPath(); ctx.rect(20, 20, 50, 40);
    ctx.drawFocusIfNeeded(element);
    ctx.drawFocusIfNeeded(new Path2D("M90 20h50v40h-50z"), element);
    // The current path stays as it was.
    ctx.stroke();
    const calls = [() => (ctx.drawFocusIfNeeded as () => void)(), () => ctx.drawFocusIfNeeded(null as unknown as Element),
      () => ctx.drawFocusIfNeeded(new Path2D() as unknown as Element), () => ctx.drawFocusIfNeeded(element as unknown as Path2D, element)];
    const thrown = calls.map(call => { try { call(); return "ok"; } catch (error) { return (error as Error).name; } });
    element.remove?.();
    return thrown;
  }] },
  "createPattern repeat modes with setTransform": { frames: [ctx => {
    (["repeat", "repeat-x", "repeat-y", "no-repeat"] as const).forEach((mode, i) => {
      const x = (i % 2) * 80, y = Math.floor(i / 2) * 60;
      const pattern = ctx.createPattern(IMG, mode)!;
      pattern.setTransform({ a: 0.05, b: 0, c: 0, d: 0.05, e: x + 10, f: y + 8 });
      ctx.fillStyle = pattern; ctx.fillRect(x + 2, y + 2, 76, 56);
    });
  }] },
  "createPattern follows the transform": { frames: [ctx => {
    const pattern = ctx.createPattern(IMG, "repeat")!;
    pattern.setTransform({ a: 0.06, b: 0, c: 0, d: 0.06, e: 0, f: 0 });
    ctx.fillStyle = pattern;
    ctx.translate(80, 60); ctx.rotate(Math.PI / 7); ctx.scale(1.3, 0.8);
    ctx.beginPath(); ctx.arc(0, 0, 50, 0, Math.PI * 2); ctx.fill();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.strokeStyle = pattern; ctx.lineWidth = 10; ctx.strokeRect(8, 8, 144, 104);
  }] },
  "shadows on fill and stroke": { frames: [ctx => {
    ctx.shadowColor = "rgba(0, 0, 0, 0.6)"; ctx.shadowBlur = 8; ctx.shadowOffsetX = 6; ctx.shadowOffsetY = 4;
    ctx.fillStyle = "#3b82f6"; ctx.fillRect(10, 10, 50, 40);
    ctx.shadowColor = "#dc2626"; ctx.shadowBlur = 0; ctx.shadowOffsetX = 5; ctx.shadowOffsetY = 5;
    ctx.lineWidth = 4; ctx.strokeStyle = "#111827"; ctx.beginPath(); ctx.moveTo(80, 15); ctx.lineTo(150, 15); ctx.lineTo(115, 55); ctx.closePath(); ctx.stroke();
    ctx.shadowColor = "rgba(22, 163, 74, 0.8)"; ctx.shadowBlur = 12; ctx.shadowOffsetX = 0; ctx.shadowOffsetY = 0;
    ctx.fillStyle = "rgba(250, 204, 21, 0.7)"; ctx.beginPath(); ctx.arc(40, 90, 20, 0, Math.PI * 2); ctx.fill();
    // Shadow offsets and blur are in canvas space, whatever the transform.
    ctx.shadowColor = "rgba(0, 0, 0, 0.5)"; ctx.shadowBlur = 4; ctx.shadowOffsetX = 8; ctx.shadowOffsetY = 0;
    ctx.translate(115, 90); ctx.rotate(Math.PI / 4); ctx.scale(2, 1); ctx.fillStyle = "#f97316"; ctx.fillRect(-10, -10, 20, 20);
  }] },
  "shadows on text and image": { tolerance: 0.04, frames: [ctx => {
    ctx.shadowColor = "rgba(30, 64, 175, 0.7)"; ctx.shadowBlur = 3; ctx.shadowOffsetX = 3; ctx.shadowOffsetY = 3;
    ctx.font = "600 26px 'Inter Variable'"; ctx.fillStyle = "#111827"; ctx.fillText("Shade", 12, 40);
    ctx.shadowColor = "rgba(0, 0, 0, 0.6)"; ctx.shadowBlur = 10; ctx.shadowOffsetX = 6; ctx.shadowOffsetY = 6;
    ctx.drawImage(IMG, 20, 60, 80, 40);
    ctx.globalAlpha = 0.5; ctx.shadowColor = "#dc2626"; ctx.shadowBlur = 0; ctx.shadowOffsetX = -4; ctx.shadowOffsetY = 4;
    ctx.drawImage(IMG, 110, 60, 40, 40);
    ctx.globalAlpha = 1; ctx.shadowColor = "rgba(0, 0, 0, 0.5)"; ctx.shadowBlur = 2; ctx.shadowOffsetX = 2; ctx.shadowOffsetY = 2;
    ctx.font = "20px 'Inter Variable'"; ctx.strokeStyle = "#9333ea"; ctx.lineWidth = 1; ctx.strokeText("outline", 95, 30);
  }] },
  "filter functions": { frames: [ctx => {
    ["none", "blur(2px)", "brightness(150%)", "contrast(200%)", "grayscale(100%)", "hue-rotate(90deg)", "invert(100%)", "opacity(40%)",
      "saturate(300%)", "sepia(100%)", "drop-shadow(3px 3px 2px #000000)", "blur(1px) grayscale(50%) brightness(120%)"].forEach((filter, i) => {
      const x = (i % 4) * 40, y = Math.floor(i / 4) * 40;
      ctx.filter = filter;
      ctx.fillStyle = "#2563eb"; ctx.fillRect(x + 6, y + 6, 20, 28);
      ctx.fillStyle = "#f59e0b"; ctx.beginPath(); ctx.arc(x + 26, y + 20, 9, 0, Math.PI * 2); ctx.fill();
    });
  }] },
  "filter on image and text": { tolerance: 0.04, frames: [ctx => {
    ctx.filter = "grayscale(100%) contrast(150%)"; ctx.drawImage(IMG, 0, 0, 80, 60);
    ctx.filter = "blur(3px)"; ctx.drawImage(IMG, 80, 0, 80, 60);
    ctx.filter = "drop-shadow(2px 2px 0 #dc2626) hue-rotate(180deg)"; ctx.font = "600 24px 'Inter Variable'"; ctx.fillStyle = "#1d4ed8"; ctx.fillText("filter", 10, 95);
    ctx.filter = "invert(1) opacity(0.6)"; ctx.fillStyle = "#16a34a"; ctx.fillRect(100, 70, 50, 40);
  }] },
  "imageSmoothingEnabled false takes the nearest pixel": { frames: [ctx => {
    const states: unknown[] = [ctx.imageSmoothingEnabled, ctx.imageSmoothingQuality];
    const sprite = new OffscreenCanvas(8, 6);
    const s = sprite.getContext("2d")!;
    s.fillStyle = "#1d4ed8"; s.fillRect(0, 0, 8, 6);
    s.fillStyle = "#f59e0b"; s.fillRect(1, 1, 3, 2);
    s.fillStyle = "#dc2626"; s.fillRect(5, 3, 2, 3);
    s.clearRect(0, 5, 2, 1);
    ctx.save();
    ctx.imageSmoothingEnabled = false; ctx.imageSmoothingQuality = "high";
    states.push(ctx.imageSmoothingEnabled, ctx.imageSmoothingQuality);
    ctx.drawImage(DETAIL, 0, 0, 20, 15, 0, 0, 80, 60);
    ctx.drawImage(sprite, 84, 4, 40, 30);
    ctx.drawImage(DETAIL, 0, 104, 211, 53, 84, 40, 72, 18);
    const pattern = ctx.createPattern(DETAIL, "repeat")!;
    pattern.setTransform({ a: 3, b: 0, c: 0, d: 3, e: 0, f: 60 });
    ctx.fillStyle = pattern; ctx.fillRect(0, 62, 80, 56);
    ctx.translate(120, 90); ctx.rotate(0.4); ctx.drawImage(sprite, -16, -12, 32, 24);
    ctx.restore();
    states.push(ctx.imageSmoothingEnabled, ctx.imageSmoothingQuality);
    ctx.drawImage(sprite, 128, 4, 30, 22);
    (ctx as { imageSmoothingQuality: string }).imageSmoothingQuality = "best";
    states.push(ctx.imageSmoothingQuality);
    return states;
  }] },
  "imageSmoothingQuality on images drawn smaller and larger": { frames: [ctx => {
    // A canvas of single-pixel lines and rings: smaller, low samples it bilinearly, medium and
    // high its mipmaps. The image file samples alike at each quality; the small canvas drawn
    // larger takes a cubic at high.
    const fine = new OffscreenCanvas(120, 90);
    const f = fine.getContext("2d")!;
    for (let x = 0; x < 120; x += 2) { f.fillStyle = x % 6 ? "#0ea5e9" : "#e11d48"; f.fillRect(x, 0, 1, 45); }
    for (let y = 45; y < 90; y += 2) { f.fillStyle = y % 4 === 1 ? "#16a34a" : "#7c3aed"; f.fillRect(0, y, 120, 1); }
    f.strokeStyle = "#facc15"; f.lineWidth = 1.5;
    for (let r = 4; r < 60; r += 5) { f.beginPath(); f.arc(60, 45, r, 0, Math.PI * 2); f.stroke(); }
    const small = new OffscreenCanvas(6, 4);
    const s = small.getContext("2d")!;
    s.fillStyle = "#0f766e"; s.fillRect(0, 0, 6, 4);
    s.fillStyle = "#fde047"; s.fillRect(1, 1, 2, 2);
    s.fillStyle = "rgba(190, 18, 60, 0.7)"; s.fillRect(4, 0, 2, 3);
    (["low", "medium", "high"] as const).forEach((quality, i) => {
      ctx.imageSmoothingQuality = quality;
      ctx.drawImage(fine, 2 + i * 53, 2, 50, 37);
      ctx.drawImage(DETAIL, 2 + i * 53, 42, 50, 37);
      ctx.drawImage(small, 2 + i * 53, 82, 42, 28);
    });
  }] },
  "a file image drawn smaller samples like Chromium's decode cache": { frames: [ctx => {
    ctx.drawImage(DETAIL, 0, 0, 106, 79);
    ctx.drawImage(DETAIL, 108, 0, 50, 70);
    ctx.drawImage(DETAIL, 30, 20, 120, 100, 108, 74, 48, 40);
    ctx.drawImage(IMG, 0, 82, 70, 32);
    ctx.translate(88, 100); ctx.rotate(-0.3); ctx.scale(-1, 1);
    ctx.drawImage(DETAIL, -15, -11, 30, 22);
  }] },
  "createPattern samples as imageSmoothingQuality says": { frames: [ctx => {
    const fine = new OffscreenCanvas(40, 40);
    const f = fine.getContext("2d")!;
    f.fillStyle = "#f8fafc"; f.fillRect(0, 0, 40, 40);
    for (let x = 0; x < 40; x += 2) { f.fillStyle = x % 4 ? "#2563eb" : "#db2777"; f.fillRect(x, 0, 1, 40); }
    f.fillStyle = "#15803d"; f.fillRect(0, 17, 40, 3);
    const pattern = ctx.createPattern(fine, "repeat")!;
    pattern.setTransform({ a: 0.3, b: 0, c: 0, d: 0.3, e: 0, f: 0 });
    ctx.fillStyle = pattern;
    (["low", "medium", "high"] as const).forEach((quality, i) => {
      ctx.imageSmoothingQuality = quality;
      ctx.fillRect(2 + i * 53, 2, 50, 50);
    });
    const detail = ctx.createPattern(DETAIL, "repeat-x")!;
    detail.setTransform({ a: 0.3, b: 0, c: 0, d: 0.3, e: 0, f: 56 });
    ctx.fillStyle = detail;
    ctx.imageSmoothingQuality = "low"; ctx.fillRect(2, 56, 76, 30);
    ctx.imageSmoothingQuality = "high"; ctx.fillRect(82, 56, 76, 30);
    ctx.imageSmoothingQuality = "medium";
    ctx.strokeStyle = pattern; ctx.lineWidth = 8; ctx.strokeRect(10, 94, 140, 18);
  }] },
  "createConicGradient fill and stroke": { frames: [ctx => {
    const wheel = ctx.createConicGradient(0, 40, 40);
    ["#ef4444", "#eab308", "#22c55e", "#3b82f6", "#a855f7", "#ef4444"].forEach((colour, i) => wheel.addColorStop(i / 5, colour));
    ctx.fillStyle = wheel; ctx.fillRect(2, 2, 76, 76);
    const turned = ctx.createConicGradient(Math.PI / 3, 0, 0);
    turned.addColorStop(0, "rgba(14, 165, 233, 0.9)"); turned.addColorStop(0.5, "#1e3a8a");
    turned.addColorStop(0.5, "#f97316"); turned.addColorStop(1, "rgba(249, 115, 22, 0.2)");
    ctx.save(); ctx.translate(120, 40); ctx.rotate(0.5); ctx.scale(1.4, 0.8);
    ctx.fillStyle = turned; ctx.beginPath(); ctx.arc(0, 0, 30, 0, Math.PI * 2); ctx.fill();
    ctx.restore();
    const ring = ctx.createConicGradient(-Math.PI / 2, 80, 100);
    ring.addColorStop(0, "#0f172a"); ring.addColorStop(1, "#f43f5e");
    ctx.strokeStyle = ring; ctx.lineWidth = 8; ctx.strokeRect(10, 86, 140, 28);
    try { ctx.createConicGradient(NaN, 0, 0); return "returned"; } catch (error) { return (error as Error).name; }
  }] },
  "drawImage at fractional destinations draws axis-aligned images on whole pixels": { frames: [ctx => {
    const sprite = new OffscreenCanvas(16, 12);
    const s = sprite.getContext("2d")!;
    s.fillStyle = "#1d4ed8"; s.fillRect(0, 0, 16, 12);
    s.fillStyle = "#f97316"; s.fillRect(4, 3, 8, 6);
    ctx.drawImage(sprite, 4.3, 3.6, 30.4, 20.5);
    ctx.drawImage(sprite, 40.5, 3.5, 20, 15);
    ctx.drawImage(sprite, 64.49, 3.51, 16.02, 11.98);
    ctx.drawImage(DETAIL, 30.25, 40.75, 60, 50, 84.6, 2.2, 31.7, 26.4);
    ctx.drawImage(IMG, 120.4, 4.4, 36.3, 22.7);
    ctx.save(); ctx.translate(2.35, 30.8); ctx.scale(1.7, 1.3); ctx.drawImage(sprite, 0.2, 0.1, 20, 15); ctx.restore();
    ctx.save(); ctx.translate(80.6, 60); ctx.scale(-1, 1.5); ctx.drawImage(sprite, 10.3, 0.3, 22.2, 14.6); ctx.restore();
    ctx.save(); ctx.setTransform(0, 1, -1, 0, 120.7, 38.2); ctx.drawImage(sprite, 0.4, 0.5, 28.3, 30.6); ctx.restore();
    // Under a device pixel wide or high, an image is anti-aliased.
    ctx.drawImage(sprite, 2.2, 86.3, 0.6, 20);
    ctx.drawImage(sprite, 10.6, 86.7, 40.3, 0.7);
    ctx.globalAlpha = 0.6; ctx.drawImage(DETAIL, 60.3, 84.4, 40.6, 30.3);
    ctx.globalAlpha = 1; ctx.shadowColor = "rgba(0, 0, 0, 0.5)"; ctx.shadowOffsetX = 4; ctx.shadowOffsetY = 3;
    ctx.drawImage(sprite, 110.4, 84.7, 30.2, 20.4);
  }] },
  "rotated and skewed images and image patterns keep anti-aliased edges": { frames: [ctx => {
    const sprite = new OffscreenCanvas(16, 12);
    const s = sprite.getContext("2d")!;
    s.fillStyle = "#1d4ed8"; s.fillRect(0, 0, 16, 12);
    s.fillStyle = "#f97316"; s.fillRect(4, 3, 8, 6);
    ctx.save(); ctx.translate(40.3, 30.6); ctx.rotate(0.3); ctx.drawImage(sprite, -20.2, -14.7, 40.5, 29.3); ctx.restore();
    ctx.save(); ctx.translate(110.5, 30.2); ctx.rotate(-0.15); ctx.scale(1.2, 0.9); ctx.drawImage(DETAIL, -30.3, -18.6, 60.4, 37.3); ctx.restore();
    ctx.save(); ctx.transform(1, 0, 0.3, 1, 0, 0); ctx.drawImage(sprite, 10.4, 70.3, 30.2, 20.6); ctx.restore();
    const pattern = ctx.createPattern(sprite, "repeat")!;
    ctx.fillStyle = pattern; ctx.fillRect(70.3, 66.6, 40.5, 20.3);
    const file = ctx.createPattern(DETAIL, "repeat")!;
    file.setTransform({ a: 0.5, b: 0, c: 0, d: 0.5, e: 0, f: 0 });
    ctx.fillStyle = file; ctx.fillRect(116.4, 66.5, 38.3, 40.7);
    ctx.scale(1.5, 1.5); ctx.fillStyle = pattern; ctx.fillRect(48.3, 62.6, 20.5, 12.3);
  }] },
};

/** A translucent, multi-hued source over an opaque and a translucent destination, in the `param` mode. */
const composite: Frame = (ctx, mode) => {
  const below = ctx.createLinearGradient(10, 0, 110, 0);
  below.addColorStop(0, "#ef4444"); below.addColorStop(0.5, "#22c55e"); below.addColorStop(1, "#3b82f6");
  ctx.fillStyle = below; ctx.fillRect(10, 15, 100, 70);
  ctx.fillStyle = "rgba(250, 204, 21, 0.5)"; ctx.fillRect(10, 85, 100, 25);
  ctx.globalCompositeOperation = mode as GlobalCompositeOperation;
  const above = ctx.createLinearGradient(0, 35, 0, 115);
  above.addColorStop(0, "rgba(168, 85, 247, 0.9)"); above.addColorStop(1, "rgba(234, 179, 8, 0.6)");
  ctx.fillStyle = above; ctx.beginPath(); ctx.arc(100, 75, 40, 0, Math.PI * 2); ctx.fill();
};
for (const mode of ["source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out",
  "destination-atop", "lighter", "copy", "xor", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn",
  "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity"]) {
  drawings[`globalCompositeOperation ${mode}`] = { param: mode, frames: [composite] };
}

function page(): string {
  const entries = Object.entries(drawings).map(([name, drawing]) => {
    const { frames, param, settings } = typeof drawing === "function" ? { frames: [drawing], param: undefined, settings: undefined } : drawing;
    const steps = frames.map(step => typeof step === "function" ? step.toString() : JSON.stringify(step));
    return `[${JSON.stringify(name)}, [${steps.join(", ")}], ${JSON.stringify(param ?? null)}, ${JSON.stringify(settings ?? null)}]`;
  }).join(",\n");
  return `<!doctype html><meta charset="utf-8"><style>@font-face{font-family:'Inter Variable';src:url(/inter.ttf);font-weight:100 900}</style><body style="margin:0"><script type="module">
const drawings = [${entries}];
const IMG = new Image(); IMG.src = "/image.png"; await IMG.decode();
const DETAIL = new Image(); DETAIL.src = "/detail.png"; await DETAIL.decode();
const ROTATED = await Promise.all([1, 2, 3, 4, 5, 6, 7, 8].map(async orientation => {
  const image = new Image(); image.src = "/exif-orientation-" + orientation + ".jpg"; await image.decode(); return image;
}));
await document.fonts.load("16px 'Inter Variable'"); await document.fonts.load("600 16px 'Inter Variable'");
const out = {}, values = {};
let failure;
try {
  for (const [name, frames, param, settings] of drawings) {
    const canvas = document.createElement("canvas"); canvas.width = ${W}; canvas.height = ${H};
    const ctx = canvas.getContext("2d", settings ?? undefined);
    const returned = [];
    for (const step of frames) {
      if (typeof step === "function") returned.push((await step(ctx, param)) ?? null);
      else { canvas.width = step.width; canvas.height = step.height; }
      if (frames.length > 1) await new Promise(resolve => requestAnimationFrame(resolve));
    }
    // Composite onto white, as the Tarve window behind the canvas is white.
    const flat = document.createElement("canvas"); flat.width = ${W}; flat.height = ${H};
    const fctx = flat.getContext("2d"); fctx.fillStyle = "#ffffff"; fctx.fillRect(0, 0, ${W}, ${H}); fctx.drawImage(canvas, 0, 0);
    out[name] = Array.from(fctx.getImageData(0, 0, ${W}, ${H}).data);
    if (returned.some(value => value !== null)) values[name] = returned;
    document.body.appendChild(flat);
  }
} catch (error) {
  failure = String(error && error.stack || error);
}
fetch("/save", { method: "POST", body: JSON.stringify(failure ? { error: failure } : { userAgent: navigator.userAgent, images: out, values }) })
  .then(() => { document.title = failure ? "failed" : "saved"; });
</script>`;
}

/** A recorded image: legacy entries are RGBA arrays, newer ones base64 gzip of the RGBA bytes. */
function rgbaOf(image: number[] | string): ArrayLike<number> {
  return typeof image === "string" ? Bun.gunzipSync(Buffer.from(image, "base64")) : image;
}

/** Why what Tarve's frames returned differs from what Chromium's did (both as JSON), if they differ. */
function valuesDiffer(actual: unknown[], expected: unknown[], delta = 0): string | undefined {
  const got = actual.flat(Infinity), want = expected.flat(Infinity);
  if (got.length !== want.length) return `returned ${got.length} values, Chromium ${want.length}`;
  const equal = (value: unknown, other: unknown) => value === other || (typeof value === "number" && typeof other === "number" && Math.abs(value - other) <= delta);
  const wrong = got.flatMap((value, index) => equal(value, want[index]) ? [] : [index]);
  if (!wrong.length) return undefined;
  const first = wrong[0]!;
  return `${wrong.length} of ${got.length} returned values differ (first #${first}: ${JSON.stringify(got[first])}, Chromium ${JSON.stringify(want[first])})`;
}

async function check(): Promise<number> {
  if (!existsSync(fixture)) throw new Error("No recorded canvases. Run: bun scripts/canvas-parity.ts serve");
  const recorded = JSON.parse(readFileSync(fixture, "utf8")) as { images: Record<string, number[] | string>; values?: Record<string, unknown[]> };
  const core = await import("@tarve/core");
  const { createTestRenderer, Window, readPngRgba } = core;
  const { jsx } = await import("@tarve/core/jsx-runtime");
  // Drawings name the standard globals Chromium has: Tarve's own, once @tarve/core exports them.
  for (const global of ["Path2D", "OffscreenCanvas", "createImageBitmap"]) {
    if (global in core) (globalThis as Record<string, unknown>)[global] = (core as Record<string, unknown>)[global];
  }
  const enforced = new Set((process.env.CANVAS_ENFORCE ?? "").split(",").map(api => api.trim()).filter(Boolean));
  const names = Object.keys(drawings);
  let current = names[0]!;
  let size = { width: W, height: H };
  // As a page does for a crisp canvas, the canvas box is its bitmap's size in device pixels
  // (CSS size × devicePixelRatio = width): the window shows the bitmap pixel for pixel.
  let dpr = 1;
  // A frames drawing gets a canvas id of its own: a canvas that stays mounted keeps its context.
  const idOf = (name: string) => typeof drawings[name] === "function" ? "c" : `c${names.indexOf(name)}`;
  const renderer = await createTestRenderer(() => {
    const drawing = drawings[current];
    return jsx(Window, { width: 400, height: 300, style: { background: "#ffffff" },
      children: jsx("canvas", { id: idOf(current), width: size.width, height: size.height,
        style: { width: size.width / dpr, height: size.height / dpr }, onDraw: typeof drawing === "function" ? drawing : undefined }) });
  }, { headless: true, fontFaces: [interFile] });
  dpr = (await renderer.app.inspect()).scale;
  const rendered = async () => { renderer.app.update(); await new Promise(resolve => setTimeout(resolve, 0)); };
  /** Draws each frame in turn through `app.canvas`, and returns what they returned. */
  const drawFrames = async (id: string, drawing: Drawing): Promise<unknown[]> => {
    const returned: unknown[] = [];
    for (const step of drawing.frames) {
      if (typeof step !== "function") {
        size = step;
        await rendered();
        continue;
      }
      const ctx = renderer.app.canvas(id).getContext("2d", drawing.settings);
      returned.push((await step(ctx as unknown as Html, drawing.param)) ?? null);
      // A hidden window gets no frames, which send `app.canvas` drawings: send what this frame would.
      const canvas = ctx.takeChange();
      if (canvas) renderer.app.debug({ type: "canvas", id, canvas } as never);
    }
    return returned;
  };
  let failures = 0, passes = 0;
  const pending: string[] = [], pendingPassing: string[] = [];
  const path = join(import.meta.dirname, "..", "work", "canvas-parity.png");
  mkdirSync(dirname(path), { recursive: true });
  for (const name of names) {
    const drawing = drawings[name]!;
    const spec = typeof drawing === "function" ? undefined : drawing;
    const required = !spec?.pending || enforced.has("all") || enforced.has(spec.pending);
    const report = (problem: string | undefined, result: string) => {
      if (!required) (problem ? pending : pendingPassing).push(name);
      else if (problem) failures++;
      else passes++;
      const label = problem ? (required ? "FAIL" : "todo") : (required ? "ok  " : "ok? ");
      const note = !problem && !required ? " (matches Chromium now: drop its pending mark)" : "";
      console.log(`${label} ${name}${spec?.pending ? ` [pending ${spec.pending}]` : ""}: ${problem ?? result}${note}`);
    };
    current = name;
    size = { width: W, height: H };
    await rendered();
    const recordedImage = recorded.images[name];
    if (!recordedImage) { report("no Chromium reference: record it with `serve`", ""); continue; }
    let returned: unknown[] = [];
    if (spec) {
      try {
        returned = JSON.parse(JSON.stringify(await drawFrames(idOf(name), spec))) as unknown[];
      } catch (error) {
        report(`throws ${error instanceof Error ? `${error.name}: ${error.message}` : String(error)}`, "");
        continue;
      }
    }
    await new Promise(resolve => setTimeout(resolve, 200));
    const snapshot = await renderer.app.inspect();
    const box = snapshot.nodes.find(node => node.id === idOf(name))!;
    await renderer.app.capture(path);
    const image = await readPngRgba(path);
    const scale = image.width / snapshot.width;
    const expected = rgbaOf(recordedImage);
    const maxDelta = spec?.maxDelta ?? 48;
    let different = 0;
    let worst = 0;
    const filtered = new Float64Array(W * H * 3);
    // Device pixels per canvas pixel: 1 unless the window's scale is not the one the box was sized for.
    const pitch = scale / dpr;
    for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
      // Box-filter the device pixels that cover this canvas pixel: at a fractional
      // pitch, point sampling would read a half-covered edge as all or nothing.
      const x0 = box.x * scale + x * pitch, x1 = x0 + pitch, y0 = box.y * scale + y * pitch, y1 = y0 + pitch;
      const sum = [0, 0, 0];
      let area = 0;
      for (let py = Math.floor(y0); py < Math.ceil(y1); py++) for (let px = Math.floor(x0); px < Math.ceil(x1); px++) {
        const weight = (Math.min(x1, px + 1) - Math.max(x0, px)) * (Math.min(y1, py + 1) - Math.max(y0, py));
        const t = (py * image.width + px) * 4;
        for (let k = 0; k < 3; k++) sum[k]! += image.rgba[t + k]! * weight;
        area += weight;
      }
      const e = (y * W + x) * 4;
      const actual = sum.map(v => v / area);
      for (let k = 0; k < 3; k++) filtered[(y * W + x) * 3 + k] = actual[k]!;
      const delta = Math.round(Math.max(...[0, 1, 2].map(k => Math.abs(actual[k]! - expected[e + k]!))));
      worst = Math.max(worst, delta);
      if (delta > maxDelta) { different++; if (process.env.CANVAS_DEBUG === name) console.log("diff", x, y, actual.map(Math.round), [0, 1, 2].map(k => expected[e + k])); }
    }
    const centroid = (get: (x: number, y: number) => number[]) => { let sx = 0, sy = 0, n = 0, minY = 1e9, maxY = 0, minX = 1e9, maxX = 0; for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) { const p = get(x, y); const ink = 765 - p[0]! - p[1]! - p[2]!; if (ink > 20) { sx += x * ink; sy += y * ink; n += ink; } if (ink > 150) { minY = Math.min(minY, y); maxY = Math.max(maxY, y); minX = Math.min(minX, x); maxX = Math.max(maxX, x); } } return [sx / n, sy / n, minX, maxX, minY, maxY].map(v => Math.round(v * 10) / 10); };
    const inkChromium = centroid((x, y) => [0, 1, 2].map(k => expected[(y * W + x) * 4 + k]!));
    // The same box-filtered pixels as above: point-sampling one device pixel per CSS
    // pixel at a fractional scale skips whole device columns and drifts the centre.
    const inkTarve = centroid((x, y) => [0, 1, 2].map(k => filtered[(y * W + x) * 3 + k]!));
    const drift = Math.hypot(inkChromium[0]! - inkTarve[0]!, inkChromium[1]! - inkTarve[1]!);
    if (process.env.CANVAS_DEBUG === name) console.log("chromium", inkChromium, "tarve", inkTarve);
    // Only anti-aliased edge pixels may differ.
    const ratio = different / (W * H);
    // The ink's centre of mass must agree within half a pixel, whatever the edges do.
    // At 1x the snap can still land half a device pixel off Chromium's unhinted baseline.
    const maxDrift = 0.5 + (snapsBaseline.has(name) ? (Number.isInteger(scale) ? 0.5 : 1 / scale) : 0);
    const bad = ratio > (spec?.tolerance ?? tolerance[name] ?? 0.005) || drift > maxDrift;
    const result = `${(ratio * 100).toFixed(2)}% of pixels differ (max channel delta ${worst}), ink centre ${drift.toFixed(2)}px apart`;
    const expectedValues = recorded.values?.[name];
    const valueProblem = expectedValues || returned.some(value => value !== null) ? valuesDiffer(returned, expectedValues ?? [], spec?.valueDelta) : undefined;
    report(bad || valueProblem ? [bad ? result : "", valueProblem ?? ""].filter(Boolean).join("; ") : undefined, result);
  }
  renderer.app.close();
  const pendingNote = pending.length + pendingPassing.length
    ? `; ${pending.length + pendingPassing.length} pending, ${pendingPassing.length} of them matching already${pendingPassing.length ? ` (${pendingPassing.join(", ")})` : ""}`
    : "";
  console.log(failures ? `${failures} drawings differ from Chromium${pendingNote}` : `[tarve canvas-parity] PASS (${passes} drawings match Chromium${pendingNote})`);
  return failures ? 1 : 0;
}

if ((process.argv[2] ?? "check") === "serve") {
  Bun.serve({ port: 4798, async fetch(request) {
    const path = new URL(request.url).pathname;
    if (path === "/image.png") return new Response(Bun.file(imageFile));
    if (path === "/detail.png") return new Response(Bun.file(detailFile));
    const rotated = path.match(/^\/exif-orientation-([1-8])\.jpg$/);
    if (rotated) return new Response(Bun.file(rotatedFile(rotated[1]!)));
    if (path === "/inter.ttf") return new Response(Bun.file(interFile));
    if (path === "/save") {
      const body = await request.json() as { error: string } | { userAgent: string; images: Record<string, number[]>; values: Record<string, unknown[]> };
      if ("error" in body) {
        console.error(`Chromium failed to draw, nothing saved:\n${body.error}`);
        return new Response("failed");
      }
      // A recorded reference stays (another Chromium antialiases edges a little differently) unless
      // `serve --all` re-records every drawing; drawings no longer in the harness drop out.
      type Fixture = { recordedWith: string | Record<string, string[]>; images: Record<string, number[] | string>; values?: Record<string, unknown[]> };
      const kept = !process.argv.includes("--all") && existsSync(fixture) ? JSON.parse(readFileSync(fixture, "utf8")) as Fixture : undefined;
      const agentOf = (old: Fixture, name: string) => typeof old.recordedWith === "string" ? old.recordedWith
        : Object.entries(old.recordedWith).find(([, names]) => names.includes(name))?.[0] ?? "unknown";
      const recordedWith: Record<string, string[]> = {};
      const images: Record<string, number[] | string> = {}, values: Record<string, unknown[]> = {};
      let added = 0;
      for (const [name, rgba] of Object.entries(body.images)) {
        const old = kept?.images[name] !== undefined ? kept : undefined;
        (recordedWith[old ? agentOf(old, name) : body.userAgent] ??= []).push(name);
        images[name] = old ? old.images[name]! : Buffer.from(Bun.gzipSync(Uint8Array.from(rgba))).toString("base64");
        const returned = old ? old.values?.[name] : body.values[name];
        if (returned) values[name] = returned;
        if (!old) added++;
      }
      writeFileSync(fixture, JSON.stringify({ recordedWith, width: W, height: H, images, values }));
      console.log(`saved ${added} new canvases from ${body.userAgent}, kept ${Object.keys(images).length - added} recorded before`);
      return new Response("ok");
    }
    return new Response(page(), { headers: { "content-type": "text/html" } });
  } });
  console.log("open http://localhost:4798");
} else {
  process.exit(await check());
}
