// The drawings tests/canvas_parity.rs makes with tarve's Rust canvas, made with @tarve/core's
// OffscreenCanvas: each scene's pixels go to `<out>/<scene>.rgba` (`bun canvas_parity.ts <out>`,
// TARVE_NATIVE naming the native library built from the same sources).
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { CanvasRenderingContext2D, ImageData, OffscreenCanvas, createImageBitmap } from "../../../packages/core/src/canvas";
import { Path2D } from "../../../packages/core/src/canvas-path";

const W = 80, H = 60;

const scenes: Record<string, (ctx: CanvasRenderingContext2D) => void | Promise<void>> = {
  rects(ctx) {
    ctx.fillStyle = "#3366cc"; ctx.fillRect(4, 4, 40, 30);
    ctx.globalAlpha = 0.5; ctx.fillStyle = "rgb(200, 40, 40)"; ctx.fillRect(20, 15, 50, 35);
    ctx.globalAlpha = 1; ctx.lineWidth = 3; ctx.strokeStyle = "green"; ctx.strokeRect(10.5, 10.5, 55, 40);
    ctx.clearRect(30, 20, 12, 10);
  },
  paths(ctx) {
    ctx.beginPath(); ctx.moveTo(5, 5); ctx.lineTo(70, 10); ctx.quadraticCurveTo(75, 50, 40, 55); ctx.bezierCurveTo(20, 60, 0, 30, 15, 20); ctx.closePath();
    ctx.moveTo(30, 20); ctx.lineTo(50, 20); ctx.lineTo(40, 40); ctx.closePath();
    ctx.fillStyle = "orange"; ctx.fill("evenodd");
    ctx.lineJoin = "round"; ctx.lineCap = "square"; ctx.lineWidth = 4; ctx.strokeStyle = "rgba(0, 0, 128, 0.7)"; ctx.stroke();
    ctx.beginPath(); ctx.moveTo(10, 50); ctx.lineTo(40, 30); ctx.lineTo(70, 50);
    ctx.lineJoin = "miter"; ctx.miterLimit = 2; ctx.lineWidth = 6; ctx.strokeStyle = "purple"; ctx.stroke();
  },
  arcs(ctx) {
    ctx.beginPath(); ctx.arc(20, 20, 15, 0, Math.PI * 1.5); ctx.fillStyle = "teal"; ctx.fill();
    ctx.beginPath(); ctx.moveTo(40, 10); ctx.arcTo(75, 10, 75, 50, 12); ctx.lineTo(75, 55); ctx.lineWidth = 2; ctx.strokeStyle = "black"; ctx.stroke();
    ctx.beginPath(); ctx.ellipse(40, 42, 20, 9, Math.PI / 6, 0, Math.PI * 2); ctx.fillStyle = "rgba(255, 0, 128, 0.6)"; ctx.fill();
    ctx.beginPath(); ctx.roundRect(5, 38, 25, 18, [6, 2, 8, 4]); ctx.strokeStyle = "navy"; ctx.stroke();
    ctx.beginPath(); ctx.arc(60, 25, 8, 1, 4, true); ctx.stroke();
  },
  transforms(ctx) {
    ctx.save(); ctx.translate(40, 30); ctx.rotate(0.5); ctx.scale(1.5, 0.75); ctx.fillStyle = "crimson"; ctx.fillRect(-15, -10, 30, 20); ctx.restore();
    ctx.setTransform(1, 0.2, -0.3, 1, 10, 5); ctx.strokeStyle = "blue"; ctx.lineWidth = 2; ctx.strokeRect(5, 5, 20, 15);
    ctx.resetTransform(); ctx.transform(0.8, 0, 0, 0.8, 50, 35); ctx.beginPath(); ctx.arc(10, 10, 9, 0, Math.PI * 2); ctx.fillStyle = "gold"; ctx.fill();
  },
  gradients(ctx) {
    const linear = ctx.createLinearGradient(0, 0, 80, 0);
    linear.addColorStop(0, "red"); linear.addColorStop(0.5, "yellow"); linear.addColorStop(1, "blue");
    ctx.fillStyle = linear; ctx.fillRect(0, 0, 80, 20);
    const radial = ctx.createRadialGradient(20, 40, 2, 25, 40, 18);
    radial.addColorStop(0, "white"); radial.addColorStop(1, "rgba(0, 128, 0, 0)");
    ctx.fillStyle = radial; ctx.fillRect(0, 20, 40, 40);
    const conic = ctx.createConicGradient(0.3, 60, 40);
    conic.addColorStop(0, "#f0f"); conic.addColorStop(0.25, "#0ff"); conic.addColorStop(1, "#f0f");
    ctx.fillStyle = conic; ctx.beginPath(); ctx.arc(60, 40, 18, 0, Math.PI * 2); ctx.fill();
    ctx.strokeStyle = linear; ctx.lineWidth = 3; ctx.globalAlpha = 0.7; ctx.strokeRect(3, 23, 74, 34);
  },
  pattern(ctx) {
    const tile = new OffscreenCanvas(8, 8);
    const t = tile.getContext("2d");
    t.fillStyle = "#222"; t.fillRect(0, 0, 8, 8); t.fillStyle = "#e0c040"; t.fillRect(0, 0, 4, 4); t.fillRect(4, 4, 4, 4);
    ctx.fillStyle = ctx.createPattern(tile, "repeat")!; ctx.fillRect(0, 0, 40, 60);
    const once = ctx.createPattern(tile, "no-repeat")!;
    once.setTransform({ a: 2, b: 0, c: 0, d: 2, e: 50, f: 10 });
    ctx.fillStyle = once; ctx.fillRect(40, 0, 40, 60);
    ctx.imageSmoothingEnabled = false;
    const across = ctx.createPattern(tile, "repeat-x")!;
    across.setTransform({ a: 1.5, b: 0.5, c: 0, d: 1.5, e: 0, f: 40 });
    ctx.strokeStyle = across; ctx.lineWidth = 6; ctx.strokeRect(10, 35, 60, 15);
    ctx.font = "bold 16px sans-serif"; ctx.fillStyle = across; ctx.fillText("Pat", 44, 30);
  },
  text(ctx) {
    ctx.font = "bold 14px sans-serif"; ctx.fillStyle = "black"; ctx.fillText("Tarve 2D", 4, 16);
    ctx.font = "italic 11px serif"; ctx.textAlign = "center"; ctx.textBaseline = "middle"; ctx.fillStyle = "#c03"; ctx.fillText("centred\ttab", 40, 30);
    ctx.textAlign = "right"; ctx.textBaseline = "bottom"; ctx.letterSpacing = "1.5px"; ctx.strokeStyle = "blue"; ctx.lineWidth = 0.8;
    ctx.font = "16px monospace"; ctx.strokeText("stroke", 78, 50);
    ctx.textAlign = "start"; ctx.direction = "rtl"; ctx.letterSpacing = "0px"; ctx.wordSpacing = "0.3em"; ctx.font = "10px sans-serif";
    ctx.fillText("squeezed text here", 76, 58, 40);
  },
  images(ctx) {
    const source = new OffscreenCanvas(16, 12);
    const s = source.getContext("2d");
    s.fillStyle = "#08f"; s.fillRect(0, 0, 16, 12); s.fillStyle = "#f80"; s.beginPath(); s.arc(8, 6, 5, 0, Math.PI * 2); s.fill();
    ctx.drawImage(source, 2, 2);
    ctx.drawImage(source, 20, 2, 32, 24);
    ctx.imageSmoothingEnabled = false; ctx.drawImage(source, 4, 3, 8, 6, 56, 2, 22, 18);
    ctx.imageSmoothingEnabled = true; ctx.imageSmoothingQuality = "high"; ctx.globalAlpha = 0.6; ctx.drawImage(source, 2, 30, 40, 28);
    const bitmap = source.transferToImageBitmap();
    ctx.globalAlpha = 1; ctx.drawImage(bitmap, 50, 36, 24, 18);
    s.fillStyle = "#0a0"; s.fillRect(0, 0, 6, 6);
    ctx.drawImage(source, 44, 28);
  },
  pixels(ctx) {
    ctx.fillStyle = "#555"; ctx.fillRect(0, 0, 80, 60);
    const data = ctx.createImageData(20, 10);
    for (let i = 0; i < data.data.length; i += 4) {
      data.data[i] = (i * 7) & 255; data.data[i + 1] = (i * 3) & 255; data.data[i + 2] = 200; data.data[i + 3] = (i >> 2) % 2 ? 255 : 128;
    }
    ctx.putImageData(data, 5, 5);
    ctx.putImageData(data, 40, 30, 4, 2, 10, 6);
    ctx.putImageData(data, -5, 50);
    ctx.putImageData(ctx.getImageData(5, 5, 20, 10), 55, 8);
  },
  shadows(ctx) {
    ctx.shadowColor = "rgba(0, 0, 0, 0.6)"; ctx.shadowBlur = 6; ctx.shadowOffsetX = 4; ctx.shadowOffsetY = 3;
    ctx.fillStyle = "#4a4"; ctx.fillRect(8, 8, 30, 20);
    ctx.shadowColor = "red"; ctx.shadowBlur = 0; ctx.shadowOffsetX = -3;
    ctx.lineWidth = 3; ctx.strokeStyle = "#44a"; ctx.beginPath(); ctx.arc(58, 36, 14, 0, Math.PI * 2); ctx.stroke();
  },
  filters(ctx) {
    ctx.filter = "blur(2px)"; ctx.fillStyle = "#e33"; ctx.fillRect(5, 5, 25, 20);
    ctx.filter = "grayscale(100%) brightness(1.2)"; ctx.fillStyle = "#3a3"; ctx.fillRect(40, 5, 30, 20);
    ctx.filter = "drop-shadow(3px 2px 2px rgba(0,0,255,0.8))"; ctx.fillStyle = "#fc0"; ctx.beginPath(); ctx.arc(25, 42, 12, 0, Math.PI * 2); ctx.fill();
    ctx.filter = "invert(0.8) hue-rotate(90deg)"; ctx.fillStyle = "#08c"; ctx.fillRect(48, 32, 24, 22);
  },
  composite(ctx) {
    ctx.fillStyle = "#c33"; ctx.fillRect(5, 5, 40, 30);
    ctx.globalCompositeOperation = "multiply"; ctx.fillStyle = "#3c3"; ctx.fillRect(20, 15, 40, 30);
    ctx.globalCompositeOperation = "destination-out"; ctx.beginPath(); ctx.arc(30, 25, 8, 0, Math.PI * 2); ctx.fill();
    ctx.globalCompositeOperation = "xor"; ctx.fillStyle = "#33c"; ctx.fillRect(40, 30, 35, 25);
    ctx.globalCompositeOperation = "destination-over"; ctx.fillStyle = "#eee"; ctx.fillRect(0, 0, 80, 60);
  },
  clip(ctx) {
    ctx.save(); ctx.beginPath(); ctx.arc(40, 30, 25, 0, Math.PI * 2); ctx.clip();
    ctx.fillStyle = "#39f"; ctx.fillRect(0, 0, 80, 60);
    ctx.save(); ctx.beginPath(); ctx.rect(30, 0, 50, 40); ctx.clip("evenodd");
    ctx.fillStyle = "#f93"; ctx.fillRect(0, 0, 80, 60); ctx.clearRect(45, 15, 10, 10); ctx.restore();
    ctx.fillStyle = "rgba(0,0,0,0.4)"; ctx.fillRect(0, 40, 80, 20); ctx.restore();
    ctx.strokeStyle = "black"; ctx.strokeRect(2.5, 2.5, 20, 20);
  },
  dashes(ctx) {
    ctx.lineWidth = 3; ctx.strokeStyle = "#333"; ctx.setLineDash([6, 3]); ctx.strokeRect(5, 5, 70, 20);
    ctx.setLineDash([4, 2, 1]); ctx.lineDashOffset = 3; ctx.lineCap = "round";
    ctx.beginPath(); ctx.moveTo(5, 40); ctx.bezierCurveTo(25, 20, 55, 60, 75, 35); ctx.stroke();
  },
  path2d(ctx) {
    const heart = new Path2D("M 20 15 C 20 10 10 8 10 16 C 10 22 20 28 20 30 C 20 28 30 22 30 16 C 30 8 20 10 20 15 Z");
    ctx.fillStyle = "#d22"; ctx.fill(heart);
    const path = new Path2D();
    path.addPath(heart, { a: 1.2, b: 0, c: 0, d: 1.2, e: 35, f: 5 }); path.rect(5, 40, 30, 15);
    ctx.lineWidth = 2; ctx.strokeStyle = "#222"; ctx.stroke(path);
    ctx.save(); ctx.translate(40, 25); ctx.clip(heart); ctx.fillStyle = "#2a2"; ctx.fillRect(0, 0, 40, 35); ctx.restore();
  },
  restart(ctx) {
    ctx.fillStyle = "#a33"; ctx.beginPath(); ctx.arc(30, 30, 20, 0, Math.PI * 2); ctx.fill();
    ctx.fillStyle = "#fff"; ctx.fillRect(-5, -5, 100, 100);
    ctx.fillStyle = "#33a"; ctx.fillRect(10, 10, 20, 20);
    ctx.clearRect(0, 0, 80, 60);
    ctx.fillStyle = "#3a3"; ctx.fillRect(40, 20, 30, 30);
  },
  async bitmaps(ctx) {
    const data = new ImageData(12, 8);
    for (let i = 0; i < data.data.length; i += 4) {
      data.data[i] = (i * 5) & 255; data.data[i + 1] = 255 - ((i * 2) & 255); data.data[i + 2] = (i * 11) & 255; data.data[i + 3] = i % 3 ? 255 : 90;
    }
    const resized = await createImageBitmap(data, { resizeWidth: 30, resizeHeight: 20, imageOrientation: "flipY", resizeQuality: "high" });
    ctx.drawImage(resized, 5, 5);
    const cropped = await createImageBitmap(data, 2, 1, 8, 6, { premultiplyAlpha: "none" });
    ctx.drawImage(cropped, 45, 10, 30, 30);
  },
};

const out = process.argv[2]!;
for (const [name, draw] of Object.entries(scenes)) {
  const canvas = new OffscreenCanvas(W, H);
  const ctx = canvas.getContext("2d");
  await draw(ctx);
  const pixels = ctx.getImageData(0, 0, W, H).data;
  writeFileSync(join(out, `${name}.rgba`), pixels);
}
const opaque = new OffscreenCanvas(W, H);
const ctx = opaque.getContext("2d", { alpha: false });
ctx.fillStyle = "rgba(255, 0, 0, 0.5)"; ctx.fillRect(10, 10, 40, 30); ctx.clearRect(20, 20, 10, 10);
writeFileSync(join(out, "opaque.rgba"), ctx.getImageData(0, 0, W, H).data);
