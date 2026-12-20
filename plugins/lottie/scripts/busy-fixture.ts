// Writes fixtures/busy.json: a heavier animation for measurements (24 layers of morphing paths,
// gradient strokes, trims and a repeater), the same bytes every run.
// bun plugins/lottie/scripts/busy-fixture.ts [--check]
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const SIZE = 400, FRAMES = 90, LAYERS = 24;
let seed = 20260611;
const random = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
const round = (value: number) => Math.round(value * 100) / 100;
const ease = { i: { x: [0.4], y: [1] }, o: { x: [0.6], y: [0] } };
const still = (k: unknown) => ({ a: 0, k });
const transform = { ty: "tr", p: still([0, 0]), a: still([0, 0]), s: still([100, 100]), r: still(0), o: still(100) };

function blob(radius: number, wobble: number): { i: number[][]; o: number[][]; v: number[][]; c: boolean } {
  const points = 6, v: number[][] = [], i: number[][] = [], o: number[][] = [];
  for (let n = 0; n < points; n++) {
    const angle = (n / points) * Math.PI * 2, r = radius * (1 + (random() - 0.5) * wobble);
    const x = Math.cos(angle) * r, y = Math.sin(angle) * r, t = r * 0.35;
    v.push([round(x), round(y)]);
    i.push([round(Math.sin(angle) * t), round(-Math.cos(angle) * t)]);
    o.push([round(-Math.sin(angle) * t), round(Math.cos(angle) * t)]);
  }
  return { i, o, v, c: true };
}

const layers = Array.from({ length: LAYERS }, (_, index) => {
  const cx = round(40 + random() * (SIZE - 80)), cy = round(40 + random() * (SIZE - 80));
  const radius = 18 + random() * 40;
  const hue = random();
  const color = (shift: number) => [round(0.5 + 0.5 * Math.cos(6.283 * (hue + shift))), round(0.5 + 0.5 * Math.cos(6.283 * (hue + shift + 0.33))), round(0.5 + 0.5 * Math.cos(6.283 * (hue + shift + 0.67))), 1];
  const shapes = [0, 30, 60, 89].map(t => ({ t, s: [blob(radius, 0.6)], ...ease }));
  return {
    ddd: 0, ind: index + 1, ty: 4, nm: `blob ${index + 1}`, sr: 1,
    ks: {
      o: still(85),
      r: { a: 1, k: [{ t: 0, s: [0], ...ease }, { t: 89, s: [round((random() - 0.5) * 360)] }] },
      p: { a: 1, k: [{ t: 0, s: [cx, cy, 0], i: { x: 0.4, y: 1 }, o: { x: 0.6, y: 0 } }, { t: 89, s: [round(SIZE - cx), round(SIZE - cy), 0] }] },
      a: still([0, 0, 0]), s: still([100, 100, 100]),
    },
    ao: 0,
    shapes: [
      {
        ty: "gr", nm: "body", it: [
          { ty: "sh", nm: "outline", d: 1, ks: { a: 1, k: shapes } },
          { ty: "tm", nm: "trim", s: still(0), e: { a: 1, k: [{ t: 0, s: [20], ...ease }, { t: 89, s: [100] }] }, o: still(round(random() * 360)), m: 1 },
          { ty: "gs", nm: "edge", o: still(100), w: still(round(3 + random() * 5)), lc: 2, lj: 2, s: still([-radius, 0]), e: still([radius, 0]), t: 1, g: { p: 2, k: still([0, ...color(0).slice(0, 3), 1, ...color(0.3).slice(0, 3)]) } },
          { ty: "fl", nm: "fill", c: still(color(0.5)), o: still(60), r: 1 },
          // Copies of one opacity: ThorVG, which draws the reference frames, fades copies from `so`
          // to `eo` one copy late (its first copy is not at `so`).
          { ty: "rp", nm: "echo", c: still(3), o: still(0), m: 1, tr: { ty: "tr", p: still([0, 0]), a: still([0, 0]), s: still([80, 80]), r: still(20), so: still(100), eo: still(100) } },
          transform,
        ],
      },
    ],
    ip: 0, op: FRAMES, st: 0, bm: 0,
  };
});

const animation = { v: "5.7.4", nm: "busy", fr: 30, ip: 0, op: FRAMES, w: SIZE, h: SIZE, ddd: 0, assets: [], layers };
const text = `${JSON.stringify(animation)}\n`;
const file = join(import.meta.dirname, "../fixtures/busy.json");
if (process.argv.includes("--check")) {
  if (readFileSync(file, "utf8").replace(/\r\n/g, "\n") !== text) { console.error(`${file} is stale: bun plugins/lottie/scripts/busy-fixture.ts`); process.exit(1); }
} else {
  writeFileSync(file, text);
}
