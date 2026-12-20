import type { LayoutDetail, LayoutSides, NativeNode } from "../protocol";
import type { Rect } from "./tree";

/** Which overlays the inspector draws over the selected node. */
export interface OverlayToggles { boxModel: boolean; flex: boolean; grid: boolean }

/** The selected node as the overlays need it: border boxes in window coordinates, insets from native layout. */
export interface OverlaySubject {
  id: string;
  label: string;
  node: NativeNode;
  box: Rect;
  detail: LayoutDetail;
  /** Right-to-left (inherited `textDirection`): a row runs from the right. */
  rtl: boolean;
  /** Its children in order, with their border boxes and margins (those laid out). */
  children: { node: NativeNode; box: Rect; margin: LayoutSides }[];
}

export interface FlexLine {
  /** The child ids on the line, in order. */
  items: string[];
  /** The line's box: the container's content box along the main axis, its items' margin boxes across. */
  box: Rect;
  /** The space between neighbouring items (gaps and distributed free space), and its size along the main axis. */
  gaps: { box: Rect; size: number }[];
}

type Palette = Record<"margin" | "border" | "padding" | "content" | "label" | "labelText" | "flex" | "flexLine" | "flexGap" | "grid" | "gridGap" | "area", string>;
let palette: Palette | undefined;

/** The overlays' colours, made when they are first drawn. */
function colors(): Palette {
  return palette ??= {
    margin: "#f6b26ba8", border: "#ffe599a8", padding: "#93c47d8c", content: "#6fa8dca8",
    label: "#1e293b", labelText: "#f8fafc",
    flex: "#a855f7", flexLine: "#a855f714", flexGap: "#a855f74d",
    grid: "#ec4899", gridGap: "#ec489940", area: "#f59e0b",
  };
}

function inset(box: Rect, sides: LayoutSides, sign: 1 | -1): Rect {
  return {
    x: box.x + sign * sides.left, y: box.y + sign * sides.top,
    width: Math.max(0, box.width - sign * (sides.left + sides.right)), height: Math.max(0, box.height - sign * (sides.top + sides.bottom)),
  };
}
function marginBox(box: Rect, margin: LayoutSides): Rect {
  return inset(box, margin, -1);
}
function contentBox(box: Rect, detail: LayoutDetail): Rect {
  return inset(inset(box, detail.border, 1), detail.padding, 1);
}
function round(value: number): number {
  return Math.round(value * 100) / 100;
}
function sidesText(sides: LayoutSides): string {
  const { top, right, bottom, left } = sides;
  if (top === right && top === bottom && top === left) return `${round(top)}`;
  return `${round(top)} ${round(right)} ${round(bottom)} ${round(left)}`;
}

/** Whether a node lays its children out as a flex container (native's default). */
export function isFlexContainer(node: NativeNode): boolean {
  const display = node.style.display;
  return display === undefined || display === "flex";
}

/**
 * The flex lines of a container from where its items were laid out: items follow each other
 * along the main axis, and a wrapping container starts a new line where an item's margin box
 * starts back before the previous one's end. Absolutely positioned children are not items.
 */
export function flexLines(subject: OverlaySubject): FlexLine[] {
  const { node, rtl } = subject;
  const direction = node.style.direction ?? (node.kind === "row" ? "row" : "column");
  const horizontal = direction.startsWith("row");
  const forward = (direction.endsWith("-reverse") !== (horizontal && rtl)) ? -1 : 1;
  const wraps = node.style.wrap === true || node.style.wrap === "reverse";
  const content = contentBox(subject.box, subject.detail);
  const items = subject.children
    .map((child, index) => ({ child, index, box: marginBox(child.box, child.margin) }))
    .filter(({ child }) => child.node.style.position !== "absolute" && child.node.style.display !== "none")
    .sort((a, b) => (a.child.node.style.order ?? 0) - (b.child.node.style.order ?? 0) || a.index - b.index);
  const start = (box: Rect) => horizontal ? box.x : box.y;
  const end = (box: Rect) => horizontal ? box.x + box.width : box.y + box.height;
  const groups: (typeof items)[] = [];
  for (const item of items) {
    const line = groups.at(-1);
    const previous = line?.at(-1);
    const backwards = previous !== undefined && (forward > 0 ? start(item.box) < end(previous.box) - 0.5 : end(item.box) > start(previous.box) + 0.5);
    if (!line || (wraps && backwards)) groups.push([item]); else line.push(item);
  }
  return groups.map(group => {
    const crossStart = Math.min(...group.map(item => horizontal ? item.box.y : item.box.x));
    const crossEnd = Math.max(...group.map(item => horizontal ? item.box.y + item.box.height : item.box.x + item.box.width));
    const box: Rect = horizontal
      ? { x: content.x, y: crossStart, width: content.width, height: crossEnd - crossStart }
      : { x: crossStart, y: content.y, width: crossEnd - crossStart, height: content.height };
    const gaps: FlexLine["gaps"] = [];
    for (let index = 1; index < group.length; index++) {
      const [a, b] = forward > 0 ? [group[index - 1]!.box, group[index]!.box] : [group[index]!.box, group[index - 1]!.box];
      const from = end(a), to = start(b);
      if (to - from < 0.5) continue;
      gaps.push({ size: to - from, box: horizontal ? { x: from, y: box.y, width: to - from, height: box.height } : { x: box.x, y: from, width: box.width, height: to - from } });
    }
    return { items: group.map(item => item.child.node.id), box, gaps };
  });
}

function rectNode(id: string, origin: { x: number; y: number }, box: Rect, style: NativeNode["style"], children: NativeNode[] = []): NativeNode {
  return {
    id, kind: "view", children,
    style: { position: "absolute", left: round(box.x - origin.x), top: round(box.y - origin.y), width: round(Math.max(0, box.width)), height: round(Math.max(0, box.height)), pointerEvents: "none", ...style },
  };
}
function label(id: string, text: string, style: NativeNode["style"], color = colors().label): NativeNode {
  return {
    id, kind: "text", text, children: [],
    style: { position: "absolute", background: color, foreground: colors().labelText, fontSize: 10, whiteSpace: "pre", padding: { left: 3, right: 3, top: 1, bottom: 1 }, radius: 2, pointerEvents: "none", ...style },
  };
}
/** A ring of `sides` widths inside `box`: a box model layer. */
function ring(id: string, origin: { x: number; y: number }, box: Rect, sides: LayoutSides, color: string): NativeNode | undefined {
  const widths = { top: Math.max(0, sides.top), right: Math.max(0, sides.right), bottom: Math.max(0, sides.bottom), left: Math.max(0, sides.left) };
  if (!widths.top && !widths.right && !widths.bottom && !widths.left) return undefined;
  return rectNode(id, origin, box, { borderWidth: widths, borderColor: color });
}

/**
 * The overlay nodes for the selected node, in window coordinates less `origin` (where the
 * overlay layer starts): the box model's margin, border, padding and content with a label of
 * their sizes, a flex container's lines and gaps, a grid's tracks, gaps, line numbers and items'
 * areas. All of it absolutely placed and transparent to the pointer.
 */
export function overlayNodes(prefix: string, subject: OverlaySubject, toggles: OverlayToggles, origin: { x: number; y: number }): NativeNode[] {
  let seq = 0;
  const id = (name: string) => `${prefix}-${name}-${seq++}`;
  const { box, detail } = subject;
  const out: NativeNode[] = [];
  if (toggles.boxModel) {
    const margin = marginBox(box, detail.margin);
    const padding = inset(box, detail.border, 1);
    const content = contentBox(box, detail);
    for (const layer of [
      ring(id("margin"), origin, margin, detail.margin, colors().margin),
      ring(id("border"), origin, box, detail.border, colors().border),
      ring(id("padding"), origin, padding, detail.padding, colors().padding),
      rectNode(id("content"), origin, content, { background: colors().content }),
    ]) if (layer) out.push(layer);
    const text = `${subject.label}  ${round(box.width)}×${round(box.height)}\n`
      + `margin ${sidesText(detail.margin)} · border ${sidesText(detail.border)} · padding ${sidesText(detail.padding)} · content ${round(content.width)}×${round(content.height)}`;
    const above = margin.y - origin.y >= 30;
    out.push(label(id("label"), text, { left: round(margin.x - origin.x), top: round(above ? margin.y - origin.y - 30 : margin.y + margin.height - origin.y) }));
  }
  if (toggles.grid && detail.grid) out.push(...gridNodes(id, subject, origin));
  if (toggles.flex && isFlexContainer(subject.node) && subject.children.length) out.push(...flexNodes(id, subject, origin));
  return out;
}

function flexNodes(id: (name: string) => string, subject: OverlaySubject, origin: { x: number; y: number }): NativeNode[] {
  const out: NativeNode[] = [rectNode(id("flex-container"), origin, contentBox(subject.box, subject.detail), { borderWidth: 1, borderColor: colors().flex, borderStyle: "dashed" })];
  flexLines(subject).forEach((line, index) => {
    out.push(rectNode(id("flex-line"), origin, line.box, { borderWidth: 1, borderColor: colors().flex, borderStyle: "dashed", background: colors().flexLine }));
    for (const gap of line.gaps) {
      out.push(rectNode(id("flex-gap"), origin, gap.box, { background: colors().flexGap }, gap.box.width >= 16 && gap.box.height >= 12
        ? [label(id("flex-gap-label"), `${round(gap.size)}`, { left: 0, top: 0 }, colors().flex)] : []));
    }
    out.push(label(id("flex-line-label"), `line ${index + 1}`, { left: round(line.box.x - origin.x), top: round(line.box.y - origin.y) }, colors().flex));
  });
  return out;
}

function gridNodes(id: (name: string) => string, subject: OverlaySubject, origin: { x: number; y: number }): NativeNode[] {
  const grid = subject.detail.grid!;
  const { x, y } = subject.box;
  // Logical order (CSS line 1 at the start edge: the right one right to left), physical edges.
  const columns = grid.columns.map(([start, end]) => [x + start, x + end] as const);
  const rows = grid.rows.map(([start, end]) => [y + start, y + end] as const);
  if (!columns.length || !rows.length) return [];
  const left = Math.min(...columns.map(([start]) => start)), right = Math.max(...columns.map(([, end]) => end));
  const top = rows[0]![0], bottom = rows.at(-1)![1];
  const out: NativeNode[] = [];
  const dashed = { borderColor: colors().grid, borderStyle: "dashed" as const };
  const byPosition = [...columns].sort((a, b) => a[0] - b[0]);
  byPosition.forEach(([start, end], index) => {
    out.push(rectNode(id("grid-column"), origin, { x: start, y: top, width: end - start, height: bottom - top }, { ...dashed, borderWidth: { left: 1, right: 1 } },
      [label(id("grid-column-size"), `${round(end - start)}px`, { top: 0, left: 2 }, colors().grid)]));
    const next = byPosition[index + 1];
    if (next && next[0] - end >= 0.5) out.push(rectNode(id("grid-gap"), origin, { x: end, y: top, width: next[0] - end, height: bottom - top }, { background: colors().gridGap }));
  });
  rows.forEach(([start, end], index) => {
    out.push(rectNode(id("grid-row"), origin, { x: left, y: start, width: right - left, height: end - start }, { ...dashed, borderWidth: { top: 1, bottom: 1 } },
      index ? [label(id("grid-row-size"), `${round(end - start)}px`, { top: 2, left: 0 }, colors().grid)] : []));
    const next = rows[index + 1];
    if (next && next[0] - end >= 0.5) out.push(rectNode(id("grid-gap"), origin, { x: left, y: end, width: right - left, height: next[0] - end }, { background: colors().gridGap }));
  });
  // Line numbers outside the grid where there is room: line N starts track N.
  const above = Math.max(0, top - origin.y - 14), before = Math.max(0, left - origin.x - 14);
  const columnEdges = [...columns.map(([start, end]) => subject.rtl ? end : start), subject.rtl ? columns.at(-1)![0] : columns.at(-1)![1]];
  columnEdges.forEach((edge, index) => out.push(label(id("grid-line"), `${index + 1}`, { left: round(edge - origin.x), top: round(above) }, colors().grid)));
  [...rows.map(([start]) => start), bottom].forEach((edge, index) => out.push(label(id("grid-line"), `${index + 1}`, { left: round(before), top: round(edge - origin.y) }, colors().grid)));
  /** The lines (`first/last`) of the tracks inside [from, to]. */
  const span = (from: number, to: number, tracks: readonly (readonly [number, number])[]): string => {
    const inside = tracks.flatMap(([start, end], index) => start >= from - 0.5 && end <= to + 0.5 ? [index] : []);
    return inside.length ? `${inside[0]! + 1}/${inside.at(-1)! + 2}` : "?";
  };
  for (const item of grid.items) {
    const area = { x: x + item.x, y: y + item.y, width: item.width, height: item.height };
    const name = item.id.includes("/") ? "" : `#${item.id} `;
    out.push(rectNode(id("grid-area"), origin, area, { borderWidth: 1, borderColor: colors().area, borderStyle: "dotted" },
      [label(id("grid-area-label"), `${name}row ${span(area.y, area.y + area.height, rows)} · col ${span(area.x, area.x + area.width, columns)}`, { right: 0, bottom: 0 }, colors().area)]));
  }
  return out;
}
