/**
 * Paths for `<canvas>`'s 2D context: HTML's CanvasPath methods, which the context's current path
 * and `Path2D` share, and the hit tests `isPointInPath` and `isPointInStroke` make on them. A path
 * is words as the context's list holds them (native/src/canvas.rs): verbs, each followed by its
 * points.
 */

export type Matrix = [number, number, number, number, number, number];
export type CanvasFillRule = "nonzero" | "evenodd";
export const MOVE = 0, LINE = 1, QUAD = 2, CUBIC = 3, CLOSE = 4;
/** How many points follow each verb. */
const POINTS = [1, 1, 2, 3, 0];
const IDENTITY: Matrix = [1, 0, 0, 1, 0, 0];

/** A growable run of 32-bit words, read as u32 or f32. */
export class Words {
  u32: Uint32Array;
  f32: Float32Array;
  length = 0;
  constructor(capacity: number) {
    this.u32 = new Uint32Array(capacity);
    this.f32 = new Float32Array(this.u32.buffer);
  }
  ensure(count: number): void {
    if (this.length + count <= this.u32.length) return;
    const next = new Uint32Array(Math.max(this.length + count, this.u32.length * 2));
    next.set(this.u32.subarray(0, this.length));
    this.u32 = next;
    this.f32 = new Float32Array(next.buffer);
  }
}

/** A `CanvasFillRule` as the list writes it: 0 nonzero, 1 evenodd. */
export function fillRule(rule: unknown): number {
  const value = rule === undefined ? "nonzero" : String(rule);
  if (value === "nonzero") return 0;
  if (value === "evenodd") return 1;
  throw new TypeError(`${JSON.stringify(value)} is not a fill rule: "nonzero" or "evenodd"`);
}

/** A `DOMMatrix2DInit`, as `addPath` takes its transform. */
export interface MatrixInit {
  a?: number; b?: number; c?: number; d?: number; e?: number; f?: number;
  m11?: number; m12?: number; m21?: number; m22?: number; m41?: number; m42?: number;
}

/** The matrix a `DOMMatrix2DInit` describes (its members, or their m-aliases, which must agree). */
function matrixOf(init: MatrixInit = {}): Matrix {
  const member = (short: number | undefined, long: number | undefined, fallback: number): number => {
    if (short !== undefined && long !== undefined && !(short === long || (Number.isNaN(short) && Number.isNaN(long)))) {
      throw new TypeError("The matrix's members and their m-aliases differ");
    }
    return Number(long ?? short ?? fallback);
  };
  return [member(init.a, init.m11, 1), member(init.b, init.m12, 0), member(init.c, init.m21, 0),
    member(init.d, init.m22, 1), member(init.e, init.m41, 0), member(init.f, init.m42, 0)];
}

/** The matrix's inverse, undefined when it flattens the plane. */
export function invert([a, b, c, d, e, f]: Matrix): Matrix | undefined {
  const det = a * d - b * c;
  if (det === 0 || !Number.isFinite(det)) return undefined;
  return [d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det];
}

/** Appends `words` to `out` with each point through `m`. */
export function appendPlaced(words: Words, m: Matrix, out: Words): Words {
  const count = words.length;
  out.ensure(count);
  const [a, b, c, d, e, f] = m, from = words.f32, verbs = words.u32, u32 = out.u32, f32 = out.f32, base = out.length;
  for (let at = 0; at < count;) {
    const verb = verbs[at]!;
    u32[base + at++] = verb;
    for (let point = POINTS[verb]!; point > 0; point--, at += 2) {
      const x = from[at]!, y = from[at + 1]!;
      f32[base + at] = a * x + c * y + e;
      f32[base + at + 1] = b * x + d * y + f;
    }
  }
  out.length = base + count;
  return out;
}

/**
 * HTML's CanvasPath: the path methods of the context (its current path, in canvas space) and of
 * `Path2D` (in its own space). Points go through `pathMatrix()` as they are added.
 */
export abstract class CanvasPath {
  /** The path's verbs and points. */
  protected path = new Words(256);
  /** The point a subpath starts at and the point it is at; `pending`: a moveTo not written yet. */
  protected startX = 0; protected startY = 0;
  protected currentX = 0; protected currentY = 0;
  protected hasCurrent = false;
  protected pending = false;

  /** What points go through as they are added. */
  protected pathMatrix(): Matrix { return IDENTITY; }
  /** A path's words: what a context draws of a `Path2D`. */
  protected static wordsOf(path: CanvasPath): Words { return path.path; }

  moveTo(x: number, y: number): void {
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    const [a, b, c, d, e, f] = this.pathMatrix();
    this.startX = this.currentX = a * x + c * y + e;
    this.startY = this.currentY = b * x + d * y + f;
    this.hasCurrent = true;
    this.pending = true;
  }
  /** Writes a verb and room for `points` points, after the subpath's moveTo when it is pending. */
  private verb(verb: number, points: number): number {
    const path = this.path;
    path.ensure(4 + points * 2);
    if (this.pending) {
      path.u32[path.length] = MOVE;
      path.f32[path.length + 1] = this.startX;
      path.f32[path.length + 2] = this.startY;
      path.length += 3;
      this.pending = false;
    }
    path.u32[path.length] = verb;
    const at = path.length + 1;
    path.length = at + points * 2;
    return at;
  }
  lineTo(x: number, y: number): void {
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    if (!this.hasCurrent) return this.moveTo(x, y);
    const [a, b, c, d, e, f] = this.pathMatrix();
    const px = a * x + c * y + e, py = b * x + d * y + f;
    const at = this.verb(LINE, 1), f32 = this.path.f32;
    f32[at] = px; f32[at + 1] = py;
    this.currentX = px; this.currentY = py;
  }
  closePath(): void {
    if (!this.hasCurrent || this.pending) return;
    this.verb(CLOSE, 0);
    // A new subpath starts where this one did.
    this.currentX = this.startX; this.currentY = this.startY;
    this.pending = true;
  }
  quadraticCurveTo(cx: number, cy: number, x: number, y: number): void {
    if (![cx, cy, x, y].every(Number.isFinite)) return;
    if (!this.hasCurrent) this.moveTo(cx, cy);
    const [a, b, c, d, e, f] = this.pathMatrix();
    const at = this.verb(QUAD, 2), f32 = this.path.f32;
    f32[at] = a * cx + c * cy + e; f32[at + 1] = b * cx + d * cy + f;
    this.currentX = f32[at + 2] = a * x + c * y + e; this.currentY = f32[at + 3] = b * x + d * y + f;
  }
  bezierCurveTo(c1x: number, c1y: number, c2x: number, c2y: number, x: number, y: number): void {
    if (![c1x, c1y, c2x, c2y, x, y].every(Number.isFinite)) return;
    if (!this.hasCurrent) this.moveTo(c1x, c1y);
    const [a, b, c, d, e, f] = this.pathMatrix();
    const at = this.verb(CUBIC, 3), f32 = this.path.f32;
    f32[at] = a * c1x + c * c1y + e; f32[at + 1] = b * c1x + d * c1y + f;
    f32[at + 2] = a * c2x + c * c2y + e; f32[at + 3] = b * c2x + d * c2y + f;
    this.currentX = f32[at + 4] = a * x + c * y + e; this.currentY = f32[at + 5] = b * x + d * y + f;
  }
  rect(x: number, y: number, w: number, h: number): void {
    if (![x, y, w, h].every(Number.isFinite)) return;
    this.moveTo(x, y); this.lineTo(x + w, y); this.lineTo(x + w, y + h); this.lineTo(x, y + h); this.closePath();
  }
  /**
   * A rect with rounded corners: `radii` (a number or `{ x, y }` for elliptical corners) as CSS
   * `border-radius` lists them, 1 to 4, scaled down where they would overlap. A negative width or
   * height mirrors the rect, its radii with it (the first is at (x, y)), and the way it winds; the
   * next subpath starts at its top left corner, as Chromium starts it.
   */
  roundRect(x: number, y: number, w: number, h: number, radii: number | RoundRectRadius | (number | RoundRectRadius)[] = 0): void {
    if (![x, y, w, h].every(Number.isFinite)) return;
    const given = Array.isArray(radii) ? radii : [radii];
    if (given.length < 1 || given.length > 4) throw new RangeError(`roundRect takes 1 to 4 radii, not ${given.length}`);
    const corners: Corner[] = [];
    for (const radius of given) {
      const corner = typeof radius === "object" && radius !== null
        ? { x: Number(radius.x ?? 0), y: Number(radius.y ?? 0) }
        : { x: Number(radius), y: Number(radius) };
      if (!Number.isFinite(corner.x) || !Number.isFinite(corner.y)) return;
      if (corner.x < 0 || corner.y < 0) throw new RangeError("roundRect radii must be non-negative");
      corners.push(corner);
    }
    const [first, second = first, third = first, fourth = second] = corners as [Corner, ...Corner[]];
    let [upperLeft, upperRight, lowerRight, lowerLeft] = corners.length === 2 ? [first, second, first, second] : [first, second, third, fourth];
    const width = Math.abs(w), height = Math.abs(h);
    // Corner curves must not overlap.
    const scale = Math.min(width / (upperLeft.x + upperRight.x), height / (upperRight.y + lowerRight.y),
      width / (lowerRight.x + lowerLeft.x), height / (upperLeft.y + lowerLeft.y));
    if (scale < 1) {
      const scaled = (corner: Corner): Corner => ({ x: corner.x * scale, y: corner.y * scale });
      [upperLeft, upperRight, lowerRight, lowerLeft] = [scaled(upperLeft), scaled(upperRight), scaled(lowerRight), scaled(lowerLeft)];
    }
    const sx = w < 0 ? -1 : 1, sy = h < 0 ? -1 : 1, x1 = x + w, y1 = y + h;
    // Each corner: its point, where its arc starts and where it ends.
    const arcs = [
      [x1, y, x1 - sx * upperRight.x, y, x1, y + sy * upperRight.y],
      [x1, y1, x1, y1 - sy * lowerRight.y, x1 - sx * lowerRight.x, y1],
      [x, y1, x + sx * lowerLeft.x, y1, x, y1 - sy * lowerLeft.y],
      [x, y, x, y + sy * upperLeft.y, x + sx * upperLeft.x, y],
    ] as const;
    let atX = x + sx * upperLeft.x, atY = y;
    this.moveTo(atX, atY);
    for (const [cornerX, cornerY, fromX, fromY, toX, toY] of arcs) {
      if (fromX !== atX || fromY !== atY) this.lineTo(fromX, fromY);
      if (fromX === toX && fromY === toY) {
        atX = toX; atY = toY;
        continue;
      }
      if ((fromX === cornerX && fromY === cornerY) || (toX === cornerX && toY === cornerY)) this.lineTo(toX, toY);
      // A quarter ellipse, as `ellipse` draws one.
      else this.bezierCurveTo(fromX + QUARTER * (cornerX - fromX), fromY + QUARTER * (cornerY - fromY),
        toX + QUARTER * (cornerX - toX), toY + QUARTER * (cornerY - toY), toX, toY);
      atX = toX; atY = toY;
    }
    this.closePath();
    this.moveTo(Math.min(x, x1), Math.min(y, y1));
  }
  /** Arc as cubic Béziers in user space, so any transform maps it exactly. */
  ellipse(x: number, y: number, rx: number, ry: number, rotation: number, start: number, end: number, ccw = false): void {
    if (![x, y, rx, ry, rotation, start, end].every(Number.isFinite)) return;
    if (rx < 0 || ry < 0) throw new RangeError("ellipse radii must be non-negative");
    let sweep = end - start;
    const full = Math.PI * 2;
    if (!ccw && sweep < 0) sweep = (sweep % full) + full;
    if (ccw && sweep > 0) sweep = (sweep % full) - full;
    if (Math.abs(end - start) >= full) sweep = ccw ? -full : full;
    const cosR = Math.cos(rotation), sinR = Math.sin(rotation);
    const firstX = x + Math.cos(start) * rx * cosR - Math.sin(start) * ry * sinR;
    const firstY = y + Math.cos(start) * rx * sinR + Math.sin(start) * ry * cosR;
    if (!this.hasCurrent) this.moveTo(firstX, firstY);
    else {
      const [a, b, c, d, e, f] = this.pathMatrix();
      const px = a * firstX + c * firstY + e, py = b * firstX + d * firstY + f;
      if (Math.abs(px - this.currentX) > 1e-6 || Math.abs(py - this.currentY) > 1e-6) this.lineTo(firstX, firstY);
    }
    const segments = Math.max(1, Math.ceil(Math.abs(sweep) / (Math.PI / 2) - 1e-9));
    const step = sweep / segments;
    const k = (4 / 3) * Math.tan(step / 4);
    let t0 = start, cos0 = Math.cos(t0), sin0 = Math.sin(t0);
    for (let i = 0; i < segments; i++) {
      const t1 = start + step * (i + 1), cos1 = Math.cos(t1), sin1 = Math.sin(t1);
      // Points and derivatives of the unrotated ellipse, then rotated about its centre.
      const p0x = cos0 * rx, p0y = sin0 * ry, d0x = -sin0 * rx, d0y = cos0 * ry;
      const p1x = cos1 * rx, p1y = sin1 * ry, d1x = -sin1 * rx, d1y = cos1 * ry;
      const ax = p0x + k * d0x, ay = p0y + k * d0y, bx = p1x - k * d1x, by = p1y - k * d1y;
      this.bezierCurveTo(
        x + ax * cosR - ay * sinR, y + ax * sinR + ay * cosR,
        x + bx * cosR - by * sinR, y + bx * sinR + by * cosR,
        x + p1x * cosR - p1y * sinR, y + p1x * sinR + p1y * cosR);
      t0 = t1; cos0 = cos1; sin0 = sin1;
    }
  }
  arc(x: number, y: number, r: number, start: number, end: number, ccw = false): void { this.ellipse(x, y, r, r, 0, start, end, ccw); }
  arcTo(x1: number, y1: number, x2: number, y2: number, r: number): void {
    if (![x1, y1, x2, y2, r].every(Number.isFinite)) return;
    if (r < 0) throw new RangeError("arcTo radius must be non-negative");
    if (!this.hasCurrent) this.moveTo(x1, y1);
    const [a, b, c, d, e, f] = this.pathMatrix();
    const det = a * d - b * c;
    const cx = this.currentX, cy = this.currentY;
    const x0 = (d * (cx - e) - c * (cy - f)) / det, y0 = (-b * (cx - e) + a * (cy - f)) / det;
    const l1 = Math.hypot(x0 - x1, y0 - y1), l2 = Math.hypot(x2 - x1, y2 - y1);
    if (r === 0 || l1 === 0 || l2 === 0) return this.lineTo(x1, y1);
    const u1 = [(x0 - x1) / l1, (y0 - y1) / l1] as const, u2 = [(x2 - x1) / l2, (y2 - y1) / l2] as const;
    const cross = u1[0] * u2[1] - u1[1] * u2[0];
    if (Math.abs(cross) < 1e-9) return this.lineTo(x1, y1);
    const angle = Math.acos(Math.max(-1, Math.min(1, u1[0] * u2[0] + u1[1] * u2[1])));
    const tangent = r / Math.tan(angle / 2);
    const t1 = [x1 + u1[0] * tangent, y1 + u1[1] * tangent] as const;
    const bisector = [u1[0] + u2[0], u1[1] + u2[1]] as const;
    const length = Math.hypot(bisector[0], bisector[1]);
    const distance = r / Math.sin(angle / 2);
    const center = [x1 + bisector[0] / length * distance, y1 + bisector[1] / length * distance] as const;
    const t2 = [x1 + u2[0] * tangent, y1 + u2[1] * tangent] as const;
    const start = Math.atan2(t1[1] - center[1], t1[0] - center[0]);
    const end = Math.atan2(t2[1] - center[1], t2[0] - center[0]);
    // The corner arc is always the short way round.
    let sweep = end - start;
    while (sweep > Math.PI) sweep -= 2 * Math.PI;
    while (sweep < -Math.PI) sweep += 2 * Math.PI;
    this.lineTo(t1[0], t1[1]);
    this.arc(center[0], center[1], r, start, start + sweep, sweep < 0);
  }
}

/** A `DOMPointInit` radius of `roundRect`: an elliptical corner. */
export interface RoundRectRadius { x?: number; y?: number }
interface Corner { x: number; y: number }

/** How far a quarter ellipse's Bézier control points sit towards its corner. */
const QUARTER = (4 / 3) * Math.tan(Math.PI / 8);

/**
 * HTML's `Path2D`: a path apart from any context, in its own space. `fill`, `stroke`, `clip`,
 * `isPointInPath` and `isPointInStroke` take it through their context's transform.
 */
export class Path2D extends CanvasPath {
  /** Empty, a copy of `path`, or what SVG path data (a `d` attribute) draws, up to its first error. */
  constructor(path?: Path2D | string) {
    super();
    if (path instanceof Path2D) {
      appendPlaced(path.path, IDENTITY, this.path);
      this.startX = path.startX; this.startY = path.startY;
      this.currentX = path.currentX; this.currentY = path.currentY;
      this.hasCurrent = path.hasCurrent; this.pending = path.pending;
    } else if (path !== undefined) {
      drawSvgPath(this, String(path));
    }
  }

  /** Adds `path`'s subpaths, through `transform`; a new subpath starts at its last point. */
  addPath(path: Path2D, transform?: MatrixInit): void {
    if (!(path instanceof Path2D)) throw new TypeError("addPath takes a Path2D");
    const matrix = matrixOf(transform);
    if (!path.hasCurrent || !matrix.every(Number.isFinite)) return;
    const [a, b, c, d, e, f] = matrix, x = path.currentX, y = path.currentY;
    appendPlaced(path.path, matrix, this.path);
    this.startX = this.currentX = a * x + c * y + e;
    this.startY = this.currentY = b * x + d * y + f;
    this.hasCurrent = true;
    this.pending = true;
  }
}

const NUMBER = /[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?/y;
const COMMAND = /[MmZzLlHhVvCcSsQqTtAa]/;

/** SVG path data drawn on `path` up to its first error, as SVG renders a path that has one. */
function drawSvgPath(path: Path2D, data: string): void {
  let at = 0;
  const space = () => { while (at < data.length && " \t\n\r\f".includes(data[at]!)) at++; };
  const separator = () => { space(); if (data[at] === ",") { at++; space(); } };
  const number = (): number | undefined => {
    NUMBER.lastIndex = at;
    const match = NUMBER.exec(data);
    if (!match) return undefined;
    at += match[0].length;
    separator();
    return Number(match[0]);
  };
  const flag = (): number | undefined => {
    const value = data[at];
    if (value !== "0" && value !== "1") return undefined;
    at++;
    separator();
    return value === "1" ? 1 : 0;
  };
  /** `count` numbers, or undefined at an error. */
  const numbers = (count: number): number[] | undefined => {
    const out: number[] = [];
    for (let index = 0; index < count; index++) {
      const value = number();
      if (value === undefined) return undefined;
      out.push(value);
    }
    return out;
  };
  // The current point, where its subpath started, and the last control point (for S and T).
  let x = 0, y = 0, startX = 0, startY = 0, controlX = 0, controlY = 0;
  let command = "", previous = "";
  space();
  while (at < data.length) {
    const next = data[at]!;
    if (COMMAND.test(next)) {
      command = next;
      at++;
      space();
    } else if (!command || command === "Z" || command === "z" || !/[\d+\-.]/.test(next)) {
      return;
    } else if (command === "M") {
      command = "L";
    } else if (command === "m") {
      command = "l";
    }
    const upper = command.toUpperCase();
    if (!previous && upper !== "M") return;
    const relative = command !== upper;
    const ox = relative ? x : 0, oy = relative ? y : 0;
    switch (upper) {
      case "M": {
        const values = numbers(2);
        if (!values) return;
        x = startX = ox + values[0]!; y = startY = oy + values[1]!;
        path.moveTo(x, y);
        break;
      }
      case "Z":
        path.closePath();
        x = startX; y = startY;
        break;
      case "L": case "H": case "V": {
        const values = numbers(upper === "L" ? 2 : 1);
        if (!values) return;
        if (upper === "L") { x = ox + values[0]!; y = oy + values[1]!; }
        else if (upper === "H") x = ox + values[0]!;
        else y = oy + values[0]!;
        path.lineTo(x, y);
        break;
      }
      case "C": case "S": {
        const values = numbers(upper === "C" ? 6 : 4);
        if (!values) return;
        const [c1x, c1y] = upper === "C" ? [ox + values[0]!, oy + values[1]!]
          : previous === "C" || previous === "S" ? [2 * x - controlX, 2 * y - controlY] : [x, y];
        const rest = upper === "C" ? values.slice(2) : values;
        controlX = ox + rest[0]!; controlY = oy + rest[1]!;
        const endX = ox + rest[2]!, endY = oy + rest[3]!;
        path.bezierCurveTo(c1x, c1y, controlX, controlY, endX, endY);
        x = endX; y = endY;
        break;
      }
      case "Q": case "T": {
        const values = numbers(upper === "Q" ? 4 : 2);
        if (!values) return;
        if (upper === "Q") { controlX = ox + values[0]!; controlY = oy + values[1]!; }
        else if (previous === "Q" || previous === "T") { controlX = 2 * x - controlX; controlY = 2 * y - controlY; }
        else { controlX = x; controlY = y; }
        const rest = upper === "Q" ? values.slice(2) : values;
        const endX = ox + rest[0]!, endY = oy + rest[1]!;
        path.quadraticCurveTo(controlX, controlY, endX, endY);
        x = endX; y = endY;
        break;
      }
      case "A": {
        const radii = numbers(3);
        const large = radii && flag(), sweep = large !== undefined ? flag() : undefined;
        const end = sweep !== undefined ? numbers(2) : undefined;
        if (!radii || large === undefined || sweep === undefined || !end) return;
        const endX = ox + end[0]!, endY = oy + end[1]!;
        svgArc(path, x, y, radii[0]!, radii[1]!, radii[2]!, large, sweep, endX, endY);
        x = endX; y = endY;
        break;
      }
    }
    previous = upper;
  }
}

/** An SVG arc from (x1, y1) to (x2, y2), through its centre (SVG's arc implementation notes). */
function svgArc(path: Path2D, x1: number, y1: number, rx: number, ry: number, degrees: number, large: number, sweep: number, x2: number, y2: number): void {
  if (x1 === x2 && y1 === y2) return;
  rx = Math.abs(rx); ry = Math.abs(ry);
  if (rx === 0 || ry === 0) return path.lineTo(x2, y2);
  const angle = degrees * Math.PI / 180, cos = Math.cos(angle), sin = Math.sin(angle);
  const dx = (x1 - x2) / 2, dy = (y1 - y2) / 2;
  const x1p = cos * dx + sin * dy, y1p = -sin * dx + cos * dy;
  // Radii too small to reach the end grow until they just do.
  const reach = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
  if (reach > 1) { rx *= Math.sqrt(reach); ry *= Math.sqrt(reach); }
  const rx2 = rx * rx, ry2 = ry * ry, across = rx2 * y1p * y1p + ry2 * x1p * x1p;
  const coef = (large === sweep ? -1 : 1) * Math.sqrt(Math.max(0, (rx2 * ry2 - across) / across));
  const cxp = coef * rx * y1p / ry, cyp = -coef * ry * x1p / rx;
  const cx = cos * cxp - sin * cyp + (x1 + x2) / 2, cy = sin * cxp + cos * cyp + (y1 + y2) / 2;
  const start = Math.atan2((y1p - cyp) / ry, (x1p - cxp) / rx);
  let turn = Math.atan2((-y1p - cyp) / ry, (-x1p - cxp) / rx) - start;
  if (!sweep && turn > 0) turn -= 2 * Math.PI;
  else if (sweep && turn < 0) turn += 2 * Math.PI;
  path.ellipse(cx, cy, rx, ry, angle, start, start + turn, !sweep);
}

/** A subpath's segments, each its points from where it starts (x, y pairs). */
interface Subpath { segments: number[][]; closed: boolean }

/** The subpaths of `words`, each point through `m`. */
function subpaths(words: Words, m: Matrix): Subpath[] {
  const [a, b, c, d, e, f] = m, verbs = words.u32, values = words.f32, out: Subpath[] = [];
  let current: Subpath | undefined, x = 0, y = 0;
  for (let at = 0; at < words.length;) {
    const verb = verbs[at++]!;
    if (verb === CLOSE) {
      if (current) current.closed = true;
      current = undefined;
      continue;
    }
    const points = [x, y];
    for (let point = POINTS[verb]!; point > 0; point--, at += 2) {
      const px = values[at]!, py = values[at + 1]!;
      points.push(a * px + c * py + e, b * px + d * py + f);
    }
    x = points[points.length - 2]!; y = points[points.length - 1]!;
    if (verb === MOVE) out.push(current = { segments: [], closed: false });
    else current?.segments.push(points);
  }
  return out.filter(subpath => subpath.segments.length > 0);
}

/** A Bézier's x (`axis` 0) or y (1) at `t`: a line, quadratic or cubic by its point count. */
function bezier(p: number[], axis: number, t: number): number {
  const u = 1 - t;
  if (p.length === 4) return u * p[axis]! + t * p[2 + axis]!;
  if (p.length === 6) return u * u * p[axis]! + 2 * u * t * p[2 + axis]! + t * t * p[4 + axis]!;
  return u * u * u * p[axis]! + 3 * u * u * t * p[2 + axis]! + 3 * u * t * t * p[4 + axis]! + t * t * t * p[6 + axis]!;
}

/** The roots of a t² + b t + c in (0, 1), in order. */
function unitRoots(a: number, b: number, c: number): number[] {
  let roots: number[];
  if (a === 0) roots = b === 0 ? [] : [-c / b];
  else {
    const disc = b * b - 4 * a * c;
    if (disc < 0) return [];
    const q = -0.5 * (b + (b < 0 ? -1 : 1) * Math.sqrt(disc));
    roots = q === 0 ? [] : [q / a, c / q];
  }
  return roots.filter(t => t > 0 && t < 1).sort((left, right) => left - right);
}

/** Where a curve's y turns back: the ends of its pieces along which y only rises or only falls. */
function yTurns(p: number[]): number[] {
  const [, y0, , y1, , y2, , y3] = p;
  if (p.length === 6) {
    const bend = y0! - 2 * y1! + y2!;
    return bend === 0 ? [] : [(y0! - y1!) / bend].filter(t => t > 0 && t < 1);
  }
  return unitRoots(-y0! + 3 * y1! - 3 * y2! + y3!, 2 * (y0! - 2 * y1! + y2!), y1! - y0!);
}

/** Adds how the segment `p` winds around the point (crossing the ray from it towards +x), or notes the point on it. */
function wind(hit: { winding: number; on: boolean }, p: number[], px: number, py: number): void {
  const last = p.length - 2;
  if ((p[0] === px && p[1] === py) || (p[last] === px && p[last + 1] === py)) {
    hit.on = true;
    return;
  }
  const ends = [0, ...(p.length > 4 ? yTurns(p) : []), 1];
  for (let index = 0; index + 1 < ends.length; index++) {
    const from = ends[index]!, to = ends[index + 1]!;
    const y0 = from === 0 ? p[1]! : bezier(p, 1, from), y1 = to === 1 ? p[last + 1]! : bezier(p, 1, to);
    if (y0 === y1) {
      if (p.length === 4 && py === y0 && (px - p[0]!) * (px - p[2]!) <= 0) hit.on = true;
      continue;
    }
    // Half open, so that a crossing where two segments meet counts once.
    if (!(y0 < y1 ? y0 <= py && py < y1 : y1 <= py && py < y0)) continue;
    let x: number;
    if (p.length === 4) x = p[0]! + (py - p[1]!) * (p[2]! - p[0]!) / (p[3]! - p[1]!);
    else {
      let low = from, high = to;
      for (let step = 0; step < 60 && low < high; step++) {
        const mid = (low + high) / 2;
        if ((bezier(p, 1, mid) < py) === (y0 < y1)) low = mid;
        else high = mid;
      }
      x = bezier(p, 0, (low + high) / 2);
    }
    if (x === px) hit.on = true;
    else if (x > px) hit.winding += y0 < y1 ? 1 : -1;
  }
}

/**
 * `isPointInPath`: whether the area `words` (through `m`) encloses holds the point under the
 * rule, each open subpath closed for it; a point on the path is in it.
 */
export function fillContains(words: Words, m: Matrix | undefined, px: number, py: number, rule: number): boolean {
  const hit = { winding: 0, on: false };
  for (const { segments } of subpaths(words, m ?? IDENTITY)) {
    for (const segment of segments) wind(hit, segment, px, py);
    const first = segments[0]!, last = segments[segments.length - 1]!;
    wind(hit, [last[last.length - 2]!, last[last.length - 1]!, first[0]!, first[1]!], px, py);
  }
  return hit.on || (rule === 1 ? hit.winding % 2 !== 0 : hit.winding !== 0);
}

/** What strokes a path: the line style, in the space the path is stroked in. */
export interface Pen {
  width: number;
  cap: "butt" | "round" | "square";
  join: "miter" | "round" | "bevel";
  miterLimit: number;
  dash: readonly number[];
  dashOffset: number;
}

/**
 * A subpath flattened: its points, whether each is one of the path's (it joins as the pen does;
 * a point inside a curve joins round), and for a dash of no length, the way the path went there.
 * An open one that starts or ends on a curve keeps the curve's own way there (`leaving` its start,
 * `arriving` at its end), which its caps face.
 */
interface Polyline {
  xs: number[]; ys: number[]; corner: boolean[]; closed: boolean;
  direction?: [number, number]; leaving?: [number, number]; arriving?: [number, number];
}

/** The way the segment `p` leaves its start (`end` false) or reaches its end, as its control points give it; undefined when they are one point. */
function tangent(p: number[], end: boolean): [number, number] | undefined {
  const last = p.length - 2;
  for (let at = 2; at <= last; at += 2) {
    const dx = end ? p[last]! - p[last - at]! : p[at]! - p[0]!, dy = end ? p[last + 1]! - p[last - at + 1]! : p[at + 1]! - p[1]!;
    const length = Math.hypot(dx, dy);
    if (length > 0) return [dx / length, dy / length];
  }
  return undefined;
}

/**
 * The most steps a curve flattens into, which bounds a hit test's time: only a curve far larger
 * than the largest bitmap needs more, and its chords then stray past the tolerance.
 */
const MAX_STEPS = 4096;

function addPoint(line: Polyline, x: number, y: number, corner: boolean): void {
  const last = line.xs.length - 1;
  if (last >= 0 && line.xs[last] === x && line.ys[last] === y) {
    line.corner[last] ||= corner;
    return;
  }
  line.xs.push(x); line.ys.push(y); line.corner.push(corner);
}

/** The subpaths of `words` (through `m`) as polylines within `tolerance` of their curves. */
function polylines(words: Words, m: Matrix, tolerance: number): Polyline[] {
  return subpaths(words, m).map(({ segments, closed }) => {
    const line: Polyline = { xs: [], ys: [], corner: [], closed };
    addPoint(line, segments[0]![0]!, segments[0]![1]!, true);
    for (const p of segments) {
      if (p.length > 4) {
        // Wang's formula: steps after which each chord is within `tolerance` of the curve.
        let bend = 0;
        for (let at = 0; at + 4 < p.length; at += 2) bend = Math.max(bend, Math.hypot(p[at]! - 2 * p[at + 2]! + p[at + 4]!, p[at + 1]! - 2 * p[at + 3]! + p[at + 5]!));
        const steps = Math.min(MAX_STEPS, Math.max(1, Math.ceil(Math.sqrt((p.length === 6 ? 0.25 : 0.75) * bend / tolerance))));
        for (let step = 1; step < steps; step++) addPoint(line, bezier(p, 0, step / steps), bezier(p, 1, step / steps), false);
      }
      addPoint(line, p[p.length - 2]!, p[p.length - 1]!, true);
    }
    const last = line.xs.length - 1;
    if (closed && last > 0 && line.xs[last] === line.xs[0] && line.ys[last] === line.ys[0]) {
      line.xs.pop(); line.ys.pop(); line.corner.pop();
    }
    if (!closed) {
      line.leaving = tangent(segments[0]!, false);
      line.arriving = tangent(segments[segments.length - 1]!, true);
    }
    return line;
  });
}

/** The box (x0, y0, x1, y1) around the segments of `words`, curves within `tolerance`; undefined when it has none. */
export function pathBounds(words: Words, tolerance: number): [number, number, number, number] | undefined {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const { xs, ys } of polylines(words, [1, 0, 0, 1, 0, 0], tolerance)) {
    for (let at = 0; at < xs.length; at++) {
      x0 = Math.min(x0, xs[at]!); x1 = Math.max(x1, xs[at]!);
      y0 = Math.min(y0, ys[at]!); y1 = Math.max(y1, ys[at]!);
    }
  }
  return x0 <= x1 ? [x0, y0, x1, y1] : undefined;
}

/**
 * Past this many dashes Skia gives up dashing a path (crbug.com/165432) and strokes it undashed,
 * a lone butt-capped line excepted: its dashing has made the stroke a fill by then, so it shows
 * nothing.
 */
const MAX_DASHES = 1_000_000;

/** How many dashes `dash` cuts subpaths `lengths` long into, as Skia counts them (in f32). */
function dashCount(lengths: number[], dash: readonly number[]): number {
  const period = dash.reduce((sum, length) => Math.fround(sum + Math.fround(length)), 0), pairs = dash.length >> 1;
  let count = 0;
  for (const length of lengths) count = Math.fround(count + Math.fround(Math.fround(Math.fround(length) * pairs) / period));
  return count;
}

/** Whether `words` are one line alone, as Skia's `isLine` finds it: a moveTo then a lineTo. */
function isLine(words: Words): boolean {
  return words.length === 6 && words.u32[0] === MOVE && words.u32[3] === LINE;
}

/**
 * Whether a dash of `lines` (`dash` lengths from `offset` along each, cut as Skia cuts them)
 * passes `test`. The dashes are built one at a time in one polyline, which `test` must not keep:
 * a path may have a million.
 */
function someDash(lines: Polyline[], dash: readonly number[], offset: number, test: (dash: Polyline) => boolean): boolean {
  const period = dash.reduce((sum, length) => sum + length, 0);
  const piece: Polyline = { xs: [], ys: [], corner: [], closed: false }, way: [number, number] = [0, 0];
  const begin = (x: number, y: number, corner: boolean, direction?: [number, number], leaving?: [number, number]) => {
    piece.xs.length = piece.ys.length = piece.corner.length = 0;
    piece.xs.push(x); piece.ys.push(y); piece.corner.push(corner);
    piece.direction = direction; piece.leaving = leaving; piece.arriving = undefined;
  };
  for (const line of lines) {
    const { xs, ys, corner, closed } = line, count = xs.length, segments = closed ? count : count - 1;
    if (segments < 1) continue;
    let phase = ((offset % period) + period) % period, index = 0;
    while (phase >= dash[index]!) { phase -= dash[index]!; index = (index + 1) % dash.length; }
    let left = dash[index]! - phase, on = index % 2 === 0;
    const startsOn = on;
    // A closed subpath's last dash runs on into its first, across where it starts: the first waits for it.
    let first: Polyline | undefined;
    if (on) begin(xs[0]!, ys[0]!, true, undefined, line.leaving);
    for (let from = 0; from < segments; from++) {
      const to = (from + 1) % count, ax = xs[from]!, ay = ys[from]!, bx = xs[to]!, by = ys[to]!;
      const length = Math.hypot(bx - ax, by - ay);
      let done = 0;
      while (length - done > left) {
        done += left;
        const x = ax + (bx - ax) * done / length, y = ay + (by - ay) * done / length;
        if (on) {
          addPoint(piece, x, y, false);
          if (closed && startsOn && !first) first = { xs: [...piece.xs], ys: [...piece.ys], corner: [...piece.corner], closed: false, leaving: piece.leaving };
          else if (test(piece)) return true;
        } else {
          way[0] = (bx - ax) / length; way[1] = (by - ay) / length;
          begin(x, y, false, way);
        }
        index = (index + 1) % dash.length;
        left = dash[index]!;
        on = !on;
      }
      left -= length - done;
      if (on) addPoint(piece, bx, by, corner[to]!);
    }
    if (on && closed && startsOn) {
      if (!first) {
        if (test(line)) return true;
        continue;
      }
      for (let at = 1; at < first.xs.length; at++) addPoint(piece, first.xs[at]!, first.ys[at]!, first.corner[at]!);
    } else if (first && test(first)) {
      return true;
    }
    if (on) {
      piece.arriving = line.arriving;
      if (test(piece)) return true;
    }
  }
  return false;
}

/** Whether the convex polygon (x, y pairs) holds the point, its edges included. */
function convexHolds(polygon: number[], px: number, py: number): boolean {
  let sign = 0;
  for (let at = 0; at < polygon.length; at += 2) {
    const ax = polygon[at]!, ay = polygon[at + 1]!, bx = polygon[(at + 2) % polygon.length]!, by = polygon[(at + 3) % polygon.length]!;
    const side = Math.sign((bx - ax) * (py - ay) - (by - ay) * (px - ax));
    if (side === 0) continue;
    if (sign === 0) sign = side;
    else if (side !== sign) return false;
  }
  return true;
}

/** Whether the line from A to B, `half` either side, holds the point (butt ends). */
function segmentHolds(ax: number, ay: number, bx: number, by: number, px: number, py: number, half: number): boolean {
  const dx = bx - ax, dy = by - ay, length2 = dx * dx + dy * dy;
  const t = ((px - ax) * dx + (py - ay) * dy) / length2;
  return t >= 0 && t <= 1 && Math.abs(dx * (py - ay) - dy * (px - ax)) <= half * Math.sqrt(length2);
}

/** Whether the join at V of the lines from H and to J holds the point. */
function joinHolds(hx: number, hy: number, vx: number, vy: number, jx: number, jy: number, px: number, py: number, half: number, join: Pen["join"], miterLimit: number): boolean {
  if (join === "round") return Math.hypot(px - vx, py - vy) <= half;
  const inLength = Math.hypot(vx - hx, vy - hy), outLength = Math.hypot(jx - vx, jy - vy);
  const ux = (vx - hx) / inLength, uy = (vy - hy) / inLength, wx = (jx - vx) / outLength, wy = (jy - vy) / outLength;
  const cross = ux * wy - uy * wx, dot = ux * wx + uy * wy;
  if (cross === 0) return false;
  // The corners of the two lines' ends on the outside of the turn.
  const side = cross > 0 ? half : -half;
  const ax = vx + uy * side, ay = vy - ux * side, bx = vx + wy * side, by = vy - wx * side;
  if (join === "miter" && Math.sqrt((1 + dot) / 2) * miterLimit >= 1) {
    const tipX = vx + (uy + wy) * side / (1 + dot), tipY = vy - (ux + wx) * side / (1 + dot);
    return convexHolds([vx, vy, ax, ay, tipX, tipY, bx, by], px, py);
  }
  return convexHolds([vx, vy, ax, ay, bx, by], px, py);
}

/** Whether the cap at the end V of a line going (dx, dy) there holds the point (`both`: a dot's square, either way). */
function capHolds(vx: number, vy: number, dx: number, dy: number, px: number, py: number, half: number, cap: Pen["cap"], both = false): boolean {
  if (cap === "round") return Math.hypot(px - vx, py - vy) <= half;
  if (cap === "butt") return false;
  const length = Math.hypot(dx, dy), ux = dx / length, uy = dy / length;
  const along = (px - vx) * ux + (py - vy) * uy, across = (py - vy) * ux - (px - vx) * uy;
  return along <= half && along >= (both ? -half : 0) && Math.abs(across) <= half;
}

function polylineHolds(line: Polyline, px: number, py: number, half: number, pen: Pen): boolean {
  const { xs, ys, corner, closed } = line, count = xs.length;
  if (count === 1) {
    // A subpath of no length: its caps alone, square ones along the way it went (else upright).
    const [dx, dy] = line.direction ?? [1, 0];
    return capHolds(xs[0]!, ys[0]!, dx, dy, px, py, half, pen.cap, true);
  }
  const segments = closed ? count : count - 1;
  for (let from = 0; from < segments; from++) {
    const to = (from + 1) % count;
    if (segmentHolds(xs[from]!, ys[from]!, xs[to]!, ys[to]!, px, py, half)) return true;
  }
  for (let at = closed ? 0 : 1; at < (closed ? count : count - 1); at++) {
    const before = (at + count - 1) % count, after = (at + 1) % count;
    if (joinHolds(xs[before]!, ys[before]!, xs[at]!, ys[at]!, xs[after]!, ys[after]!, px, py, half, corner[at] ? pen.join : "round", pen.miterLimit)) return true;
  }
  if (closed) return false;
  const end = count - 1;
  return endHolds(xs[0]!, ys[0]!, xs[1]! - xs[0]!, ys[1]! - ys[0]!, line.leaving, px, py, half, pen.cap)
    || endHolds(xs[end]!, ys[end]!, xs[end - 1]! - xs[end]!, ys[end - 1]! - ys[end]!, line.arriving && [-line.arriving[0], -line.arriving[1]], px, py, half, pen.cap);
}

/**
 * Whether an open end V holds the point: its cap, facing away from `inward` (the way the path
 * goes from V; the first chord's, (cx, cy), unless a curve's own is given), and the sliver of
 * stroke between the curve's end and its first chord's.
 */
function endHolds(vx: number, vy: number, cx: number, cy: number, inward: [number, number] | undefined, px: number, py: number, half: number, cap: Pen["cap"]): boolean {
  const ix = inward ? inward[0] : cx, iy = inward ? inward[1] : cy;
  if (capHolds(vx, vy, -ix, -iy, px, py, half, cap)) return true;
  const dx = px - vx, dy = py - vy;
  return inward !== undefined && Math.hypot(dx, dy) <= half && dx * ix + dy * iy >= 0 && dx * cx + dy * cy <= 0;
}

/**
 * `isPointInStroke`: whether what `pen` strokes along `words` (through `m`, into the pen's space)
 * holds the point (in that space), its edges included. Curves are flattened within `tolerance`.
 */
export function strokeContains(words: Words, m: Matrix | undefined, px: number, py: number, pen: Pen, tolerance: number): boolean {
  const lines = polylines(words, m ?? IDENTITY, tolerance);
  const holds = (line: Polyline) => polylineHolds(line, px, py, pen.width / 2, pen);
  if (pen.dash.some(length => length > 0)) {
    if (dashCount(lines.map(polylineLength), pen.dash) <= MAX_DASHES) return someDash(lines, pen.dash, pen.dashOffset, holds);
    if (isLine(words) && pen.cap === "butt") return false;
  }
  return lines.some(holds);
}

function polylineLength({ xs, ys, closed }: Polyline): number {
  let length = 0;
  const count = xs.length;
  for (let at = 1; at < count; at++) length += Math.hypot(xs[at]! - xs[at - 1]!, ys[at]! - ys[at - 1]!);
  if (closed && count > 1) length += Math.hypot(xs[0]! - xs[count - 1]!, ys[0]! - ys[count - 1]!);
  return length;
}
