// A monoline capital typeface drawn as strokes: the card's shader measures the distance to each
// stroke, so the lettering stays sharp at any size and angle the card is seen from.
type Point = readonly [number, number];

interface Glyph {
  width: number;
  strokes: readonly (readonly Point[])[];
}

/** Points along an elliptical arc, angles in degrees, counter-clockwise when `to` > `from`. */
function arc(cx: number, cy: number, rx: number, ry: number, from: number, to: number): Point[] {
  const steps = Math.max(2, Math.ceil(Math.abs(to - from) / 12));
  return Array.from({ length: steps + 1 }, (_, i) => {
    const angle = ((from + ((to - from) * i) / steps) * Math.PI) / 180;
    return [cx + rx * Math.cos(angle), cy + ry * Math.sin(angle)] as const;
  });
}

/** Cap height is 1, the baseline is y = 0. */
const GLYPHS: Record<string, Glyph> = {
  A: { width: 0.72, strokes: [[[0, 0], [0.36, 1], [0.72, 0]], [[0.14, 0.36], [0.58, 0.36]]] },
  B: { width: 0.6, strokes: [[[0, 0.52], [0, 1], [0.32, 1], ...arc(0.32, 0.76, 0.24, 0.24, 90, -90), [0, 0.52]], [[0, 0.52], [0, 0], [0.34, 0], ...arc(0.34, 0.26, 0.26, 0.26, -90, 90), [0, 0.52]]] },
  C: { width: 0.7, strokes: [arc(0.42, 0.5, 0.42, 0.5, 42, 318)] },
  D: { width: 0.68, strokes: [[[0, 0], [0, 1], [0.24, 1], ...arc(0.24, 0.5, 0.44, 0.5, 90, -90), [0, 0]]] },
  E: { width: 0.54, strokes: [[[0.54, 1], [0, 1], [0, 0], [0.54, 0]], [[0, 0.52], [0.46, 0.52]]] },
  F: { width: 0.54, strokes: [[[0.54, 1], [0, 1], [0, 0]], [[0, 0.52], [0.46, 0.52]]] },
  G: { width: 0.76, strokes: [[...arc(0.42, 0.5, 0.42, 0.5, 42, 360), [0.46, 0.5]]] },
  H: { width: 0.64, strokes: [[[0, 0], [0, 1]], [[0.64, 0], [0.64, 1]], [[0, 0.52], [0.64, 0.52]]] },
  I: { width: 0, strokes: [[[0, 0], [0, 1]]] },
  J: { width: 0.44, strokes: [[[0.44, 1], [0.44, 0.28], ...arc(0.22, 0.28, 0.22, 0.28, 0, -180)]] },
  K: { width: 0.6, strokes: [[[0, 0], [0, 1]], [[0.58, 1], [0, 0.4]], [[0.17, 0.57], [0.6, 0]]] },
  L: { width: 0.5, strokes: [[[0, 1], [0, 0], [0.5, 0]]] },
  M: { width: 0.78, strokes: [[[0, 0], [0, 1], [0.39, 0.2], [0.78, 1], [0.78, 0]]] },
  N: { width: 0.66, strokes: [[[0, 0], [0, 1], [0.66, 0], [0.66, 1]]] },
  O: { width: 0.86, strokes: [arc(0.43, 0.5, 0.43, 0.5, 0, 360)] },
  P: { width: 0.58, strokes: [[[0, 0], [0, 1], [0.31, 1], ...arc(0.31, 0.73, 0.27, 0.27, 90, -90), [0, 0.46]]] },
  Q: { width: 0.86, strokes: [arc(0.43, 0.5, 0.43, 0.5, 0, 360), [[0.52, 0.22], [0.86, -0.08]]] },
  R: { width: 0.6, strokes: [[[0, 0], [0, 1], [0.31, 1], ...arc(0.31, 0.73, 0.27, 0.27, 90, -90), [0, 0.46]], [[0.3, 0.46], [0.6, 0]]] },
  S: { width: 0.58, strokes: [[...arc(0.29, 0.75, 0.27, 0.25, 15, 270), ...arc(0.29, 0.25, 0.29, 0.25, 90, -165)]] },
  T: { width: 0.62, strokes: [[[0, 1], [0.62, 1]], [[0.31, 1], [0.31, 0]]] },
  U: { width: 0.64, strokes: [[[0, 1], [0, 0.32], ...arc(0.32, 0.32, 0.32, 0.32, 180, 360), [0.64, 1]]] },
  V: { width: 0.68, strokes: [[[0, 1], [0.34, 0], [0.68, 1]]] },
  W: { width: 0.94, strokes: [[[0, 1], [0.22, 0], [0.47, 0.8], [0.72, 0], [0.94, 1]]] },
  X: { width: 0.62, strokes: [[[0, 1], [0.62, 0]], [[0, 0], [0.62, 1]]] },
  Y: { width: 0.64, strokes: [[[0, 1], [0.32, 0.48], [0.64, 1]], [[0.32, 0.48], [0.32, 0]]] },
  Z: { width: 0.6, strokes: [[[0, 1], [0.6, 1], [0, 0], [0.6, 0]]] },
  "0": { width: 0.6, strokes: [arc(0.3, 0.5, 0.3, 0.5, 0, 360)] },
  "1": { width: 0.3, strokes: [[[0.02, 0.8], [0.26, 1], [0.26, 0]]] },
  "2": { width: 0.58, strokes: [[...arc(0.29, 0.72, 0.28, 0.28, 160, -35), [0, 0], [0.58, 0]]] },
  "3": { width: 0.58, strokes: [[...arc(0.28, 0.76, 0.25, 0.24, 150, -90), ...arc(0.28, 0.27, 0.29, 0.25, 90, -150)]] },
  "4": { width: 0.62, strokes: [[[0.47, 0], [0.47, 1], [0, 0.3], [0.62, 0.3]]] },
  "5": { width: 0.58, strokes: [[[0.54, 1], [0.08, 1], [0.04, 0.55], ...arc(0.29, 0.31, 0.29, 0.31, 140, -150)]] },
  "6": { width: 0.6, strokes: [arc(0.3, 0.3, 0.3, 0.3, 0, 360), [[0.47, 1], [0.03, 0.38]]] },
  "7": { width: 0.58, strokes: [[[0, 1], [0.58, 1], [0.18, 0]]] },
  "8": { width: 0.58, strokes: [arc(0.29, 0.76, 0.24, 0.24, 0, 360), arc(0.29, 0.27, 0.29, 0.27, 0, 360)] },
  "9": { width: 0.6, strokes: [arc(0.3, 0.7, 0.3, 0.3, 0, 360), [[0.13, 0], [0.57, 0.62]]] },
  ":": { width: 0, strokes: [[[0, 0.08]], [[0, 0.62]]] },
  "·": { width: 0, strokes: [[[0, 0.46]]] },
  "/": { width: 0.42, strokes: [[[0, -0.06], [0.42, 1.06]]] },
  " ": { width: 0.42, strokes: [] },
};

export interface Line {
  text: string;
  /** Baseline position on the card face, in card units. */
  x: number;
  y: number;
  /** Cap height, in card units. */
  size: number;
  align: "left" | "center" | "right";
  /** Extra space between letters, in cap heights. */
  tracking: number;
  /** Half the stroke width, in cap heights. */
  weight: number;
  /** 0: the day face, 1: the night face. */
  face: 0 | 1;
}

/**
 * The shader's lettering table, as vec4s: a header (glyph count, day glyph count; the band of the
 * face holding no text), two vec4s per placed glyph, day face first (its bounds; first segment,
 * segment count, half stroke width, face), then every stroke segment as (x0, y0, x1, y1).
 */
export function lettering(lines: readonly Line[]): Float32Array {
  const boxes: number[][] = [];
  const segments: number[][] = [];
  const below: number[] = [];
  const above: number[] = [];
  for (const line of lines) {
    const glyphs = [...line.text].map(char => {
      const glyph = GLYPHS[char];
      if (!glyph) throw new Error(`portal-font: no glyph for "${char}"`);
      return glyph;
    });
    const advance = glyphs.reduce((sum, glyph) => sum + glyph.width, 0) + line.tracking * (glyphs.length - 1);
    let x = line.x - (line.align === "center" ? advance / 2 : line.align === "right" ? advance : 0) * line.size;
    const half = line.weight * line.size;
    for (const glyph of glyphs) {
      if (glyph.strokes.length > 0) {
        const first = segments.length;
        let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
        for (const stroke of glyph.strokes) {
          const points = stroke.map(([px, py]) => [x + px * line.size, line.y + py * line.size] as const);
          const pairs = points.length === 1 ? [[points[0]!, points[0]!]] : points.slice(1).map((point, i) => [points[i]!, point]);
          for (const [a, b] of pairs) {
            segments.push([a![0], a![1], b![0], b![1]]);
            minX = Math.min(minX, a![0], b![0]);
            minY = Math.min(minY, a![1], b![1]);
            maxX = Math.max(maxX, a![0], b![0]);
            maxY = Math.max(maxY, a![1], b![1]);
          }
        }
        const margin = half + 0.01;
        boxes.push([minX - margin, minY - margin, maxX + margin, maxY + margin, first, segments.length - first, half, line.face]);
        (line.y < 0 ? below : above).push(line.y < 0 ? maxY + margin : minY - margin);
      }
      x += (glyph.width + line.tracking) * line.size;
    }
  }
  // Day glyphs first, so the shader only walks the face it is drawing.
  boxes.sort((a, b) => a[7]! - b[7]!);
  const dayCount = boxes.filter(box => box[7] === 0).length;
  const header = 2;
  const data = new Float32Array((header + boxes.length * 2 + segments.length) * 4);
  data.set([boxes.length, dayCount, 0, 0, Math.max(...below), Math.min(...above), 0, 0]);
  const firstSegment = header + boxes.length * 2;
  boxes.forEach((box, i) => {
    data.set([box[0]!, box[1]!, box[2]!, box[3]!, box[4]! + firstSegment, box[5]!, box[6]!, box[7]!], (header + i * 2) * 4);
  });
  segments.forEach((segment, i) => data.set(segment, (firstSegment + i) * 4));
  return data;
}
