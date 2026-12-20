// Draws frames on a canvas: only the rows a frame holds, after moving the rows already drawn
// by its `shift`. Everything is in the bitmap's pixels, each row a band `cell.height` high.
import type { CanvasRenderingContext2D } from "@tarve/core";
import {
  RUN_BOLD, RUN_CELL, RUN_CURSOR_BEAM, RUN_CURSOR_HOLLOW, RUN_CURSOR_UNDERLINE, RUN_DASHED_UNDERLINE, RUN_DOTTED_UNDERLINE,
  RUN_DOUBLE_UNDERLINE, RUN_ITALIC, RUN_LINK, RUN_STRIKEOUT, RUN_UNDERCURL, RUN_UNDERLINE, cssColor, type Frame, type FrameRun,
} from "./frame";

/** A cell in bitmap pixels: its size and the text baseline from its top. */
export interface CellMetrics { width: number; height: number; baseline: number; fontSize: number }

/** Measures a cell of `family` at `fontSize` bitmap pixels, `lineHeight` times the font size high at least. */
export function measureCell(context: CanvasRenderingContext2D, family: string, fontSize: number, lineHeight: number): CellMetrics {
  context.font = `${fontSize}px ${family}`;
  const metrics = context.measureText("M");
  const ascent = metrics.fontBoundingBoxAscent, descent = metrics.fontBoundingBoxDescent;
  const height = Math.max(1, Math.ceil(Math.max(fontSize * lineHeight, ascent + descent)));
  return { width: Math.max(1, metrics.width), height, baseline: Math.round((height - ascent - descent) / 2 + ascent), fontSize };
}

const UNDERLINES = RUN_UNDERLINE | RUN_DOUBLE_UNDERLINE | RUN_UNDERCURL | RUN_DOTTED_UNDERLINE | RUN_DASHED_UNDERLINE | RUN_LINK;

export class Painter {
  #colours = new Map<number, string>();
  #fonts: string[];

  constructor(readonly cell: CellMetrics, family: string) {
    const size = `${cell.fontSize}px ${family}`;
    // By RUN_BOLD | RUN_ITALIC.
    this.#fonts = [size, `bold ${size}`, `italic ${size}`, `italic bold ${size}`];
  }

  #colour(rgba: number): string {
    let colour = this.#colours.get(rgba);
    if (colour === undefined) this.#colours.set(rgba, colour = cssColor(rgba));
    return colour;
  }

  /** Draws `frame` on `context`'s `width` × `height` bitmap. */
  paint(context: CanvasRenderingContext2D, frame: Frame, width: number, height: number): void {
    const { height: rowHeight } = this.cell;
    context.imageSmoothingEnabled = false;
    if (frame.full) {
      context.fillStyle = this.#colour(frame.background);
      context.fillRect(0, 0, width, height);
    } else if (frame.shift !== 0) {
      // The rows still on screen move as one block; the frame holds the rows that came in.
      const moved = (frame.rows - Math.abs(frame.shift)) * rowHeight;
      if (moved > 0) {
        const from = frame.shift > 0 ? frame.shift * rowHeight : 0, to = frame.shift > 0 ? 0 : -frame.shift * rowHeight;
        context.drawImage(context.canvas!, 0, from, width, moved, 0, to, width, moved);
      }
    }
    for (const { row, runs } of frame.changed) this.#row(context, row * rowHeight, runs, width, frame.background);
  }

  #x(col: number): number {
    return Math.round(col * this.cell.width);
  }

  #row(context: CanvasRenderingContext2D, top: number, runs: readonly FrameRun[], width: number, background: number): void {
    const { height, baseline } = this.cell;
    context.save();
    context.beginPath();
    context.rect(0, top, width, height);
    context.clip();
    let end = 0;
    for (const run of runs) {
      const left = this.#x(run.col), right = this.#x(run.col + run.width);
      context.fillStyle = this.#colour(run.bg);
      context.fillRect(left, top, right - left, height);
      end = right;
    }
    if (end < width) {
      context.fillStyle = this.#colour(background);
      context.fillRect(end, top, width - end, height);
    }
    for (const run of runs) {
      const left = this.#x(run.col), right = this.#x(run.col + run.width);
      if (run.text) {
        context.font = this.#fonts[run.flags & (RUN_BOLD | RUN_ITALIC)]!;
        context.fillStyle = this.#colour(run.fg);
        if (run.flags & RUN_CELL) {
          context.textAlign = "center";
          context.fillText(run.text, (left + right) / 2, top + baseline);
        } else {
          context.textAlign = "left";
          context.fillText(run.text, left, top + baseline);
        }
      }
      if (run.flags & (UNDERLINES | RUN_STRIKEOUT)) this.#decorate(context, run, left, right, top);
      if (run.flags & (RUN_CURSOR_BEAM | RUN_CURSOR_UNDERLINE | RUN_CURSOR_HOLLOW)) this.#cursor(context, run, left, right, top);
    }
    context.restore();
  }

  #decorate(context: CanvasRenderingContext2D, run: FrameRun, left: number, right: number, top: number): void {
    const { height, baseline, fontSize } = this.cell;
    const thickness = Math.max(1, Math.round(fontSize / 14));
    const colour = this.#colour(run.deco || run.fg);
    const under = Math.min(top + height - thickness, top + baseline + thickness);
    context.fillStyle = colour;
    context.strokeStyle = colour;
    context.lineWidth = thickness;
    const flags = run.flags;
    if (flags & RUN_UNDERLINE) context.fillRect(left, under, right - left, thickness);
    if (flags & RUN_DOUBLE_UNDERLINE) {
      context.fillRect(left, under - thickness, right - left, thickness);
      context.fillRect(left, Math.min(top + height - thickness, under + thickness), right - left, thickness);
    }
    if (flags & (RUN_DOTTED_UNDERLINE | RUN_DASHED_UNDERLINE | RUN_LINK) && !(flags & (RUN_UNDERLINE | RUN_DOUBLE_UNDERLINE | RUN_UNDERCURL))) {
      context.setLineDash(flags & RUN_DASHED_UNDERLINE ? [thickness * 4, thickness * 2] : [thickness, thickness * 2]);
      context.beginPath();
      context.moveTo(left, under + thickness / 2);
      context.lineTo(right, under + thickness / 2);
      context.stroke();
      context.setLineDash([]);
    }
    if (flags & RUN_UNDERCURL) {
      const wave = Math.max(2, thickness * 2), step = this.cell.width / 2;
      context.beginPath();
      context.moveTo(left, under);
      for (let x = left, up = true; x < right; x += step, up = !up) context.quadraticCurveTo(x + step / 2, up ? under - wave : under + wave, x + step, under);
      context.stroke();
    }
    if (flags & RUN_STRIKEOUT) context.fillRect(left, top + Math.round(baseline * 0.65), right - left, thickness);
  }

  #cursor(context: CanvasRenderingContext2D, run: FrameRun, left: number, right: number, top: number): void {
    const { height, fontSize } = this.cell;
    const thickness = Math.max(1, Math.round(fontSize / 8));
    context.fillStyle = this.#colour(run.deco);
    // The cursor marks the run's first cell (the cursor's).
    const cellRight = run.flags & RUN_CELL ? right : this.#x(run.col + 1);
    if (run.flags & RUN_CURSOR_BEAM) context.fillRect(left, top, thickness, height);
    else if (run.flags & RUN_CURSOR_UNDERLINE) context.fillRect(left, top + height - thickness, cellRight - left, thickness);
    else {
      context.strokeStyle = this.#colour(run.deco);
      context.lineWidth = 1;
      context.strokeRect(left + 0.5, top + 0.5, cellRight - left - 1, height - 1);
    }
  }
}
