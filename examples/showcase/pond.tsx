// Pond: a gallery that floats. Twenty-four cards ride a real 2D wave simulation: the pointer leaves
// a wake, and each card rises, tilts, drifts and catches the light with the water under it, its
// neighbours giving way where the wake throws them together. Opening a card drops a stone: the card
// dips, leaps on a spring into the detail view, and the impact sends a ring that throws the other
// cards outwards; the open plate comes alive. Closing it drops it home, and the splash runs inwards.
// Every card keeps its own spring, so opening, closing or picking another card mid-flight carries
// on from where each card is and how fast it moves.
//
// The plates are painted once into bitmaps: a still per card, and for an open plate a larger still
// plus the sprites its living event moves, a few ms of each frame until it is done.
import { Column, Icon, ImageData, Row, Text, View, batch, signal, type AppHandle, type CanvasRenderingContext2D, type Signal, type Transform } from "@tarve/core";
import type { Effect, Frame, StageSize } from "./stage";
import { PLATES, SPRITES, animate, paintCard, paintOpen, rgbOf, type Live, type OpenPainting } from "./pond-art";
import { bitmap, paste } from "./pond-paint";
import { STEPS_PER_SECOND, Swell, Water, shade } from "./pond-water";

const LOOP = 14;
const COLS = 6, ROWS = 4;
/** Cells of the wave simulation; its image is stretched over the stage. */
const GRID_W = 240, GRID_H = 135;
const STEP = 1 / STEPS_PER_SECOND;
const SERIF = "Georgia";
const INK = "#f4ede2";
/** Resting plates are drawn this much larger than their card, so they stay sharp as it rises. */
const ART_SCALE = 1.2;
/**
 * Transparent px round a card's bitmaps: a tilted card's edge is then the soft edge painted in its
 * bitmap, not the hard edge of the quad it is drawn on.
 */
const PAD = 3;
/** How far a card's shadow reaches past it, in design px. */
const SHADOW_REACH = 30;
/** A card's caption, in design px: drawn on its own bitmap over the card's still. */
const CAPTION = {
  left: 11, bottom: 9, labelSize: 9, labelWeight: 600, labelTracking: 1.4, labelColor: "#ffffffb0",
  titleSize: 15, titleLine: 1.15, titleColor: "#fffaf2",
};

interface Rect { x: number; y: number; w: number; h: number }
interface Layout { width: number; height: number; unit: number; dpr: number; slots: Rect[]; detail: Rect }

function computeLayout(width: number, height: number, unit: number, dpr: number): Layout {
  const side = 64 * unit, top = 100 * unit, bottom = 62 * unit, gap = 20 * unit;
  const cardH = (height - top - bottom - gap * (ROWS - 1)) / ROWS;
  const cardW = Math.min((width - 2 * side - gap * (COLS - 1)) / COLS, cardH * 1.75);
  const left = (width - (cardW * COLS + gap * (COLS - 1))) / 2;
  const slots: Rect[] = [];
  for (let row = 0; row < ROWS; row++) {
    for (let col = 0; col < COLS; col++) slots.push({ x: left + col * (cardW + gap), y: top + row * (cardH + gap), w: cardW, h: cardH });
  }
  const detailH = height - 88 * unit;
  const detailW = Math.min(width - 300 * unit, detailH * 1.6);
  return { width, height, unit, dpr, slots, detail: { x: (width - detailW) / 2, y: (height - detailH) / 2, w: detailW, h: detailH } };
}

/** The pixel sizes of the bitmaps a layout shows. */
function bitmaps(layout: Layout) {
  const slot = layout.slots[0]!, scale = layout.dpr * ART_SCALE;
  const card = { width: Math.round(slot.w * scale), height: Math.round(slot.h * scale) };
  const open = { width: Math.round(layout.detail.w * layout.dpr), height: Math.round(layout.detail.h * layout.dpr) };
  const reach = SHADOW_REACH * layout.unit;
  return {
    card, scale, pad: (PAD * slot.w) / card.width,
    shadow: { width: Math.round(((slot.w + 2 * reach) * layout.dpr) / 4), height: Math.round(((slot.h + 2 * reach) * layout.dpr) / 4), reach },
    open, sprite: { width: Math.round(open.width / 2), height: Math.round(open.height / 2) },
  };
}

/** `slot` moved `p` of the way to `detail`; `p` overshoots both ends while a spring settles. */
function rectAt(slot: Rect, detail: Rect, p: number): Rect {
  return { x: slot.x + (detail.x - slot.x) * p, y: slot.y + (detail.y - slot.y) * p, w: slot.w + (detail.w - slot.w) * p, h: slot.h + (detail.h - slot.h) * p };
}

const clamp = (value: number, low = 0, high = 1) => Math.max(low, Math.min(high, value));
const easeOut = (value: number) => 1 - (1 - value) ** 3;
type Percent = `${number}%`;
const pct = (fraction: number): Percent => `${+(fraction * 100).toFixed(3)}%`;

/** Opening is underdamped, so the panel grows past its size and settles back. */
const LIFT = { stiffness: 185, damping: 16.5 };
const DIP = { stiffness: 520, damping: 30 };
/** The detail's lines: kicker, title, line, facts, and the close chip. */
const LINES = 5;

interface CardSignals {
  left: Signal<number>; top: Signal<number>; width: Signal<number>; height: Signal<number>;
  z: Signal<number>;
  body: Signal<Transform>; shadow: Signal<Transform>; shadowOpacity: Signal<number>;
  /** The light a tilted card catches, and the shade it turns into. */
  sheen: Signal<number>; shade: Signal<number>;
  caption: Signal<number>;
}

interface CardMotion {
  /** 0 in its slot, 1 open, and its velocity. */
  p: number; vp: number;
  /** 0 to 1 while pressed. */
  dip: number; vdip: number; dipTarget: number;
  /** How far the detail's typography has come in. */
  reveal: number;
  landed: boolean;
}

const cards: CardSignals[] = PLATES.map(() => ({
  left: signal(0), top: signal(0), width: signal(0), height: signal(0), z: signal(2),
  body: signal<Transform>({}), shadow: signal<Transform>({}), shadowOpacity: signal(0.5),
  sheen: signal(0), shade: signal(0), caption: signal(1),
}));
const dim = signal(0);

/** One of the two open panels: the plate it shows, painted large, with its sprites and its typography. */
interface PanelSignals {
  left: Signal<number>; top: Signal<number>; width: Signal<number>; height: Signal<number>;
  z: Signal<number>; radius: Signal<number>; opacity: Signal<number>; body: Signal<Transform>;
  scrim: Signal<number>;
  lines: { opacity: Signal<number>; transform: Signal<Transform> }[];
  kicker: Signal<string>; title: Signal<string>; line: Signal<string>;
  facts: { label: Signal<string>; value: Signal<string> }[];
  sprites: { left: Signal<Percent>; top: Signal<Percent>; width: Signal<Percent>; height: Signal<Percent>; opacity: Signal<number>; transform: Signal<Transform> }[];
}

const panels: PanelSignals[] = [0, 1].map(() => ({
  left: signal(0), top: signal(0), width: signal(0), height: signal(0), z: signal(0), radius: signal(10), opacity: signal(0), body: signal<Transform>({}),
  scrim: signal(0),
  lines: Array.from({ length: LINES }, () => ({ opacity: signal(0), transform: signal<Transform>({}) })),
  kicker: signal(""), title: signal(""), line: signal(""),
  facts: [0, 1, 2].map(() => ({ label: signal(""), value: signal("") })),
  sprites: Array.from({ length: SPRITES }, () => ({ left: signal<Percent>("0%"), top: signal<Percent>("0%"), width: signal<Percent>("100%"), height: signal<Percent>("100%"), opacity: signal(0), transform: signal<Transform>({}) })),
}));

interface Panel {
  /** The plate it holds, -1 for none. */
  plate: number;
  /** Its bitmaps hold that plate. */
  ready: boolean;
  /** How far it has faded in since it was painted. */
  fade: number;
  parts: Live[];
  /** When it was last shown, to give the longest unused one to a new plate. */
  used: number;
}

const state = {
  layout: computeLayout(1280, 720, 1, 1),
  motion: PLATES.map(restMotion),
  open: -1,
  /** The card a press began on, -1 for the open water, undefined with no press. */
  pressed: undefined as number | undefined,
  water: new Water(GRID_W, GRID_H),
  swell: new Swell(LOOP),
  pixels: new ImageData(GRID_W, GRID_H),
  context: undefined as CanvasRenderingContext2D | undefined,
  /** The layout the card bitmaps were set up for. */
  dressed: "",

  panels: [0, 1].map((): Panel => ({ plate: -1, ready: false, fade: 0, parts: [], used: 0 })),
  accumulator: 0,
  last: undefined as { x: number; y: number } | undefined,
  tint: [0, 0, 0] as [number, number, number],
  tintAmount: 0,
};

function restMotion(): CardMotion {
  return { p: 0, vp: 0, dip: 0, vdip: 0, dipTarget: 0, reveal: 0, landed: true };
}

/**
 * The painting of open plates, on this thread: no frame gives it more than this many ms (a unit of
 * the work or a strip of a bitmap at a time), so the stage keeps its pace while a plate is painted.
 */
const PAINT_BUDGET = 2.5;

/** A plate to paint for a panel; the bitmaps it is painted on, then copied to the panel's canvases a piece a frame. */
interface Job { panel: number; plate: number; urgent: boolean; painting?: OpenPainting; copies?: (() => void)[] }
const painter = {
  jobs: [] as Job[],
  hero: undefined as CanvasRenderingContext2D | undefined,
  sprites: [] as CanvasRenderingContext2D[],
};

function paint(panel: number, plate: number, urgent: boolean): void {
  const jobs = painter.jobs.filter(job => job.panel !== panel);
  const job: Job = { panel, plate, urgent };
  // A press goes first; a plate painted ahead that it interrupts starts over later.
  if (urgent && jobs[0] && !jobs[0].urgent) jobs[0] = { ...jobs[0], painting: undefined, copies: undefined };
  if (urgent) jobs.unshift(job); else jobs.push(job);
  painter.jobs = jobs;
}

/** Gives the painting its share of this frame. */
function painting(app: AppHandle): void {
  const job = painter.jobs[0];
  if (!job) return;
  const panel = state.panels[job.panel]!;
  if (panel.plate !== job.plate) { painter.jobs.shift(); return; }
  if (job.copies) {
    job.copies.shift()?.();
    if (job.copies.length) return;
    painter.jobs.shift();
    panel.parts = job.painting!.parts;
    const s = panels[job.panel]!;
    for (const [at, sprite] of s.sprites.entries()) {
      const part = panel.parts[at];
      sprite.opacity.value = 0;
      if (!part) continue;
      sprite.left.value = pct(part.box.x); sprite.top.value = pct(part.box.y);
      sprite.width.value = pct(part.box.w); sprite.height.value = pct(part.box.h);
    }
    panel.ready = true;
    return;
  }
  const size = bitmaps(state.layout);
  if (painter.hero?.width !== size.open.width || painter.hero.height !== size.open.height) {
    painter.hero = bitmap(size.open.width, size.open.height);
    painter.sprites = Array.from({ length: SPRITES }, () => bitmap(size.sprite.width, size.sprite.height));
  }
  job.painting ??= paintOpen(painter.hero, PLATES[job.plate]!, painter.sprites);
  if (!job.painting.work.run(PAINT_BUDGET)) return;
  // Done: onto the panel's canvases, a quarter of the plate or a sprite a frame.
  let canvases: CanvasRenderingContext2D[];
  try {
    canvases = [app.canvas(`pond-hero-${job.panel}`).getContext("2d"), ...job.painting.parts.map((_, at) => app.canvas(`pond-sprite-${job.panel}-${at}`).getContext("2d"))];
  } catch { return; }
  const [hero, ...sprites] = canvases as [CanvasRenderingContext2D, ...CanvasRenderingContext2D[]];
  const src = painter.hero, rows = Math.ceil(src.height / 4);
  job.copies = [0, 1, 2, 3].map(quarter => () => {
    const y = quarter * rows, h = Math.min(rows, src.height - y);
    hero.clearRect(0, y, src.width, h);
    paste(hero, src, 0, y, src.width, h, 0, y, src.width, h);
  });
  for (const [at, sprite] of sprites.entries()) {
    job.copies.push(() => {
      sprite.clearRect(0, 0, sprite.width, sprite.height);
      paste(sprite, painter.sprites[at]!, 0, 0);
    });
  }
}

/** Gives `plate` an open panel, painting it there unless one already holds it. */
function panelFor(plate: number, urgent = true): number {
  const held = state.panels.findIndex(panel => panel.plate === plate);
  if (held >= 0) return held;
  const showing = (panel: Panel) => panel.plate >= 0 && (state.open === panel.plate || Math.abs(state.motion[panel.plate]!.p) > 1e-3);
  // An empty panel first, then the one shown longest ago.
  const free = state.panels.map((panel, index) => ({ panel, index })).filter(({ panel }) => !showing(panel)).sort((a, b) => Number(a.panel.plate >= 0) - Number(b.panel.plate >= 0) || a.panel.used - b.panel.used);
  const index = free[0]?.index ?? (state.motion[state.panels[0]!.plate]!.p < state.motion[state.panels[1]!.plate]!.p ? 0 : 1);
  const panel = state.panels[index]!;
  Object.assign(panel, { plate, ready: false, fade: 0, parts: [] });
  const data = PLATES[plate]!, s = panels[index]!;
  s.kicker.value = `A Day of Light · ${data.label}`;
  s.title.value = data.title;
  s.line.value = data.line;
  for (const [at, fact] of s.facts.entries()) { fact.label.value = data.facts[at]![0]; fact.value.value = data.facts[at]![1]; }
  paint(index, plate, urgent);
  return index;
}

function toCells(x: number, y: number): [number, number] {
  const { width, height } = state.layout;
  return [(x / width) * (GRID_W - 1), (y / height) * (GRID_H - 1)];
}

function currentRect(index: number): Rect {
  return rectAt(state.layout.slots[index]!, state.layout.detail, state.motion[index]!.p);
}

function centreCells(rect: Rect): [number, number] {
  return toCells(rect.x + rect.w / 2, rect.y + rect.h / 2);
}

/** The card under a point, the open one and those in flight first. */
function hitTest(x: number, y: number): number {
  const order = state.motion.map((motion, index) => ({ index, rank: (index === state.open ? 10 : 0) + motion.p })).sort((a, b) => b.rank - a.rank);
  for (const { index } of order) {
    const rect = currentRect(index);
    if (x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h) return index;
  }
  return -1;
}

function closeCard(): void {
  const index = state.open;
  if (index < 0) return;
  state.open = -1;
  const [cx, cy] = centreCells(state.layout.slots[index]!);
  state.water.inwardRing(cx, cy, 34, 1.7, 0.42);
}

function openCard(index: number, app: AppHandle): void {
  closeCard();
  panelFor(index);
  state.open = index;
  const motion = state.motion[index]!;
  // The leap starts downwards: the card dips once more before it rises.
  motion.vp -= 2.4;
  motion.landed = false;
  const [cx, cy] = centreCells(currentRect(index));
  state.water.push(cx, cy, 3.4, -4.2);
}

function handlePointer(frame: Frame, app: AppHandle): void {
  const { pointer } = frame;
  if (pointer.pressed) {
    const hit = hitTest(pointer.x, pointer.y);
    state.pressed = hit;
    if (hit >= 0 && hit !== state.open) {
      state.motion[hit]!.dipTarget = 1;
      // Painting starts with the press, so the plate is likelier ready by the time it is open.
      panelFor(hit);
      const [cx, cy] = centreCells(currentRect(hit));
      state.water.push(cx, cy, 2.6, -1.1);
    } else if (hit < 0 && state.open < 0) {
      const [cx, cy] = toCells(pointer.x, pointer.y);
      state.water.push(cx, cy, 2.2, -1.6);
    }
  }
  if (pointer.released && state.pressed !== undefined) {
    const target = state.pressed;
    state.pressed = undefined;
    for (const motion of state.motion) motion.dipTarget = 0;
    if (target >= 0 && target !== state.open) openCard(target, app);
    else if (state.open >= 0) closeCard();
  }

  // The wake: the pointer presses the surface along the path it moved, more the faster it goes.
  const { width, height, unit } = state.layout;
  const inside = pointer.x >= 0 && pointer.y >= 0 && pointer.x <= width && pointer.y <= height;
  const last = state.last;
  state.last = inside ? { x: pointer.x, y: pointer.y } : undefined;
  if (!last || !inside || frame.dt <= 0) return;
  const dx = pointer.x - last.x, dy = pointer.y - last.y;
  const distance = Math.hypot(dx, dy);
  // A jump this far in one frame is the pointer changing hands (guide to user), not a movement.
  if (distance === 0 || distance > width * 0.25) return;
  const cellPx = width / (GRID_W - 1);
  const speed = distance / frame.dt / unit;
  const pieces = Math.ceil(distance / cellPx);
  const strength = 0.075 * Math.min(1.6, speed / 700) * (distance / cellPx / pieces);
  for (let piece = 1; piece <= pieces; piece++) {
    const t = piece / pieces;
    const [cx, cy] = toCells(last.x + dx * t, last.y + dy * t);
    state.water.push(cx, cy, 1.9, -strength);
  }
}

function stepMotion(): void {
  for (const [index, motion] of state.motion.entries()) {
    const target = index === state.open ? 1 : 0;
    motion.vp += (LIFT.stiffness * (target - motion.p) - LIFT.damping * motion.vp) * STEP;
    motion.p += motion.vp * STEP;
    motion.vdip += (DIP.stiffness * (motion.dipTarget - motion.dip) - DIP.damping * motion.vdip) * STEP;
    motion.dip += motion.vdip * STEP;
    if (Math.abs(motion.p - target) < 1e-4 && Math.abs(motion.vp) < 1e-3) { motion.p = target; motion.vp = 0; }
    if (target === 0 && !motion.landed && motion.p < 0.05 && motion.vp < 0) {
      motion.landed = true;
      const [cx, cy] = centreCells(state.layout.slots[index]!);
      state.water.push(cx, cy, 2.4, -0.9);
    }
    motion.reveal = index === state.open && motion.p > 0.55 ? Math.min(1, motion.reveal + STEP / 1.1) : Math.max(0, motion.reveal - STEP / 0.28);
  }
}

/** Sets a transform only when it differs: a new object of the same values would still repaint its subtree. */
function setTransform(target: Signal<Transform>, next: Transform): void {
  const current = target.value;
  const keys = new Set([...Object.keys(current), ...Object.keys(next)] as (keyof Transform)[]);
  for (const key of keys) {
    if (Math.abs((current[key] ?? 0) - (next[key] ?? 0)) > 1e-3) { target.value = next; return; }
  }
}

function setNumber(target: Signal<number>, next: number): void {
  if (Math.abs(target.value - next) > 1e-3) target.value = next;
}

/** What the water does to one card this frame, before its neighbours have their say. */
interface Float { rect: Rect; shiftX: number; shiftY: number; lift: number; scale: number; rotate: number; skewX: number; skewY: number; arc: number; facing: number; behind: number; afloat: number }

const swellAt = { h: 0, gx: 0, gy: 0 };
const floats: Float[] = [];
const bodies: Transform[] = [];

/**
 * Pushes apart neighbours that the wake throws into each other, so a card never covers the next
 * one's title: each overlapping pair gives way half each, along the row or the column.
 */
function yieldNeighbours(u: number): void {
  const extent = (f: Float) => {
    const tilt = ((Math.abs(f.rotate) + Math.abs(f.skewX) + Math.abs(f.skewY)) * Math.PI) / 180;
    return { x: (f.rect.w / 2) * f.scale + (f.rect.h / 2) * tilt, y: (f.rect.h / 2) * f.scale + (f.rect.w / 2) * tilt };
  };
  const gap = 6 * u;
  for (let pass = 0; pass < 3; pass++) {
    for (let index = 0; index < floats.length; index++) {
      const a = floats[index]!;
      if (a.afloat < 1) continue;
      const col = index % COLS, ea = extent(a);
      for (const [other, axis] of [[col < COLS - 1 ? index + 1 : -1, "x"], [index + COLS < floats.length ? index + COLS : -1, "y"]] as const) {
        const b = floats[other];
        if (!b || b.afloat < 1) continue;
        const eb = extent(b);
        if (axis === "x") {
          const overlap = a.rect.x + a.rect.w / 2 + a.shiftX + ea.x + gap - (b.rect.x + b.rect.w / 2 + b.shiftX - eb.x);
          if (overlap > 0) { a.shiftX -= overlap / 2; b.shiftX += overlap / 2; }
        } else {
          const overlap = a.rect.y + a.rect.h / 2 + a.shiftY + ea.y + gap - (b.rect.y + b.rect.h / 2 + b.shiftY - eb.y);
          if (overlap > 0) { a.shiftY -= overlap / 2; b.shiftY += overlap / 2; }
        }
      }
    }
  }
}

function updateCards(frame: Frame): void {
  const { water, swell } = state;
  const { unit: u, time } = frame;
  const focus = state.motion.reduce((most, motion) => Math.max(most, clamp(motion.p)), 0);
  setNumber(dim, focus * 0.62);
  for (const [index, motion] of state.motion.entries()) {
    const rect = currentRect(index);
    const [cx, cy] = centreCells(rect);
    const d = 4;
    const h = water.sample(cx, cy);
    const gx = (water.sample(cx + d, cy) - water.sample(cx - d, cy)) / (2 * d);
    const gy = (water.sample(cx, cy + d) - water.sample(cx, cy - d)) / (2 * d);
    swell.at(cx, cy, time, swellAt);
    const afloat = 1 - clamp(Math.abs(motion.p) * 1.6);
    const lift = clamp(h * 0.55 + swellAt.h * 0.7, -1.6, 1.6) * afloat;
    const slopeX = (gx * 7 + swellAt.gx * 22) * afloat, slopeY = (gy * 7 + swellAt.gy * 22) * afloat;
    const push = 640 * u * afloat;
    const arc = Math.sin(Math.PI * clamp(motion.p));
    const behind = index === state.open ? 0 : focus * (1 - clamp(motion.p));
    floats[index] = {
      rect, afloat, lift, arc, behind,
      shiftX: clamp(-gx * push, -32 * u, 32 * u), shiftY: clamp(-gy * push, -32 * u, 32 * u),
      scale: (1 + lift * 0.045) * (1 - motion.dip * 0.07) * (1 - behind * 0.045),
      rotate: clamp(slopeX * 2.2 - slopeY * 1, -5, 5) - arc * 1.6,
      skewX: clamp(-slopeY * 2, -4, 4), skewY: clamp(slopeX * 1.5, -4, 4),
      // Towards the light (upper left), a card's sheen brightens; turned away, it darkens.
      facing: slopeX * 0.6 + slopeY * 0.8 + lift * 0.08,
    };
  }
  yieldNeighbours(u);
  for (const [index, motion] of state.motion.entries()) {
    const s = cards[index]!, f = floats[index]!;
    const flying = motion.p !== 0 || motion.vp !== 0;
    setNumber(s.left, f.rect.x); setNumber(s.top, f.rect.y); setNumber(s.width, f.rect.w); setNumber(s.height, f.rect.h);
    const z = flying ? (index === state.open ? 200 : 60) + Math.round(clamp(motion.p, 0, 1.2) * 100) : 1;
    if (s.z.value !== z * 2) s.z.value = z * 2;
    const body: Transform = { x: f.shiftX, y: f.shiftY - f.arc * 6 * u, scale: f.scale, rotate: f.rotate, skewX: f.skewX, skewY: f.skewY };
    bodies[index] = body;
    setTransform(s.body, body);
    setTransform(s.shadow, { x: f.shiftX + (4 + f.lift * 5 + f.arc * 10) * u, y: f.shiftY + (12 + f.lift * 9 + f.arc * 26) * u, scale: f.scale * (0.97 + f.lift * 0.03 + f.arc * 0.03) });
    setNumber(s.shadowOpacity, clamp(0.5 + f.lift * 0.18 + f.arc * 0.2 - motion.dip * 0.25, 0.15, 0.9));
    const sheen = clamp(f.facing * 0.7 + f.arc * 0.25, 0, 0.75), shadow = clamp(-f.facing * 0.55, 0, 0.5) + f.behind * 0.15;
    setNumber(s.sheen, sheen > shadow ? sheen : 0);
    setNumber(s.shade, sheen > shadow ? 0 : shadow);
    setNumber(s.caption, 1 - clamp(motion.p * 4));

  }
}

/** The open panels follow their card, fade in over it once painted, and run its living event. */
function updatePanels(frame: Frame): void {
  const u = frame.unit;
  for (const [index, panel] of state.panels.entries()) {
    const s = panels[index]!;
    const motion = panel.plate >= 0 ? state.motion[panel.plate]! : undefined;
    const shown = motion !== undefined && (Math.abs(motion.p) > 1e-3 || motion.vp !== 0 || motion.reveal > 0);
    if (!motion || !shown) { setNumber(s.opacity, 0); continue; }
    panel.used = frame.time;
    if (panel.ready) panel.fade = Math.min(1, panel.fade + frame.dt * 4);
    const card = cards[panel.plate]!;
    setNumber(s.left, card.left.value); setNumber(s.top, card.top.value); setNumber(s.width, card.width.value); setNumber(s.height, card.height.value);
    if (s.z.value !== card.z.value + 1) s.z.value = card.z.value + 1;
    setNumber(s.radius, (10 + 8 * clamp(motion.p)) * u);
    setTransform(s.body, bodies[panel.plate]!);
    setNumber(s.opacity, Math.min(panel.fade, clamp(motion.p * 4)));
    setNumber(s.scrim, clamp((motion.p - 0.25) / 0.6));
    for (const [line, signals] of s.lines.entries()) {
      const shownLine = easeOut(clamp((motion.reveal - line * 0.11) / 0.5));
      setNumber(signals.opacity, shownLine);
      setTransform(signals.transform, { y: (1 - shownLine) * 22 * u });
    }
    if (!panel.ready) continue;
    for (const [at, part] of panel.parts.entries()) {
      const sprite = s.sprites[at]!, now = animate(part, frame.time);
      setNumber(sprite.opacity, now.opacity);
      setTransform(sprite.transform, { xPercent: now.x, yPercent: now.y });
    }
  }
}

function drawWater(frame: Frame, app: AppHandle): void {
  if (!state.context) {
    // The first frame may come before the view has mounted its canvas.
    try { state.context = app.canvas("pond-water").getContext("2d"); } catch { return; }
  }
  const top = state.motion.reduce((best, motion, index) => (motion.p > (state.motion[best]?.p ?? 0) ? index : best), -1);
  const target = top >= 0 ? PLATES[top]!.tint : undefined;
  const ease = 1 - Math.exp(-frame.dt * 3);
  if (target) {
    const rgb = rgbOf(target);
    for (let channel = 0; channel < 3; channel++) state.tint[channel] = state.tint[channel]! + (rgb[channel]! - state.tint[channel]!) * ease;
  }
  const amount = top >= 0 ? clamp(state.motion[top]!.p) : 0;
  state.tintAmount += (amount - state.tintAmount) * ease;
  shade(state.water, state.swell, frame.time, state.pixels.data, state.tint, state.tintAmount);
  state.context.putImageData(state.pixels, 0, 0);
}

/**
 * Once the canvases of a layout are mounted: paints each card's still, shadow, sheen, shade and
 * caption, once (the curtain still hides the stage on the first frames), and asks the painter for
 * the guide's two open plates.
 */
function dress(app: AppHandle): void {
  const { layout } = state, key = `${layout.width}x${layout.height}@${layout.dpr}`;
  if (state.dressed === key) return;
  const size = bitmaps(layout), u = layout.unit, slot = layout.slots[0]!;
  const contexts: CanvasRenderingContext2D[][] = [];
  try {
    for (const plate of PLATES) contexts.push(["shadow", "sheen", "shade", "caption", "art"].map(kind => app.canvas(`pond-${kind}-${plate.index}`).getContext("2d")));
  } catch { return; }
  state.dressed = key;
  painter.jobs = [];

  state.panels = [0, 1].map((): Panel => ({ plate: -1, ready: false, fade: 0, parts: [], used: 0 }));
  const radius = 10 * u * size.scale, pad = PAD;
  for (const [index, [shadow, sheen, shadeCtx, caption, art]] of contexts.entries()) {
    const plate = PLATES[index]!;
    // The shadow: the card's shape, blurred, at a quarter of the resolution.
    const q = shadow!.width / (slot.w + 2 * size.shadow.reach);
    shadow!.clearRect(0, 0, shadow!.width, shadow!.height);
    shadow!.filter = `blur(${12 * u * q}px)`;
    shadow!.fillStyle = "#000000c0";
    shadow!.beginPath();
    shadow!.roundRect(size.shadow.reach * q, size.shadow.reach * q, slot.w * q, slot.h * q, 10 * u * q);
    shadow!.fill();
    shadow!.filter = "none";
    for (const [ctx, stops] of [[sheen!, [["#fff6e6c0", 0], ["#fff6e630", 0.38], ["#fff6e600", 0.7]]], [shadeCtx!, [["#02060a30", 0], ["#02060ad0", 1]]]] as const) {
      ctx.clearRect(0, 0, ctx.width, ctx.height);
      const g = ctx.createLinearGradient(pad, pad, ctx.width - pad, ctx.height - pad);
      for (const [color, offset] of stops) g.addColorStop(offset, color);
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.roundRect(pad, pad, ctx.width - 2 * pad, ctx.height - 2 * pad, radius);
      ctx.fill();
    }
    // The caption, as the card's typography sets it, in the bitmap's px.
    const scale = caption!.width / slot.w, cu = u * scale, bottom = caption!.height - CAPTION.bottom * cu;
    caption!.clearRect(0, 0, caption!.width, caption!.height);
    caption!.textAlign = "left";
    caption!.textBaseline = "bottom";
    caption!.letterSpacing = `${CAPTION.labelTracking * cu}px`;
    caption!.font = `${CAPTION.labelWeight} ${CAPTION.labelSize * cu}px sans-serif`;
    caption!.fillStyle = CAPTION.labelColor;
    caption!.fillText(plate.label, CAPTION.left * cu, bottom - CAPTION.titleSize * CAPTION.titleLine * cu);
    caption!.letterSpacing = "0px";
    caption!.font = `italic ${CAPTION.titleSize * cu}px ${SERIF}`;
    caption!.fillStyle = CAPTION.titleColor;
    caption!.fillText(plate.title, CAPTION.left * cu, bottom - CAPTION.titleSize * (CAPTION.titleLine - 1) * 0.5 * cu);
    paintCard(art!, plate, pad, radius);
  }
  // The guide opens these two: painted ahead, so its panels are ready when it gets there.
  for (const plate of GUIDE_PLATES) panelFor(plate, false);
}

function fill(extra: object = {}) {
  return { position: "absolute" as const, left: 0, top: 0, width: "100%" as const, height: "100%" as const, ...extra };
}

/** A view the size of its box plus `pad` px all round. */
function outset(pad: number, extra: object = {}) {
  return { position: "absolute" as const, left: -pad, top: -pad, right: -pad, bottom: -pad, ...extra };
}

function Card({ index, s, size }: { index: number; s: CardSignals; size: ReturnType<typeof bitmaps> }) {
  const plate = PLATES[index]!;
  return (
    <View style={{ position: "absolute", left: s.left, top: s.top, width: s.width, height: s.height, zIndex: s.z }}>
      <View style={outset(size.shadow.reach, { opacity: s.shadowOpacity, transform: s.shadow })}>
        <canvas id={`pond-shadow-${index}`} width={size.shadow.width} height={size.shadow.height} style={fill()} />
      </View>
      <View style={fill({ transform: s.body })}>
        <View style={outset(size.pad)}>
          <canvas id={`pond-art-${index}`} width={size.card.width + 2 * PAD} height={size.card.height + 2 * PAD} style={fill()} ariaLabel={plate.title} />
        </View>
        <View style={fill({ opacity: s.caption })}>
          <canvas id={`pond-caption-${index}`} width={size.card.width} height={size.card.height} style={fill()} />
        </View>
        <View style={outset(size.pad, { opacity: s.sheen })}>
          <canvas id={`pond-sheen-${index}`} width={size.card.width + 2 * PAD} height={size.card.height + 2 * PAD} style={fill()} />
        </View>
        <View style={outset(size.pad, { opacity: s.shade })}>
          <canvas id={`pond-shade-${index}`} width={size.card.width + 2 * PAD} height={size.card.height + 2 * PAD} style={fill()} />
        </View>
      </View>
    </View>
  );
}

function OpenPanel({ index, s, size, u }: { index: number; s: PanelSignals; size: ReturnType<typeof bitmaps>; u: number }) {
  const [kicker, title, line, facts, close] = s.lines as [PanelSignals["lines"][number], PanelSignals["lines"][number], PanelSignals["lines"][number], PanelSignals["lines"][number], PanelSignals["lines"][number]];
  return (
    <View style={{ position: "absolute", left: s.left, top: s.top, width: s.width, height: s.height, zIndex: s.z, opacity: s.opacity }}>
      <View style={fill({ radius: s.radius, overflow: "hidden", transform: s.body })}>
        <canvas id={`pond-hero-${index}`} width={size.open.width} height={size.open.height} style={fill()} />
        {s.sprites.map((sprite, at) => (
          <View key={at} style={{ position: "absolute", left: sprite.left, top: sprite.top, width: sprite.width, height: sprite.height, opacity: sprite.opacity, transform: sprite.transform }}>
            <canvas id={`pond-sprite-${index}-${at}`} width={size.sprite.width} height={size.sprite.height} style={fill()} />
          </View>
        ))}
        <View style={fill({
          opacity: s.scrim,
          backgroundLayers: [
            { type: "linear", angle: 50, stops: [{ color: "#000000b0", offset: 0 }, { color: "#00000050", offset: 0.35 }, { color: "#00000000", offset: 0.62 }] },
            { type: "linear", angle: 180, stops: [{ color: "#00000038", offset: 0 }, { color: "#00000000", offset: 0.22 }] },
          ],
        })} />
        <Column gap={10 * u} style={{ position: "absolute", left: 48 * u, bottom: 44 * u, width: 560 * u }}>
          <View style={{ opacity: kicker.opacity, transform: kicker.transform }}>
            <Text size={11 * u} weight={600} color="#ffffffc0" style={{ letterSpacing: 3 * u, textTransform: "uppercase" }}>{s.kicker}</Text>
          </View>
          <View style={{ opacity: title.opacity, transform: title.transform }}>
            <Text size={76 * u} color={INK} style={{ fontFamily: SERIF, fontStyle: "italic", lineHeight: 1.02, letterSpacing: -1.5 * u }}>{s.title}</Text>
          </View>
          <View style={{ opacity: line.opacity, transform: line.transform, maxWidth: 440 * u }}>
            <Text size={18 * u} color="#f4ede2d8" style={{ fontFamily: SERIF, lineHeight: 1.4 }}>{s.line}</Text>
          </View>
          <Row gap={34 * u} style={{ opacity: facts.opacity, transform: facts.transform, margin: { top: 14 * u }, align: "start" }}>
            {s.facts.map((fact, at) => (
              <Column key={at} gap={4 * u} style={{ borderWidth: { top: 1 }, borderColor: "#ffffff38", padding: { top: 9 * u } }}>
                <Text size={10 * u} weight={600} color="#ffffff90" style={{ letterSpacing: 2 * u, textTransform: "uppercase" }}>{fact.label}</Text>
                <Text size={14 * u} color={INK}>{fact.value}</Text>
              </Column>
            ))}
          </Row>
        </Column>
        <Row gap={8 * u} style={{
          position: "absolute", top: 24 * u, right: 24 * u, height: 34 * u, padding: { left: 14 * u, right: 12 * u }, radius: 17 * u,
          background: "#0000003a", borderWidth: 1, borderColor: "#ffffff40", opacity: close.opacity, transform: close.transform,
        }}>
          <Text size={13 * u} weight={600} color={INK}>Close</Text>
          <Icon name="x" size={14 * u} color={INK} />
        </Row>
      </View>
    </View>
  );
}

function PondView(size: StageSize) {
  const layout = computeLayout(size.width, size.height, size.unit, size.dpr);
  state.layout = layout;
  const u = size.unit, sizes = bitmaps(layout);
  for (const [index, s] of cards.entries()) {
    const rect = currentRect(index);
    s.left.value = rect.x; s.top.value = rect.y; s.width.value = rect.w; s.height.value = rect.h;
  }
  const first = layout.slots[0]!, last = layout.slots[COLS - 1]!;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: size.width, height: size.height, pointerEvents: "none" }}>
      <canvas id="pond-water" width={GRID_W} height={GRID_H} style={{ position: "absolute", left: 0, top: 0, width: size.width, height: size.height }} ariaLabel="Pond" />
      <Row style={{ position: "absolute", left: first.x, top: 34 * u, width: last.x + last.w - first.x, align: "end" }}>
        <Column gap={6 * u} style={{ flex: 1 }}>
          <Text size={10 * u} weight={600} color="#ffffff70" style={{ letterSpacing: 3 * u, textTransform: "uppercase" }}>Twenty-four plates, one lake</Text>
          <Text size={30 * u} color={INK} style={{ fontFamily: SERIF, fontStyle: "italic", lineHeight: 1 }}>A Day of Light</Text>
        </Column>
        <Text size={11 * u} color="#ffffff70" style={{ letterSpacing: 2 * u }}>00:00 — 23:00</Text>
      </Row>
      {PLATES.map((plate, index) => <Card key={plate.index} index={index} s={cards[index]!} size={sizes} />)}
      {panels.map((s, index) => <OpenPanel key={`panel-${index}`} index={index} s={s} size={sizes} u={u} />)}
      <View style={{
        position: "absolute", left: 0, top: 0, width: size.width, height: size.height, zIndex: 100, opacity: dim,
        background: "#020406",
      }} />
    </View>
  );
}

/** The plates the guide opens: the green aurora at night, then the fiery sunset. */
const GUIDE_PLATES = [1, 18] as const;

// The guide, in design px of the 1280×720 stage: [time, x, y]. It stirs the wall, opens the aurora
// (top row), switches to the sunset from the strip of its card left of the panel (bottom row), and
// closes.
const KEYS: readonly (readonly [number, number, number])[] = [
  [0, -60, 300], [0.35, 190, 430], [0.7, 520, 478], [1.05, 840, 380], [1.35, 640, 236], [1.58, 400, 168], [1.75, 350, 164], [2.0, 350, 164],
  [2.8, 520, 380], [3.9, 700, 540], [4.8, 380, 640], [5.55, 112, 602], [5.8, 106, 596], [6.05, 106, 596],
  [6.9, 330, 520], [7.9, 700, 330], [8.6, 960, 150], [9.0, 1062, 84], [9.25, 1062, 84],
  [9.9, 1180, -70], [11.6, 520, -90], [13, -60, -40], [14, -60, 300],
];
const PRESSES: readonly (readonly [number, number])[] = [[1.78, 1.98], [5.83, 5.98], [9.05, 9.2]];

function guide(time: number): { x: number; y: number; down: boolean } {
  const t = ((time % LOOP) + LOOP) % LOOP;
  let index = 0;
  while (index < KEYS.length - 2 && t > KEYS[index + 1]![0]) index++;
  const a = KEYS[index]!, b = KEYS[index + 1]!;
  const span = b[0] - a[0];
  const s = (t - a[0]) / span;
  const h00 = 2 * s ** 3 - 3 * s ** 2 + 1, h10 = s ** 3 - 2 * s ** 2 + s, h01 = -2 * s ** 3 + 3 * s ** 2, h11 = s ** 3 - s ** 2;
  const point = (axis: 1 | 2) => h00 * a[axis] + h01 * b[axis] + span * (h10 * keyVelocity(index, axis) + h11 * keyVelocity(index + 1, axis));
  return { x: point(1), y: point(2), down: PRESSES.some(([from, to]) => t >= from && t < to) };
}

/** The guide's velocity through a key, as a time-scaled Catmull-Rom spline; a key held twice stands still. */
function keyVelocity(index: number, axis: 1 | 2): number {
  const at = KEYS[index]!, previous = KEYS[index - 1], next = KEYS[index + 1];
  if (!previous || !next) return 0;
  const same = (key: readonly number[]) => key[1] === at[1] && key[2] === at[2];
  if (same(previous) || same(next)) return 0;
  return (next[axis] - previous[axis]) / (next[0] - previous[0]);
}

export const pond: Effect = {
  id: "pond",
  title: "Pond",
  caption: "Move across the cards to stir the water; click one to drop it in.",
  background: "#060b0e",
  loop: LOOP,
  View: PondView,
  guide,
  enter() {
    state.motion = PLATES.map(restMotion);
    state.open = -1;
    state.pressed = undefined;
    state.water.reset();
    state.accumulator = 0;
    state.last = undefined;
    state.tint = [0, 0, 0];
    state.tintAmount = 0;
    state.context = undefined;
    state.dressed = "";
    dim.value = 0;
    for (const s of panels) s.opacity.value = 0;
  },
  frame(frame, app) {
    if (frame.width !== state.layout.width || frame.height !== state.layout.height || frame.dpr !== state.layout.dpr) state.layout = computeLayout(frame.width, frame.height, frame.unit, frame.dpr);
    dress(app);
    handlePointer(frame, app);
    state.accumulator += frame.dt;
    while (state.accumulator >= STEP) {
      state.accumulator -= STEP;
      stepMotion();
      state.water.step();
    }
    drawWater(frame, app);
    batch(() => { updateCards(frame); updatePanels(frame); });
    painting(app);
  },
};
