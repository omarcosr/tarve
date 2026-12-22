// "A Day of Light": twenty-four plates of one lake, an hour apart, each hour with its own event and
// its own light. A plate paints as one still bitmap: a card's, or, for the open panel, a larger one
// plus a few sprites that carry its living event (the aurora folding, the rain falling).
import { OffscreenCanvas, type CanvasRenderingContext2D } from "@tarve/core";
import { HORIZON, Painter, WHOLE, Work, deferred, hex, mix, paste, random, type Box, type Color } from "./pond-paint";

export { rgbOf } from "./pond-paint";

const H0 = HORIZON;

/** How a sprite moves, in seconds. */
export type Anim =
  /** One of `count` sprites taking turns, each brightest at its share of the period. */
  | { kind: "cycle"; period: number; index: number; count: number }
  | { kind: "pulse"; period: number; phase: number; low: number }
  /** Slides by (dx, dy), fractions of the plate, every period, onto a copy of itself. */
  | { kind: "fall"; period: number; dx: number; dy: number }
  /** Shoots by (dx, dy) over `duration`, once a period from `at`. */
  | { kind: "streak"; period: number; at: number; duration: number; dx: number; dy: number }
  | { kind: "flash"; period: number; at: number }
  | { kind: "drift"; period: number; dx: number; dy: number }
  /** Crosses by (dx, dy) once a period, fading in and out at the ends. */
  | { kind: "fly"; period: number; dx: number; dy: number };

/**
 * A part of a plate that moves while it is open. `sky` parts stand behind the hills and show in
 * the water; `front` parts lie over everything. A card shows it still, unless `card` is false.
 */
export interface Live { box: Box; place: "sky" | "front"; anim: Anim; card?: boolean; draw(p: Painter): void }

export interface Plate {
  index: number;
  label: string;
  title: string;
  line: string;
  facts: readonly (readonly [string, string])[];
  /** The colour the plate gives the pond while it is open. */
  tint: string;
  ripple: number;
  paint(p: Painter, live: (part: Live) => void): void;
}

/** Sprites a plate may have; the open panel holds this many bitmaps for them. */
export const SPRITES = 4;

/** The same shore in every plate: far mountains, wooded hills, an island of pines, a headland. */
interface Look { far: Color; mid: Color; near: Color; haze: Color; hazeAlpha?: number; rim?: Color; rimAlpha?: number; farFoot?: Color; light?: number; relief?: number; lit?: Color }

function shore(p: Painter, l: Look, between?: (depth: number) => void): void {
  const haze = l.hazeAlpha ?? 0.6;
  p.ridge({ y: H0 - 0.05, amp: 0.21, freq: 2.4, seed: 11, sharp: 0.6, color: l.far, foot: l.farFoot ?? mix(l.far, l.haze, 0.6), rim: l.rim ? { color: l.rim, alpha: l.rimAlpha ?? 0.2 } : undefined,
    relief: { light: l.light ?? -1, lit: l.lit ?? mix(l.far, l.haze, 0.7), shade: mix(l.far, "#000000", 0.55), amount: l.relief ?? 0.5 } });
  between?.(0);
  p.haze(H0 - 0.17, l.haze, haze);
  p.ridge({ y: H0 - 0.006, amp: 0.07, freq: 4.4, seed: 23, sharp: 0.1, color: l.mid, foot: mix(l.mid, l.haze, 0.3), trees: { kind: "round", height: 0.02, spacing: 5 } });
  between?.(1);
  p.haze(H0 - 0.075, l.haze, haze * 0.5);
  p.ridge({ y: H0 + 0.004, amp: 0.01, freq: 6, seed: 31, color: l.near, foot: l.near, from: 0.6, to: 0.76, trees: { kind: "pine", height: 0.055, spacing: 4, from: 0.625, to: 0.735 } });
  p.ridge({ y: H0 + 0.004, amp: 0.055, freq: 3, seed: 41, color: l.near, foot: l.near, from: -0.3, to: 0.33, trees: { kind: "pine", height: 0.12, spacing: 6.5, from: -0.1, to: 0.29 } });
  between?.(2);
}

const sky = (box: Box = { x: 0, y: 0, w: 1, h: H0 }): Box => box;

/** A lantern on a boat at `x`, `d` into the lake, and its light on the water. */
function lantern(p: Painter, x: number, d: number): void {
  const { ctx } = p, y = p.hz + d * (p.H - p.hz), px = x * p.W, k = p.k * 1.7;
  ctx.fillStyle = "#05070e";
  ctx.beginPath();
  ctx.moveTo(px - 16 * k, y - 2 * k); ctx.lineTo(px + 16 * k, y - 2 * k); ctx.lineTo(px + 11 * k, y + 2.5 * k); ctx.lineTo(px - 12 * k, y + 2.5 * k); ctx.closePath(); ctx.fill();
  ctx.fillRect(px - 4 * k, y - 9 * k, 1.2 * k, 7 * k);
  p.glow(x - (3.4 * k) / p.W, (y - 9 * k) / p.H, 0.05, 0.05, "#ffb35a", 0.6);
  p.disc(x - (3.4 * k) / p.W, (y - 9 * k) / p.H, 2.6, "#fff1c8");
  ctx.save();
  ctx.globalCompositeOperation = "lighter";
  const rand = random(5);
  for (let yy = y + 3 * k; yy < p.H; yy += (1.5 + rand() * 3) * k) {
    const t = (yy - y) / (p.H - y);
    ctx.fillStyle = hex("#ffb35a", 0.55 * (1 - t) * (0.3 + rand() * 0.7));
    const w = (2 + rand() * 6 + t * 14) * k;
    ctx.fillRect(px - 4 * k + p.waver(yy) - w / 2, yy, w, 1.1 * k);
  }
  ctx.restore();
}

interface Hour { title: string; line: string; event: string; tint: string; ripple?: number; paint(p: Painter, live: (part: Live) => void): void }

const HOURS: readonly Hour[] = [
  {
    title: "Midnight", line: "The galaxy stands over the far hills, and again in the water.", event: "The Milky Way", tint: "#1a2040",
    paint(p, live) {
      p.sky([["#03040b", 0], ["#080c1f", 0.3], ["#141a36", 0.52], ["#262a44", H0]]);
      p.stars(800, 1);
      p.milkyWay([0.16, H0 + 0.04], [0.4, -0.02], [1.02, 0.06], 0.075, 0.1, 3);
      p.glow(0.2, H0, 0.35, 0.05, "#4a3a52", 0.5);
      for (const index of [0, 1]) live({ box: WHOLE, place: "sky", card: index === 0, anim: { kind: "pulse", period: 2.6, phase: index * Math.PI, low: 0.2 }, draw: q => q.stars(70, 40 + index, 0, H0 * 0.8, 1.3, 0.4) });
      shore(p, { far: "#0b0e1d", mid: "#06080f", near: "#020306", haze: "#1c2140", hazeAlpha: 0.45 });
      p.water({ top: "#141a32", deep: "#020309", reflect: 0.9, lines: 0.5 });
      p.finish(0.3, 0.55);
    },
  },
  {
    title: "Aurora", line: "Green curtains fold over the north shore, and the lake folds them back.", event: "Aurora borealis", tint: "#0e4a3a", ripple: 1.2,
    paint(p, live) {
      p.sky([["#01040c", 0], ["#041021", 0.3], ["#082436", 0.5], ["#0f3038", H0]]);
      p.stars(520, 2);
      p.glow(0.5, 0.48, 0.65, 0.22, "#0d6a48", 0.4);
      for (const index of [0, 1, 2]) {
        live({
          box: WHOLE, place: "sky", card: index === 0, anim: { kind: "cycle", period: 7.5, index, count: 3 },
          draw: q => q.aurora({ base: 0.37, amp: 0.09, height: 0.3, from: -0.05, to: 1.05, seed: 7, phase: index * 0.55, low: "#c4ffd8", mid: "#28e08c", top: "#a442ff", alpha: 0.95 }),
        });
      }
      shore(p, { far: "#05101a", mid: "#030a0f", near: "#010204", haze: "#0b3a34", hazeAlpha: 0.4 });
      p.water({ top: "#0a2a30", deep: "#010306", reflect: 0.92, lines: 0.5 });
      p.finish(0.3, 0.5);
    },
  },
  {
    title: "Meteor shower", line: "Every minute or so, a stroke of white across the dark.", event: "The Perseids", tint: "#241c4a",
    paint(p, live) {
      p.sky([["#030216", 0], ["#0a0a30", 0.3], ["#1a1646", 0.52], ["#2c2252", H0]]);
      p.stars(700, 3, 0, H0, 1, 0.35);
      p.glow(0.8, 0.05, 0.5, 0.4, "#3a2a7a", 0.25);
      const rand = random(12);
      for (let i = 0; i < 6; i++) {
        const angle = 140 + rand() * 30, d = 0.12 + rand() * 0.5;
        p.meteor(0.8 + Math.cos((angle * Math.PI) / 180) * d, 0.05 + Math.sin((angle * Math.PI) / 180) * d * 1.5, angle, 0.04 + rand() * 0.06, 0.8 + rand() * 0.8, 0.5 + rand() * 0.4);
      }
      live({ box: sky(), place: "front", anim: { kind: "streak", period: 3.4, at: 0.4, duration: 0.7, dx: -0.16, dy: 0.13 }, draw: q => q.meteor(0.44, 0.24, 141, 0.16, 2.6) });
      live({ box: sky(), place: "front", card: false, anim: { kind: "streak", period: 4.6, at: 2.2, duration: 0.55, dx: -0.1, dy: 0.12 }, draw: q => q.meteor(0.68, 0.18, 130, 0.1, 1.8) });
      shore(p, { far: "#0c0a20", mid: "#070618", near: "#020208", haze: "#2a2250", hazeAlpha: 0.45 });
      p.water({ top: "#1c1840", deep: "#02020c", reflect: 0.9, lines: 0.5 });
      p.finish(0.3, 0.55);
    },
  },
  {
    title: "Moon path", line: "A low moon lays a road of silver straight to the shore.", event: "Full moon", tint: "#3a4e70", ripple: 2.6,
    paint(p, live) {
      p.sky([["#050d1c", 0], ["#122646", 0.28], ["#33507a", 0.5], ["#5a7094", H0]]);
      p.stars(220, 4, 0, 0.4);
      p.moon(0.62, 0.3, 15, "#f6f3ea", "#b8cdff", 1, 0.55);
      p.cloud(p.streaks(0.42, 0.17, 0.9, 0.05, 30, 5), { dark: "#1c2c4c", lit: "#a8bcdf", light: [0.4, 0.6], alpha: 0.55, squash: 0.18, soft: 4 });
      shore(p, { far: "#22324d", mid: "#121c2e", near: "#04070d", haze: "#5a7094", hazeAlpha: 0.5 });
      p.water({ top: "#33476a", deep: "#040810", reflect: 0.75, lines: 1.2 });
      p.road(0.62, 0.03, "#e4eeff", 0.75, 6, 600);
      for (const index of [0, 1]) live({ box: { x: 0, y: H0, w: 1, h: 1 - H0 }, place: "front", card: index === 0, anim: { kind: "pulse", period: 1.3, phase: index * Math.PI, low: 0.1 }, draw: q => q.road(0.62, 0.03, "#ffffff", 0.8, 60 + index, 300) });
      p.finish(0.3, 0.5);
    },
  },
  {
    title: "Morning star", line: "A thin moon and Venus hang in the first green of dawn.", event: "Venus and the old moon", tint: "#8a6a6a",
    paint(p, live) {
      p.sky([["#061026", 0], ["#173058", 0.22], ["#3b6a80", 0.42], ["#a8a08a", 0.55], ["#f0ac78", H0]]);
      p.stars(140, 5, 0, 0.28);
      p.moon(0.72, 0.2, 8, "#fff6e2", "#ffe0b8", 0.22, 0.25);
      p.glow(0.8, 0.29, 0.012, 0.012, "#ffffff", 0.9);
      p.disc(0.8, 0.29, 1.6, "#ffffff");
      p.glow(0.35, H0, 0.5, 0.08, "#ff9a5a", 0.5);
      shore(p, { far: "#26304a", mid: "#131828", near: "#04050a", haze: "#d8a080", hazeAlpha: 0.32 });
      p.water({ top: "#c4977c", deep: "#080b16", reflect: 0.95, lines: 0.4 });
      live({ box: { x: -0.1, y: 0.5, w: 1.2, h: 0.25 }, place: "front", anim: { kind: "drift", period: 14, dx: 0.04, dy: 0 }, draw: q => q.fog(H0 + 0.035, 0.05, "#f2cdb8", 0.55, 8) });
      p.reeds(1, 0.22, 0.2, "#04050a", 9);
      p.finish(0.28, 0.5);
    },
  },
  {
    title: "Blue hour", line: "Mist lifts off ink-blue water; one lantern is already out.", event: "Mist and a lantern", tint: "#2a4a8a",
    paint(p, live) {
      p.sky([["#0a173e", 0], ["#1c3876", 0.32], ["#3a62a8", 0.52], ["#7493c8", H0]]);
      p.stars(60, 6, 0, 0.25);
      shore(p, { far: "#25407c", mid: "#16295c", near: "#060c22", haze: "#5c7ec2", hazeAlpha: 0.55 }, depth => { if (depth === 1) p.fog(H0 - 0.01, 0.05, "#9ab4e6", 0.6, 10); });
      p.water({ top: "#38589e", deep: "#040a1c", reflect: 0.92, lines: 0.5 });
      p.lights(0.78, 0.9, H0 - 0.004, 7, 12);
      p.run(q => lantern(q, 0.47, 0.32));
      live({ box: { x: -0.1, y: 0.5, w: 1.2, h: 0.3 }, place: "front", anim: { kind: "drift", period: 12, dx: 0.05, dy: 0 }, draw: q => q.fog(H0 + 0.04, 0.07, "#b4c8f0", 0.6, 11) });
      p.finish(0.3, 0.5);
    },
  },
  {
    title: "Alpenglow", line: "The high snow turns pink long before the valley wakes.", event: "Alpenglow", tint: "#a07090",
    paint(p, live) {
      p.sky([["#283a6e", 0], ["#62659e", 0.28], ["#c08aa8", 0.48], ["#f2b2a2", H0]]);
      live({
        box: WHOLE, place: "sky", anim: { kind: "drift", period: 16, dx: 0.03, dy: 0 },
        draw: q => q.cloud(q.streaks(0.55, 0.15, 1, 0.12, 60, 12, 1.7), { dark: "#5c4e82", lit: "#ffb6a6", light: [0, 1], alpha: 0.9, squash: 0.26, soft: 1.5, rim: 0.5 }),
      });
      shore(p, { far: "#ffc4b8", farFoot: "#7c6c9c", mid: "#46446c", near: "#17152a", haze: "#b090b2", hazeAlpha: 0.45, rim: "#ffe0d0", rimAlpha: 0.6 });
      p.water({ top: "#bf8aa2", deep: "#121226", reflect: 0.95, lines: 0.5 });
      p.finish(0.28, 0.45);
    },
  },
  {
    title: "Sunrise", line: "Gold spills across the lake in one unbroken line.", event: "Sunrise", tint: "#c07a50",
    paint(p, live) {
      p.sky([["#34468a", 0], ["#b87892", 0.3], ["#ffa264", 0.5], ["#ffd890", H0]]);
      p.glow(0.36, 0.46, 0.7, 0.22, "#ff9a4a", 0.6);
      p.sun(0.36, 0.452, 24, "#fff6d8", "#ffb24a");
      p.cloud(p.streaks(0.55, 0.28, 1.1, 0.1, 150, 13, 1.3), { dark: "#7a4a6a", lit: "#ffd08a", light: [-0.3, 1], alpha: 0.85, squash: 0.25, soft: 3, rim: 0.5 });
      shore(p, { far: "#7a5878", mid: "#3a2840", near: "#110b13", haze: "#ffb070", hazeAlpha: 0.55, rim: "#ffd090", rimAlpha: 0.7 });
      p.water({ top: "#f0a060", deep: "#1c1218", reflect: 0.85, lines: 0.8 });
      p.road(0.36, 0.045, "#ffd488", 0.9, 14, 600);
      for (const index of [0, 1]) live({ box: { x: 0, y: H0, w: 1, h: 1 - H0 }, place: "front", card: index === 0, anim: { kind: "pulse", period: 1.1, phase: index * Math.PI, low: 0.1 }, draw: q => q.road(0.36, 0.045, "#fff0c0", 0.8, 70 + index, 320) });
      p.finish(0.28, 0.45);
    },
  },
  {
    title: "Morning fog", line: "Pines stand up out of the fog one rank at a time.", event: "Valley fog", tint: "#b8b0a0", ripple: 1,
    paint(p, live) {
      p.sky([["#8aa0b6", 0], ["#c4cac8", 0.36], ["#ebdfc8", H0]]);
      p.sun(0.62, 0.28, 24, "#fffaf0", "#fff0d0", 0.5);
      p.fog(0.32, 0.2, "#f2ebe0", 0.6, 15);
      shore(p, { far: "#8c9aa4", mid: "#566568", near: "#182022", haze: "#e8e0d2", hazeAlpha: 0.8 }, depth => {
        if (depth === 0) p.fog(H0 - 0.05, 0.1, "#f2ebe0", 0.95, 16);
        if (depth === 1) p.fog(H0 - 0.005, 0.07, "#f4ede2", 0.95, 17);
      });
      p.water({ top: "#d6d0c2", deep: "#34403f", reflect: 0.8, lines: 0.3 });
      for (const index of [0, 1]) {
        live({ box: { x: -0.15, y: 0.4, w: 1.3, h: 0.45 }, place: "front", anim: { kind: "drift", period: 18, dx: index === 0 ? 0.05 : -0.04, dy: 0 }, draw: q => q.fog(H0 + (index === 0 ? 0.01 : 0.07), 0.07, "#f6f0e6", 0.85, 18 + index) });
      }
      p.finish(0.18, 0.35);
    },
  },
  {
    title: "Geese", line: "A long V heads south, calling, over glass-still water.", event: "Migration", tint: "#5a90c0", ripple: 0.8,
    paint(p, live) {
      p.sky([["#2a68bc", 0], ["#62a0da", 0.32], ["#b0d2ea", 0.52], ["#dcecf2", H0]]);
      p.cloud(p.streaks(0.3, 0.42, 0.5, 0.04, 16, 19), { dark: "#a8c0d8", lit: "#ffffff", light: [-0.3, -1], alpha: 0.6, squash: 0.2, soft: 5 });
      live({
        box: { x: 0, y: 0, w: 1, h: 0.5 }, place: "front", anim: { kind: "fly", period: 13, dx: -0.9, dy: 0.08 },
        draw: q => {
          const rand = random(20);
          for (let i = 0; i < 15; i++) {
            const arm = i === 0 ? 0 : Math.ceil(i / 2), side = i % 2 === 0 ? 1 : -1;
            q.bird(0.42 + arm * 0.032 + rand() * 0.005, 0.2 + side * arm * 0.02 + arm * 0.006, 9, 0.3 + rand() * 0.7, "#16202a");
          }
        },
      });
      shore(p, { far: "#6a88a6", mid: "#2c483e", near: "#0b1812", haze: "#b2cce0", hazeAlpha: 0.5 });
      p.water({ top: "#78a8ce", deep: "#0c263a", reflect: 0.95, lines: 0.4 });
      p.finish(0.18, 0.35);
    },
  },
  {
    title: "Sails", line: "A fresh breeze, small clouds, and every boat is out.", event: "Fair-weather cumulus", tint: "#3a80c0", ripple: 3.2,
    paint(p, live) {
      p.sky([["#1a5cb4", 0], ["#4a8ed6", 0.3], ["#9ccae8", 0.52], ["#cee4ee", H0]]);
      live({
        box: sky(), place: "front", anim: { kind: "drift", period: 20, dx: 0.035, dy: 0 },
        draw: q => {
          for (const [x, y, w, h, seed] of [[0.2, 0.3, 0.22, 0.12, 21], [0.55, 0.22, 0.3, 0.14, 22], [0.86, 0.34, 0.18, 0.09, 23]] as const) {
            q.cloud(q.cumulus(x, y, w, h, seed), { dark: "#8096b8", lit: "#ffffff", light: [-0.4, -1], alpha: 1, soft: 0.8, base: y * q.H, rim: 0.3 });
          }
        },
      });
      shore(p, { far: "#7896b4", mid: "#2a4e3e", near: "#0b1a14", haze: "#b6d2e6", hazeAlpha: 0.5 });
      p.water({ top: "#5894c6", deep: "#082848", reflect: 0.6, lines: 1.6 });
      p.sail(0.48, 0.18, 14, "#ffffff", "#d0d8e0");
      p.sail(0.8, 0.34, 22, "#fff6ea", "#cfc6b8");
      p.sail(0.38, 0.07, 8, "#ffffff", "#d0d8e0");
      p.finish(0.17, 0.35);
    },
  },
  {
    title: "Glitter", line: "The sun breaks into a thousand points on the chop.", event: "Sun glitter", tint: "#6aa0c8", ripple: 3.5,
    paint(p, live) {
      p.sky([["#3476c6", 0], ["#86b6e0", 0.36], ["#e4eef2", H0]]);
      p.sun(0.5, 0.1, 16, "#ffffff", "#fff8e0", 0.8);
      shore(p, { far: "#9cb2c6", mid: "#4a6a6a", near: "#14242a", haze: "#dde8ee", hazeAlpha: 0.65 });
      p.water({ top: "#6a9cc2", deep: "#0a2640", reflect: 0.5, lines: 1.8 });
      p.road(0.5, 0.12, "#fff4d8", 0.3, 24, 500);
      p.sparkles(0.5, 0.12, 700, 25);
      for (const index of [0, 1]) live({ box: { x: 0, y: H0, w: 1, h: 1 - H0 }, place: "front", card: false, anim: { kind: "pulse", period: 0.9, phase: index * Math.PI, low: 0 }, draw: q => q.sparkles(0.5, 0.12, 380, 26 + index) });
      p.finish(0.17, 0.35);
    },
  },
  {
    title: "Thunderhead", line: "Noon builds a tower of cloud taller than the mountains.", event: "Cumulonimbus", tint: "#4a7ab0",
    paint(p, live) {
      p.sky([["#14529e", 0], ["#3c80cc", 0.34], ["#a2c4e0", H0]]);
      p.cloud(p.cumulus(0.56, 0.46, 0.4, 0.4, 27), { dark: "#5c6e90", lit: "#ffffff", light: [-0.5, -0.9], alpha: 1, soft: 0.8, base: 0.46 * p.H, rim: 0.25 });
      live({
        box: sky(), place: "front", anim: { kind: "drift", period: 22, dx: 0.04, dy: 0 },
        draw: q => q.cloud(q.cumulus(0.16, 0.36, 0.14, 0.06, 29), { dark: "#8096b8", lit: "#ffffff", light: [-0.4, -1], soft: 0.8, base: 0.36 * q.H }),
      });
      shore(p, { far: "#587896", mid: "#284638", near: "#0b1812", haze: "#aec6da", hazeAlpha: 0.5 });
      p.water({ top: "#5888b6", deep: "#082036", reflect: 0.9, lines: 0.6 });
      p.finish(0.17, 0.4);
    },
  },
  {
    title: "Passing shower", line: "A grey curtain of rain walks along the far shore.", event: "Rain curtain", tint: "#6a7a88", ripple: 2.4,
    paint(p, live) {
      p.sky([["#46566c", 0], ["#788696", 0.34], ["#c6c8c2", H0]]);
      p.glow(0.86, 0.36, 0.3, 0.2, "#fff0c8", 0.5);
      p.cloud(p.streaks(0.38, 0.12, 0.95, 0.18, 70, 30), { dark: "#323a48", lit: "#8a94a2", light: [0.5, -0.4], alpha: 0.95, squash: 0.45, soft: 6 });
      shore(p, { far: "#5a6878", mid: "#2c3a38", near: "#0d1513", haze: "#9ea6ae", hazeAlpha: 0.55 });
      p.water({ top: "#8894a0", deep: "#121a20", reflect: 0.8, lines: 1.2 });
      live({ box: { x: 0.34, y: 0.1, w: 0.28, h: 0.5 }, place: "front", anim: { kind: "fall", period: 0.55, dx: 0.015, dy: 0.1 }, draw: q => q.rain({ x: 0.34, y: 0.1, w: 0.28, h: 0.5 }, 0.15, 4, "#c8d0d8", 0.7, 31, q.ctx, 0.1) });
      p.finish(0.28, 0.45);
    },
  },
  {
    title: "Squall", line: "A shelf of cloud rolls in and the water goes dark ahead of it.", event: "Squall line", tint: "#3a4a48", ripple: 3.6,
    paint(p, live) {
      p.sky([["#161e24", 0], ["#2a363c", 0.28], ["#5a6c68", 0.48], ["#9aac98", H0]]);
      p.cloud(p.streaks(0.5, 0.29, 1.3, 0.07, 80, 32), { dark: "#1c2428", lit: "#74888a", light: [0, 1], alpha: 1, squash: 0.32, soft: 3, rim: 0.3 });
      p.cloud(p.streaks(0.5, 0.12, 1.3, 0.16, 60, 33), { dark: "#141a1e", lit: "#3a4448", light: [0, 1], alpha: 1, squash: 0.5, soft: 6 });
      p.rain({ x: -0.05, y: 0.3, w: 0.6, h: 0.34 }, -0.2, 3, "#9aaaa8", 0.5, 34);
      shore(p, { far: "#38464a", mid: "#1c2626", near: "#090f0e", haze: "#6a7c74", hazeAlpha: 0.65 });
      p.water({ top: "#4a5a58", deep: "#06090a", reflect: 0.55, lines: 3, light: "#d8e4e0" });
      live({ box: { x: -0.05, y: -0.2, w: 1.1, h: 1.2 }, place: "front", anim: { kind: "fall", period: 0.4, dx: -0.04, dy: 0.2 }, draw: q => q.rain({ x: -0.05, y: -0.2, w: 1.1, h: 1.2 }, -0.2, 1.2, "#d0dcd8", 0.35, 35, q.ctx, 0.2) });
      p.finish(0.3, 0.5);
    },
  },
  {
    title: "Lightning", line: "The storm stands over the lake and lights it from inside.", event: "Thunderstorm", tint: "#2e2448",
    paint(p, live) {
      p.sky([["#06050d", 0], ["#151226", 0.3], ["#2a2240", 0.5], ["#3c2e4a", H0]]);
      p.cloud(p.cumulus(0.5, 0.36, 1.3, 0.3, 36), { dark: "#141020", lit: "#4a3e6a", light: [0, 1], alpha: 1, soft: 4 });
      const strike = (q: Painter) => {
        q.glow(0.56, 0.3, 0.35, 0.2, "#b8a8ff", 0.5);
        q.bolt(0.56, 0.22, 0.5, H0 - 0.08, 37);
      };
      live({ box: WHOLE, place: "sky", anim: { kind: "flash", period: 4.2, at: 1 }, draw: strike });
      live({ box: WHOLE, place: "sky", card: false, anim: { kind: "flash", period: 5.3, at: 3.4 }, draw: q => { q.glow(0.24, 0.3, 0.3, 0.2, "#b8a8ff", 0.4); q.bolt(0.24, 0.26, 0.3, H0 - 0.12, 38, q.ctx, 0.8); } });
      shore(p, { far: "#18132a", mid: "#0d0a18", near: "#030208", haze: "#3a2e52", hazeAlpha: 0.4 });
      p.water({ top: "#282038", deep: "#020205", reflect: 0.9, lines: 1 });
      live({ box: { x: -0.05, y: -0.2, w: 1.1, h: 1.2 }, place: "front", card: false, anim: { kind: "fall", period: 0.35, dx: 0.02, dy: 0.2 }, draw: q => q.rain({ x: -0.05, y: -0.2, w: 1.1, h: 1.2 }, 0.1, 1.2, "#9a92c0", 0.3, 39, q.ctx, 0.2) });
      p.finish(0.32, 0.55);
    },
  },
  {
    title: "Sun shafts", line: "Light breaks through the clouds in slanting beams.", event: "Crepuscular rays", tint: "#b08a60",
    paint(p, live) {
      p.sky([["#36466a", 0], ["#767882", 0.3], ["#d0a272", 0.52], ["#eac48c", H0]]);
      p.glow(0.6, 0.22, 0.3, 0.2, "#ffe0a0", 0.6);
      const deck = p.streaks(0.5, 0.17, 1.4, 0.24, 160, 40, 2.4, false).filter(([x, y]) => Math.hypot(x / p.W - 0.6, (y / p.H - 0.24) * 1.7) > 0.075);
      p.cloud(deck, { dark: "#34344a", lit: "#ffd690", light: [0.1, 1], alpha: 1, soft: 1.2, squash: 0.5, rim: 0.5 });
      p.glow(0.6, 0.24, 0.08, 0.06, "#fff2c8", 0.8);
      live({ box: { x: 0, y: 0, w: 1, h: 1 }, place: "front", anim: { kind: "pulse", period: 6, phase: 0, low: 0.45 }, draw: q => q.rays(0.6, 0.24, 35, 145, 24, 1, "#ffe6b0", 0.4, 41) });
      shore(p, { far: "#7c6a6a", mid: "#3a3438", near: "#110d0f", haze: "#e0b282", hazeAlpha: 0.55 });
      p.water({ top: "#c09a70", deep: "#181216", reflect: 0.8, lines: 1 });
      p.road(0.55, 0.12, "#ffd890", 0.45, 42);
      p.finish(0.28, 0.45);
    },
  },
  {
    title: "Rainbow", line: "The rain moves east and leaves a double bow behind it.", event: "Double rainbow", tint: "#7a8aa0", ripple: 1.8,
    paint(p, live) {
      p.sky([["#2c3646", 0], ["#46546a", 0.3], ["#7e8c9c", 0.5], ["#b2bcc0", H0]]);
      p.cloud(p.streaks(0.5, 0.1, 1.2, 0.16, 50, 43), { dark: "#262e3a", lit: "#5a6474", light: [-0.5, 0.2], alpha: 0.9, squash: 0.5, soft: 6 });
      live({ box: WHOLE, place: "sky", anim: { kind: "pulse", period: 8, phase: -Math.PI / 2, low: 0.55 }, draw: q => q.rainbow(0.52, 0.95, 0.5, 0.6) });
      shore(p, { far: "#e6c07e", farFoot: "#8a8474", mid: "#5c7c38", near: "#18220e", haze: "#c4c2b2", hazeAlpha: 0.3, rim: "#fff0c0", rimAlpha: 0.15, lit: "#fff2c8", relief: 0.6 });
      p.water({ top: "#7a8a92", deep: "#10181a", reflect: 0.9, lines: 0.8 });
      live({ box: { x: -0.05, y: -0.2, w: 1.1, h: 1.2 }, place: "front", card: false, anim: { kind: "fall", period: 0.5, dx: 0.02, dy: 0.2 }, draw: q => q.rain({ x: -0.05, y: -0.2, w: 1.1, h: 1.2 }, 0.1, 0.9, "#e0e6ee", 0.25, 44, q.ctx, 0.2) });
      p.finish(0.26, 0.45);
    },
  },
  {
    title: "Sunset", line: "The clouds catch fire from underneath, and so does the lake.", event: "Sunset", tint: "#c0502a", ripple: 1.8,
    paint(p, live) {
      p.sky([["#140e36", 0], ["#3c1a5a", 0.15], ["#942a5c", 0.31], ["#e4563a", 0.44], ["#ff9a3c", 0.54], ["#ffd47c", H0]]);
      p.glow(0.62, 0.45, 0.75, 0.28, "#ff7a2a", 0.55);
      p.glow(0.62, 0.45, 0.24, 0.1, "#ffd890", 0.55);
      p.rays(0.62, 0.452, 200, 340, 22, 0.75, "#ffc078", 0.2, 45);
      const sky = { top: 0.04, bottom: 0.4, rows: 10, sun: [0.62, 0.45], dark: "#2a1236", warm: "#9a3450", far: "#ff5e6e", near: "#ffd476", cover: 0.62, seed: 46 } as const;
      p.bands(sky);
      live({ box: WHOLE, place: "sky", card: false, anim: { kind: "pulse", period: 9, phase: -Math.PI / 2, low: 0 }, draw: q => q.bands({ ...sky, undersides: true }) });
      p.sun(0.62, 0.452, 26, "#fff4cc", "#ff8a3a");
      live({
        box: { x: 0, y: 0.1, w: 1, h: 0.4 }, place: "front", anim: { kind: "fly", period: 20, dx: -0.55, dy: 0.05 },
        draw: q => {
          const rand = random(49);
          for (let i = 0; i < 7; i++) q.bird(0.62 + rand() * 0.16, 0.24 + rand() * 0.1, 6 + rand() * 4, 0.2 + rand() * 0.8, "#1c0812");
        },
      });
      shore(p, { far: "#4a1c3c", mid: "#2a0f26", near: "#0b040a", haze: "#ff8a50", hazeAlpha: 0.45, rim: "#ffc070", rimAlpha: 0.35, light: 1, relief: 0.4, lit: "#ff9a62" });
      p.water({ top: "#ff8648", deep: "#14060f", reflect: 0.92, lines: 0.7 });
      p.road(0.62, 0.05, "#ffc070", 0.95, 47, 700);
      for (const index of [0, 1]) live({ box: { x: 0, y: H0, w: 1, h: 1 - H0 }, place: "front", card: index === 0, anim: { kind: "pulse", period: 1.8, phase: index * Math.PI, low: 0.15 }, draw: q => q.road(0.62, 0.05, "#ffe2ae", 0.85, 80 + index, 380) });
      p.finish(0.24, 0.5);
    },
  },
  {    title: "Murmuration", line: "Ten thousand starlings fold the dusk into shapes.", event: "Starlings", tint: "#8a5a78",
    paint(p, live) {
      p.sky([["#18224c", 0], ["#46467a", 0.28], ["#be7a8c", 0.5], ["#f2a888", H0]]);
      p.moon(0.18, 0.16, 5, "#fff6e0", "#ffe0c0", 0.25, 0.2);
      for (const index of [0, 1, 2]) {
        live({ box: sky(), place: "front", card: index === 0, anim: { kind: "cycle", period: 6, index, count: 3 }, draw: q => q.murmuration(0.56 + index * 0.02, 0.27 - index * 0.015, 0.44 - index * 0.04, 0.24 + index * 0.02, 9000, 47 + index, "#120c18") });
      }
      shore(p, { far: "#3a3058", mid: "#20183a", near: "#090712", haze: "#c08092", hazeAlpha: 0.45 });
      p.water({ top: "#be8a98", deep: "#0c0918", reflect: 0.95, lines: 0.5 });
      p.finish(0.28, 0.5);
    },
  },
  {
    title: "Moonrise", line: "A huge copper moon lifts off the eastern hills.", event: "Full moon rising", tint: "#6a4a60",
    paint(p, live) {
      p.sky([["#0c1636", 0], ["#283260", 0.3], ["#7a5a7a", 0.5], ["#c47c6a", H0]]);
      p.stars(80, 8, 0, 0.3);
      p.moon(0.45, 0.35, 30, "#ffc283", "#ff9450", 1, 0.5);
      shore(p, { far: "#2a2848", mid: "#17152d", near: "#05040d", haze: "#8a6a82", hazeAlpha: 0.45 });
      p.water({ top: "#685070", deep: "#05050d", reflect: 0.85, lines: 0.8 });
      p.road(0.45, 0.04, "#ffb070", 0.8, 48, 600);
      for (const index of [0, 1]) live({ box: { x: 0, y: H0, w: 1, h: 1 - H0 }, place: "front", card: index === 0, anim: { kind: "pulse", period: 1.4, phase: index * Math.PI, low: 0.1 }, draw: q => q.road(0.45, 0.04, "#ffc890", 0.8, 90 + index, 320) });
      p.finish(0.3, 0.5);
    },
  },
  {
    title: "Far shore", line: "The town comes on, and every light draws a line to you.", event: "Town lights", tint: "#3a3048", ripple: 2.2,
    paint(p, live) {
      p.sky([["#040918", 0], ["#0c1834", 0.34], ["#1e2c4a", 0.54], ["#3a3650", H0]]);
      p.stars(160, 9, 0, 0.4);
      p.glow(0.66, H0, 0.4, 0.09, "#9a6a48", 0.6);
      shore(p, { far: "#0e1428", mid: "#080c18", near: "#020307", haze: "#3a3650", hazeAlpha: 0.4 });
      p.water({ top: "#1a1e34", deep: "#010208", reflect: 0.85, lines: 0.8 });
      p.lights(0.38, 0.98, H0 - 0.004, 130, 49);
      for (const index of [0, 1]) live({ box: { x: 0.3, y: H0 - 0.06, w: 0.75, h: 1 - H0 + 0.06 }, place: "front", card: false, anim: { kind: "pulse", period: 1.6, phase: index * Math.PI, low: 0 }, draw: q => q.lights(0.38, 0.98, H0 - 0.004, 130, 49, q.ctx, 100 + index) });
      p.finish(0.32, 0.5);
    },
  },
  {
    title: "Fireflies", line: "The shallows blink; the reeds are full of small green lamps.", event: "Fireflies", tint: "#1a3a2a",
    paint(p, live) {
      p.sky([["#020907", 0], ["#081814", 0.38], ["#163028", H0]]);
      p.stars(220, 10, 0, 0.45);
      shore(p, { far: "#0d1c18", mid: "#07130e", near: "#020604", haze: "#1a3a30", hazeAlpha: 0.4 });
      p.water({ top: "#0e2420", deep: "#010403", reflect: 0.85, lines: 0.5 });
      p.reeds(0, 0.3, 0.26, "#010302", 50);
      p.reeds(1, 0.2, 0.18, "#010302", 51);
      p.fireflies(60, 52);
      for (const index of [0, 1, 2]) live({ box: { x: 0, y: 0, w: 1, h: 1 }, place: "front", card: index === 0, anim: { kind: "cycle", period: 2.4, index, count: 3 }, draw: q => q.fireflies(70, 53 + index) });
      p.finish(0.32, 0.55);
    },
  },
  {
    title: "Star trails", line: "Stay long enough and the sky turns round the pole star.", event: "The turning sky", tint: "#14203e",
    paint(p, live) {
      p.sky([["#02030a", 0], ["#07102a", 0.4], ["#142044", H0]]);
      p.trails(0.56, 0.06, 900, 38, 54);
      p.glow(0.56, 0.06, 0.006, 0.006, "#ffffff", 0.9);
      live({ box: sky(), place: "front", card: false, anim: { kind: "streak", period: 5, at: 1.5, duration: 0.6, dx: 0.14, dy: 0.1 }, draw: q => q.meteor(0.3, 0.22, 36, 0.12, 2.2) });
      shore(p, { far: "#0a1020", mid: "#050a14", near: "#010206", haze: "#152246", hazeAlpha: 0.4 });
      p.water({ top: "#0c1430", deep: "#010208", reflect: 0.9, lines: 0.5 });
      p.finish(0.3, 0.55);
    },
  },
];

/** Degrees of the sun over the horizon at `hour` on a long summer day. */
const altitudeAt = (hour: number) => 52 * Math.sin((2 * Math.PI * (hour - 6.2)) / 24);

export const PLATES: readonly Plate[] = HOURS.map((hour, index) => {
  const alt = altitudeAt(index);
  return {
    index,
    label: `${String(index).padStart(2, "0")}:00`,
    title: hour.title,
    line: hour.line,
    facts: [
      ["Event", hour.event],
      ["Sun", alt >= 0 ? `${Math.round(alt)}° above the horizon` : `${Math.round(-alt)}° below the horizon`],
      ["Plate", `${String(index + 1).padStart(2, "0")} of 24`],
    ],
    tint: hour.tint,
    ripple: hour.ripple ?? 1.6,
    paint: hour.paint,
  };
});

/** Paints `plate` whole over `ctx`, at once: the still a card shows, its living parts at rest. */
export function paintStill(ctx: CanvasRenderingContext2D, plate: Plate): void {
  const p = new Painter(ctx, ctx.width, ctx.height);
  p.ripple = plate.ripple;
  const brush = deferred(p);
  plate.paint(brush, part => { if (part.card !== false) part.draw(brush); });
  p.work.run();
}

let cardScratch: CanvasRenderingContext2D | undefined;

/**
 * A card's still on `out`: the plate inset by `pad` px of transparent margin, its corners rounded
 * by `radius` px, its foot darkened under the caption.
 */
export function paintCard(out: CanvasRenderingContext2D, plate: Plate, pad: number, radius: number): void {
  const width = out.width - 2 * pad, height = out.height - 2 * pad;
  if (cardScratch?.width !== width || cardScratch.height !== height) cardScratch = new OffscreenCanvas(width, height).getContext("2d")!;
  const inner = cardScratch;
  inner.resetTransform();
  inner.clearRect(0, 0, width, height);
  paintStill(inner, plate);
  inner.resetTransform();
  const scrim = inner.createLinearGradient(0, height * 0.5, 0, height);
  scrim.addColorStop(0, "#00000000");
  scrim.addColorStop(1, "#00000070");
  inner.fillStyle = scrim;
  inner.fillRect(0, 0, width, height);
  out.resetTransform();
  out.globalCompositeOperation = "source-over";
  out.clearRect(0, 0, out.width, out.height);
  out.fillStyle = "#ffffff";
  out.beginPath();
  out.roundRect(pad, pad, width, height, radius);
  out.fill();
  out.globalCompositeOperation = "source-in";
  out.drawImage(inner, pad, pad);
  out.globalCompositeOperation = "source-over";
}

/** An open plate being painted: the work left, and how its sprites move once it is done. */
export interface OpenPainting { work: Work; parts: Live[] }

/**
 * Queues the painting of `plate` without its living parts over `ctx`, and of those parts each on a
 * bitmap of `sprites` (of any size, stretched over the part's box); nothing is drawn until its
 * work runs.
 */
export function paintOpen(ctx: CanvasRenderingContext2D, plate: Plate, sprites: readonly CanvasRenderingContext2D[]): OpenPainting {
  const work = new Work();
  const p = new Painter(ctx, ctx.width, ctx.height, WHOLE, work);
  p.ripple = plate.ripple;
  work.add(() => {
    ctx.resetTransform();
    ctx.clearRect(0, 0, ctx.width, ctx.height);
    p.base(ctx);
    p.land = p.layer(6);
  });
  const parts: Live[] = [];
  plate.paint(deferred(p), part => { if (parts.length < sprites.length) parts.push(part); });
  let hidden: CanvasRenderingContext2D | undefined;
  for (const [index, part] of parts.entries()) {
    const target = sprites[index]!;
    const q = new Painter(target, p.W, p.H, part.box, work);
    q.ripple = plate.ripple;
    work.add(() => {
      target.resetTransform();
      target.clearRect(0, 0, target.width, target.height);
      q.base(target);
    });
    part.draw(deferred(q));
    if (part.place !== "sky") continue;
    work.add(function* () {
      const copy = q.layer(5);
      q.blit(copy, target);
      yield;
      yield* q.reflect(target, copy, 0.85);
      if (!hidden) {
        // The hills and their reflections: what hides a part of the sky.
        hidden = p.layer(7);
        p.blit(hidden, p.land!);
        yield;
        yield* p.reflect(hidden, p.land!, 1, true);
      }
      yield;
      target.save();
      target.setTransform(q.sx / p.sx, 0, 0, q.sy / p.sy, -part.box.x * p.W * q.sx, -part.box.y * p.H * q.sy);
      target.globalCompositeOperation = "destination-out";
      paste(target, hidden, 0, 0);
      target.restore();
    });
  }
  return { work, parts };
}
/** Where a sprite is at `time`: its opacity and its shift, in % of its own box. */
export function animate(part: { box: Box; anim: Anim }, time: number): { opacity: number; x: number; y: number } {
  const a = part.anim, box = part.box;
  const shift = (dx: number, dy: number, opacity: number) => ({ opacity, x: (dx / box.w) * 100, y: (dy / box.h) * 100 });
  switch (a.kind) {
    case "cycle": return shift(0, 0, 0.5 + 0.5 * Math.cos(2 * Math.PI * (time / a.period - a.index / a.count)));
    case "pulse": return shift(0, 0, a.low + (1 - a.low) * (0.5 + 0.5 * Math.sin((2 * Math.PI * time) / a.period + a.phase)));
    case "fall": { const f = (time / a.period) % 1; return shift(a.dx * f, a.dy * f, 1); }
    case "drift": { const s = Math.sin((2 * Math.PI * time) / a.period); return shift(a.dx * s, a.dy * s, 1); }
    case "fly": { const f = (time / a.period) % 1; return shift(a.dx * (f - 0.5), a.dy * (f - 0.5), Math.min(1, f * 8, (1 - f) * 8)); }
    case "streak": {
      const u = ((((time - a.at) % a.period) + a.period) % a.period) / a.duration;
      if (u >= 1) return shift(0, 0, 0);
      return shift(a.dx * (u - 0.5), a.dy * (u - 0.5), Math.sin(Math.PI * u) ** 0.6);
    }
    case "flash": {
      const f = (((time - a.at) % a.period) + a.period) % a.period;
      const opacity = f < 0.06 ? 1 : f < 0.12 ? 0.2 : f < 0.2 ? 0.95 : f < 0.9 ? 0.95 * Math.exp(-(f - 0.2) * 7) : 0;
      return shift(0, 0, opacity);
    }
  }
}
