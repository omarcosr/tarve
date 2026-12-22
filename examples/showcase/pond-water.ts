// The pond: a height field stepped by the discrete wave equation at a fixed rate, and its shading
// into a small RGBA image the stage stretches over the whole window.

/** Steps of the simulation per second: waves cross the pond at about 0.7 cells per step. */
export const STEPS_PER_SECOND = 180;
/** Cells per step a wave travels (c² = 1/2 in the scheme below). */
export const WAVE_SPEED = Math.SQRT1_2;

export class Water {
  height: Float32Array;
  previous: Float32Array;
  private spare: Float32Array;
  /** Per cell damping: a little everywhere, more towards the edges so they swallow waves instead of echoing them. */
  private readonly damping: Float32Array;

  constructor(readonly cols: number, readonly rows: number) {
    const cells = cols * rows;
    this.height = new Float32Array(cells);
    this.previous = new Float32Array(cells);
    this.spare = new Float32Array(cells);
    this.damping = new Float32Array(cells);
    const border = 18;
    for (let y = 0; y < rows; y++) {
      for (let x = 0; x < cols; x++) {
        const edge = Math.min(x, y, cols - 1 - x, rows - 1 - y);
        const sponge = edge >= border ? 0 : ((border - edge) / border) ** 2;
        this.damping[y * cols + x] = 0.994 - sponge * 0.08;
      }
    }
  }

  reset(): void {
    this.height.fill(0);
    this.previous.fill(0);
    this.spare.fill(0);
  }

  step(): void {
    const { cols, rows, height, previous, damping } = this;
    const next = this.spare;
    for (let y = 1; y < rows - 1; y++) {
      let index = y * cols + 1;
      for (let x = 1; x < cols - 1; x++, index++) {
        next[index] = ((height[index - 1]! + height[index + 1]! + height[index - cols]! + height[index + cols]!) * 0.5 - previous[index]!) * damping[index]!;
      }
    }
    this.spare = previous;
    this.previous = height;
    this.height = next;
  }

  /** Adds `amount` times a gaussian bump of `radius` cells at a cell position: a push on the surface. */
  push(cx: number, cy: number, radius: number, amount: number): void {
    const reach = Math.ceil(radius * 3);
    const x0 = Math.max(1, Math.floor(cx - reach)), x1 = Math.min(this.cols - 2, Math.ceil(cx + reach));
    const y0 = Math.max(1, Math.floor(cy - reach)), y1 = Math.min(this.rows - 2, Math.ceil(cy + reach));
    const inverse = 1 / (2 * radius * radius);
    for (let y = y0; y <= y1; y++) {
      for (let x = x0; x <= x1; x++) {
        const dx = x - cx, dy = y - cy;
        this.height[y * this.cols + x]! += amount * Math.exp(-(dx * dx + dy * dy) * inverse);
      }
    }
  }

  /**
   * A ring of `radius` cells that is already moving towards its centre: the previous step holds it
   * one step further out, so the wave equation carries it inwards.
   */
  inwardRing(cx: number, cy: number, radius: number, width: number, amount: number): void {
    const reach = radius + width * 3 + 2;
    const x0 = Math.max(1, Math.floor(cx - reach)), x1 = Math.min(this.cols - 2, Math.ceil(cx + reach));
    const y0 = Math.max(1, Math.floor(cy - reach)), y1 = Math.min(this.rows - 2, Math.ceil(cy + reach));
    const inverse = 1 / (2 * width * width);
    for (let y = y0; y <= y1; y++) {
      for (let x = x0; x <= x1; x++) {
        const r = Math.hypot(x - cx, y - cy);
        const now = r - radius, before = r - radius - WAVE_SPEED;
        const index = y * this.cols + x;
        this.height[index]! += amount * Math.exp(-now * now * inverse);
        this.previous[index]! += amount * Math.exp(-before * before * inverse);
      }
    }
  }

  /** The height at a cell position, bilinear. */
  sample(cx: number, cy: number): number {
    const x = Math.max(0, Math.min(this.cols - 1.001, cx)), y = Math.max(0, Math.min(this.rows - 1.001, cy));
    const ix = Math.floor(x), iy = Math.floor(y), fx = x - ix, fy = y - iy;
    const index = iy * this.cols + ix, h = this.height;
    const top = h[index]! + (h[index + 1]! - h[index]!) * fx;
    const bottom = h[index + this.cols]! + (h[index + this.cols + 1]! - h[index + this.cols]!) * fx;
    return top + (bottom - top) * fy;
  }
}

interface Wave { kx: number; ky: number; omega: number; phase: number; amplitude: number }

/** The calm swell under everything: three long waves whose periods divide the loop, so it repeats with it. */
export class Swell {
  private readonly waves: readonly Wave[];
  /** Per cell slope of the whole swell, filled by `field`. */
  private gx = new Float32Array(0);
  private gy = new Float32Array(0);

  constructor(loop: number) {
    const turn = (2 * Math.PI) / loop;
    this.waves = [
      { kx: 0.045, ky: 0.028, omega: turn * 2, phase: 0.4, amplitude: 0.34 },
      { kx: -0.03, ky: 0.05, omega: turn * 3, phase: 2.1, amplitude: 0.22 },
      { kx: 0.07, ky: -0.04, omega: turn * 4, phase: 4.0, amplitude: 0.12 },
    ];
  }

  /** Height and slope (per cell) at a cell position. */
  at(cx: number, cy: number, time: number, out: { h: number; gx: number; gy: number }): void {
    let h = 0, gx = 0, gy = 0;
    for (const wave of this.waves) {
      const angle = wave.kx * cx + wave.ky * cy - wave.omega * time + wave.phase;
      h += Math.sin(angle) * wave.amplitude;
      const slope = Math.cos(angle) * wave.amplitude;
      gx += slope * wave.kx;
      gy += slope * wave.ky;
    }
    out.h = h; out.gx = gx; out.gy = gy;
  }

  /** The slope at every cell of a cols×rows grid; each wave's angle splits into a column and a row part. */
  field(time: number, cols: number, rows: number): { gx: Float32Array; gy: Float32Array } {
    if (this.gx.length !== cols * rows) {
      this.gx = new Float32Array(cols * rows);
      this.gy = new Float32Array(cols * rows);
    }
    this.gx.fill(0);
    this.gy.fill(0);
    for (const wave of this.waves) {
      const columnCos = new Float32Array(cols), columnSin = new Float32Array(cols);
      for (let x = 0; x < cols; x++) { columnCos[x] = Math.cos(wave.kx * x); columnSin[x] = Math.sin(wave.kx * x); }
      for (let y = 0; y < rows; y++) {
        const row = wave.ky * y - wave.omega * time + wave.phase;
        const rowCos = Math.cos(row) * wave.amplitude, rowSin = Math.sin(row) * wave.amplitude;
        for (let x = 0, index = y * cols; x < cols; x++, index++) {
          const slope = columnCos[x]! * rowCos - columnSin[x]! * rowSin;
          this.gx[index]! += slope * wave.kx;
          this.gy[index]! += slope * wave.ky;
        }
      }
    }
    return { gx: this.gx, gy: this.gy };
  }
}

/**
 * Shades the height field into `pixels` (cols×rows RGBA): a dark lake lit from the upper left,
 * its slopes catching a warm highlight, tinted towards `tint` by `tintAmount`.
 */
export function shade(water: Water, swell: Swell, time: number, pixels: Uint8ClampedArray, tint: readonly [number, number, number], tintAmount: number): void {
  const { cols, rows, height } = water;
  // Towards the light: up and to the left, and a little out of the screen.
  const lx = -0.42, ly = -0.55, lz = 0.72;
  const hl = Math.hypot(lx, ly, lz + 1);
  const halfX = lx / hl, halfY = ly / hl, halfZ = (lz + 1) / hl;
  const steep = 5.5;
  const field = swell.field(time, cols, rows);
  for (let y = 0; y < rows; y++) {
    const depth = y / (rows - 1);
    // The far water mirrors a faint sky; the near water is deep ink.
    const baseR = 17 - depth * 9, baseG = 30 - depth * 15, baseB = 38 - depth * 17;
    const r0 = baseR + (tint[0] * 0.16 - baseR * 0.2) * tintAmount;
    const g0 = baseG + (tint[1] * 0.16 - baseG * 0.2) * tintAmount;
    const b0 = baseB + (tint[2] * 0.16 - baseB * 0.2) * tintAmount;
    for (let x = 0; x < cols; x++) {
      const index = y * cols + x;
      const centre = height[index]!;
      const left = x > 0 ? height[index - 1]! : centre, right = x < cols - 1 ? height[index + 1]! : centre;
      const up = y > 0 ? height[index - cols]! : centre, down = y < rows - 1 ? height[index + cols]! : centre;
      const gx = (right - left) * 0.5 + field.gx[index]! * 1.6, gy = (down - up) * 0.5 + field.gy[index]! * 1.6;
      const nx = -gx * steep, ny = -gy * steep;
      const inverse = 1 / Math.sqrt(nx * nx + ny * ny + 1);
      const facing = (nx * lx + ny * ly + lz) * inverse;
      const half = Math.max(0, (nx * halfX + ny * halfY + halfZ) * inverse);
      // half^48, by squaring.
      const h2 = half * half, h4 = h2 * h2, h8 = h4 * h4, h16 = h8 * h8, h32 = h16 * h16;
      const specular = h32 * h16;
      // Where the surface curves into a trough the light gathers, as caustics do.
      const curve = Math.max(0, left + right + up + down - 4 * centre) * 12;
      const light = 0.62 + facing * 0.42 + curve;
      const across = x / (cols - 1) - 0.5;
      const vignette = 1 - across * across * 0.9;
      const out = index * 4;
      pixels[out] = (r0 * light + specular * 242 + curve * 22) * vignette;
      pixels[out + 1] = (g0 * light + specular * 224 + curve * 20) * vignette;
      pixels[out + 2] = (b0 * light + specular * 195 + curve * 16) * vignette;
      pixels[out + 3] = 255;
    }
  }
}
