import type { VNode } from "../jsx-runtime";
import type { LayoutBox, LayoutDetail, LayoutSides, NativeNode } from "../protocol";
import { Button } from "../components/button";
import { Input } from "../components/input";
import { Column, Row } from "../components/layout";
import { Pressable } from "../components/pressable";
import { Scroll } from "../components/scroll";
import { Text } from "../components/text";
import { Window } from "../components/window";
import { darkTheme } from "../theme";
import { describeEntries, describeValue, flattenTree, nativeFields, type InspectorNode, type Rect } from "./tree";
import type { LoggedEvent } from "./inspector";
import type { OverlayToggles } from "./overlay";
import { parseStyleValue, styleValueCode } from "./style-edit";

export const INSPECTOR_ROWS_LIMIT = 600;
export const INSPECTOR_PICK_ID = "inspector-pick";
/** The field that adds a style property (`property: value`, Enter). */
export const INSPECTOR_STYLE_ADD_ID = "inspector-style-add";
export const INSPECTOR_REVERT_ALL_ID = "inspector-revert-all";
export const INSPECTOR_COPY_STYLE_ID = "inspector-copy-style";
/** The value field of a style property in the details panel. */
export const inspectorStyleFieldId = (key: string): string => `inspector-style-${key}`;
export const inspectorStyleRevertId = (key: string): string => `inspector-style-revert-${key}`;
export const inspectorOverlayToggleId = (name: keyof OverlayToggles): string => `inspector-overlay-${name}`;

type Palette = Record<"panel" | "border" | "muted" | "text" | "component" | "host" | "selected" | "badge" | "rendered"
  | "edited" | "editedRow" | "error" | "margin" | "border2" | "padding" | "content" | "boxText", string>;
let palette: Palette | undefined;

/** The window's colours, made when it first renders. */
function colors(): Palette {
  return palette ??= {
    panel: "#18181b", border: "#3f3f46", muted: "#a1a1aa", text: "#e4e4e7",
    component: "#c4b5fd", host: "#7dd3fc", selected: "#1e3a8a", badge: "#fbbf24", rendered: "#4ade80",
    edited: "#f59e0b", editedRow: "#78350f66", error: "#f87171",
    margin: "#f6b26b", border2: "#ffe599", padding: "#93c47d", content: "#6fa8dc", boxText: "#18181b",
  };
}
const MONO = "Cascadia Mono, Consolas, Menlo, DejaVu Sans Mono, monospace";

/** What the inspector window shows; the controller (inspector.ts) owns it. */
export interface InspectorViewModel {
  title: string;
  tree?: InspectorNode;
  expanded: ReadonlySet<string>;
  selected?: InspectorNode;
  renders: ReadonlyMap<string, number>;
  picking: boolean;
  commits: number;
  layout?: { box: LayoutBox | Rect; source: "layout" | "inspect" };
  /** The host node whose style the panel shows and edits: the selected one, or a component's first. */
  style?: {
    id: string;
    /** The node as the app rendered it (before the edits). */
    node: NativeNode;
    edits: Readonly<Record<string, unknown>>;
    /** The style prop of the component that rendered it. */
    authored?: { owner: string; style: Record<string, unknown> };
    detail?: LayoutDetail;
    error?: string;
    copied?: { code: string; error?: string };
  };
  /** Native node ids with style edits. */
  edited: ReadonlyMap<string, unknown>;
  overlays: OverlayToggles;
  events: readonly LoggedEvent[];
  eventsTotal: number;
  onPick(): void;
  onSelect(key: string): void;
  onToggle(key: string): void;
  onHoverRow(id: string | undefined): void;
  onExpandAll(): void;
  onCollapseAll(): void;
  onClearEvents(): void;
  onEditStyle(id: string, key: string, text: string): void;
  onRevertStyle(id: string, key: string): void;
  onRevertAll(): void;
  onCopyStyle(id: string): void;
  onToggleOverlay(name: keyof OverlayToggles): void;
}

function table(title: string, entries: readonly [string, string][]): VNode[] {
  if (!entries.length) return [];
  return [
    Text({ size: 11, weight: 600, color: colors().muted, style: { margin: { top: 10 } }, children: title }),
    ...entries.map(([key, value]) => Row({
      align: "start", gap: 8,
      children: [
        Text({ size: 12, color: colors().component, style: { width: 130, shrink: 0, fontFamily: MONO }, children: key }),
        Text({ size: 12, color: colors().text, style: { flex: 1, minWidth: 0, fontFamily: MONO }, children: value }),
      ],
    })),
  ];
}

function layoutEntries(layout: InspectorViewModel["layout"]): [string, string][] {
  if (!layout) return [["box", "not laid out (or not reported yet)"]];
  const { box, source } = layout;
  const out: [string, string][] = [["position", `${round(box.x)}, ${round(box.y)}`]];
  if ("borderWidth" in box) {
    out.push(["border box", `${round(box.borderWidth)} × ${round(box.borderHeight)}`], ["content", `${round(box.width)} × ${round(box.height)}`]);
  } else out.push(["size", `${round(box.width)} × ${round(box.height)}`]);
  out.push(["source", source === "layout" ? "native layout request" : "native inspect snapshot"]);
  return out;
}
const round = (value: number) => Math.round(value * 100) / 100;

const heading = (text: string, children: (VNode | null)[] = []): VNode => Row({
  gap: 6, align: "center", style: { margin: { top: 10 } },
  children: [Text({ size: 11, weight: 600, color: colors().muted, style: { flex: 1 }, children: text }), ...children],
});

/** A box model layer of the diagram: its name, its four sides and what it holds. */
function layer(name: string, color: string, sides: LayoutSides, inner: VNode): VNode {
  const side = (value: number) => Text({ size: 10, color: colors().boxText, style: { fontFamily: MONO, textAlign: "center", minWidth: 26 }, children: value ? String(round(value)) : "-" });
  return Column({
    gap: 0, style: { background: color, padding: { left: 4, right: 4, top: 1, bottom: 1 }, borderWidth: 1, borderColor: "#00000055", borderStyle: "dashed" },
    children: [
      Row({ children: [Text({ size: 9, color: colors().boxText, style: { width: 46 }, children: name }), Row({ flex: 1, justify: "center", children: side(sides.top) }), Row({ style: { width: 46 } })] }),
      Row({ align: "center", children: [side(sides.left), Column({ flex: 1, children: inner }), side(sides.right)] }),
      Row({ justify: "center", children: side(sides.bottom) }),
    ],
  });
}

/** The box model diagram of DevTools: margin, border, padding and content with their sizes. */
function boxModel(detail: LayoutDetail, layout: InspectorViewModel["layout"]): VNode {
  const box = layout?.box;
  const content = box && "borderWidth" in box ? { width: box.width, height: box.height }
    : box ? { width: box.width - detail.border.left - detail.border.right - detail.padding.left - detail.padding.right, height: box.height - detail.border.top - detail.border.bottom - detail.padding.top - detail.padding.bottom }
      : undefined;
  const size = Column({
    style: { background: colors().content, padding: 4, align: "center" },
    children: Text({ id: "inspector-box-content", size: 11, color: colors().boxText, style: { fontFamily: MONO }, children: content ? `${round(content.width)} × ${round(content.height)}` : "?" }),
  });
  return Column({
    id: "inspector-box-model", style: { margin: { top: 4 }, maxWidth: 420 },
    children: layer("margin", colors().margin, detail.margin, layer("border", colors().border2, detail.border, layer("padding", colors().padding, detail.padding, size))),
  });
}

/** A style value as the panel's field shows it: what `parseStyleValue` reads back the same. */
function fieldText(value: unknown): string {
  if (typeof value === "string") return parseStyleValue(value) === value ? value : JSON.stringify(value);
  return value === undefined ? "" : styleValueCode(value);
}

/** The node's resolved style with the inspector's edits, every property editable in place. */
function styleEditor(model: InspectorViewModel, target: NonNullable<InspectorViewModel["style"]>): VNode[] {
  const resolved = target.node.style as Record<string, unknown>;
  const keys = [...new Set([...Object.keys(resolved).filter(key => resolved[key] !== undefined), ...Object.keys(target.edits)])].sort();
  const rows = keys.map(key => {
    const edited = key in target.edits;
    const value = edited ? target.edits[key] : resolved[key];
    const note = !edited ? undefined : !(key in resolved) ? "added" : value === undefined ? `removed (was ${describeValue(resolved[key], 1)})` : `was ${describeValue(resolved[key], 1)}`;
    return Row({
      gap: 6, align: "center", style: { background: edited ? colors().editedRow : "transparent", radius: 3, padding: { left: 2, right: 2 } },
      children: [
        Text({ size: 12, color: edited ? colors().edited : colors().component, style: { width: 130, shrink: 0, fontFamily: MONO }, children: edited ? `${key} *` : key }),
        Input({
          id: inspectorStyleFieldId(key), value: fieldText(value), ...(value === undefined ? { placeholder: "(removed)" } : {}),
          style: { flex: 1, minWidth: 0, height: 22, fontSize: 12, fontFamily: MONO, padding: { left: 4, right: 4 } },
          onSubmit: text => model.onEditStyle(target.id, key, text),
        }),
        note ? Text({ size: 10, color: colors().muted, style: { maxWidth: 140, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }, children: note }) : null,
        edited ? Button({ id: inspectorStyleRevertId(key), size: "sm", variant: "ghost", onClick: () => model.onRevertStyle(target.id, key), children: "Revert" }) : null,
      ],
    });
  });
  const edits = Object.keys(target.edits).length;
  return [
    heading(`Computed style${edits ? ` (${edits} edited, live only)` : ""}`, [
      Button({ id: INSPECTOR_COPY_STYLE_ID, size: "sm", variant: "outline", onClick: () => model.onCopyStyle(target.id), children: "Copy as code" }),
      Button({ id: INSPECTOR_REVERT_ALL_ID, size: "sm", variant: "ghost", disabled: model.edited.size === 0, onClick: model.onRevertAll, children: "Revert all" }),
    ]),
    Text({ size: 10, color: colors().muted, children: "Enter applies a value (JSON, { top: 4 }, or text); an empty value removes the property. Nothing is saved to the source." }),
    ...rows,
    Input({
      id: INSPECTOR_STYLE_ADD_ID, placeholder: "property: value  (Enter adds it)",
      style: { height: 22, fontSize: 12, fontFamily: MONO, margin: { top: 4 }, padding: { left: 4, right: 4 } },
      onSubmit: text => {
        const at = text.indexOf(":");
        model.onEditStyle(target.id, at < 0 ? "" : text.slice(0, at), at < 0 ? "" : text.slice(at + 1));
      },
    }),
    target.error ? Text({ id: "inspector-style-error", size: 11, color: colors().error, children: target.error }) : null,
    target.copied ? Text({ id: "inspector-style-copied", size: 11, color: target.copied.error ? colors().error : colors().rendered, style: { fontFamily: MONO, whiteSpace: "pre-wrap" }, children: target.copied.error ? `Not copied (${target.copied.error}): ${target.copied.code}` : `Copied: ${target.copied.code}` }) : null,
  ].filter((item): item is VNode => item !== null);
}

/** Box model, overlay switches, authored and computed style of the panel's host node. */
function styleSections(model: InspectorViewModel): VNode[] {
  const target = model.style;
  if (!target) return [];
  const toggle = (name: keyof OverlayToggles, label: string) => Button({
    id: inspectorOverlayToggleId(name), size: "sm", variant: model.overlays[name] ? "default" : "outline", onClick: () => model.onToggleOverlay(name), children: label,
  });
  const authored = target.authored;
  return [
    heading("Box model · overlays in the app window", [toggle("boxModel", "Box model"), toggle("flex", "Flex"), toggle("grid", "Grid")]),
    target.detail ? boxModel(target.detail, model.layout) : Text({ size: 11, color: colors().muted, children: "Not laid out (or not reported yet)." }),
    ...table(authored ? `Authored style (style prop of <${authored.owner}>)` : "Authored style", authored ? describeEntries(authored.style) : [["(none)", "no component of the app's source rendered this node with a style prop"]]),
    ...styleEditor(model, target),
  ];
}

function details(model: InspectorViewModel): VNode[] {
  const node = model.selected;
  if (!node) return [Text({ size: 12, color: colors().muted, children: "Select a node in the tree, or pick one in the app window." })];
  const head = Text({ size: 15, weight: 600, color: node.kind === "component" ? colors().component : colors().host, children: node.kind === "component" ? `<${node.name}>` : node.name });
  if (node.kind === "component") {
    const frame = node.frame;
    const props = frame?.props ?? {};
    const children = props.children;
    return [
      head,
      ...table("Component", [
        ["renders", String(model.renders.get(frame?.key ?? "") ?? 0)],
        ["last commit", frame?.rendered === false ? "reused (memo)" : "rendered"],
        ["memo", String(frame?.memo ?? false)],
        ["path", frame?.path ?? ""],
        ["host nodes", (frame?.roots ?? []).join(", ") || "(none)"],
      ]),
      ...table("Props", [...describeEntries(props, ["children"]), ...(children !== undefined ? [["children", describeValue(children, 1)] as [string, string]] : [])]),
      ...table("Layout (first host node)", layoutEntries(model.layout)),
      ...styleSections(model),
    ];
  }
  const native = node.node!;
  return [
    head,
    ...table("Node", [["id", native.id], ...nativeFields(native)]),
    ...table("Layout", layoutEntries(model.layout)),
    ...styleSections(model),
  ];
}

function treeRows(model: InspectorViewModel): VNode[] {
  if (!model.tree) return [Text({ size: 12, color: colors().muted, children: "Waiting for the first render…" })];
  const { rows, truncated } = flattenTree(model.tree, model.expanded, INSPECTOR_ROWS_LIMIT);
  // Ids by row position: tree keys hold `/`, which anonymous child ids (`<id>/c`) use too.
  const out = rows.map((row, index) => {
    const selected = row.key === model.selected?.key;
    const renders = row.kind === "component" ? model.renders.get(row.key.slice(2)) : undefined;
    return Row({
      id: `tree-item-${index}`,
      gap: 2,
      style: { padding: { left: 4 + row.depth * 14 }, background: selected ? colors().selected : "transparent", radius: 4 },
      children: [
        Pressable({
          id: `tree-toggle-${index}`, focusable: false,
          style: { width: 16, align: "center" },
          ...(row.hasChildren ? { onClick: () => model.onToggle(row.key) } : {}),
          children: Text({ size: 11, color: colors().muted, children: row.hasChildren ? (row.expanded ? "-" : "+") : " " }),
        }),
        Pressable({
          id: `tree-row-${index}`, flex: 1, focusable: false,
          style: { direction: "row", gap: 8, padding: { top: 1, bottom: 1 } },
          onClick: () => model.onSelect(row.key),
          onHover: hovered => model.onHoverRow(hovered ? row.id : undefined),
          children: [
            Text({ size: 12, color: row.kind === "component" ? colors().component : colors().host, style: { fontFamily: MONO, whiteSpace: "nowrap" }, children: row.kind === "component" ? `<${row.label}>` : row.label }),
            renders !== undefined ? Text({ size: 11, color: colors().badge, style: { fontFamily: MONO }, children: `×${renders}` }) : null,
            row.kind === "host" && row.id !== undefined && model.edited.has(row.id) ? Text({ size: 10, color: colors().edited, children: "edited" }) : null,
          ],
        }),
      ],
    });
  });
  if (truncated) out.push(Text({ size: 11, color: colors().muted, children: `… ${truncated} more rows (collapse nodes to see them)` }));
  return out;
}

function eventRows(model: InspectorViewModel): VNode[] {
  if (!model.events.length) return [Text({ size: 11, color: colors().muted, children: "No events yet." })];
  return [...model.events].reverse().map(event => Text({
    id: `event:${event.seq}`, size: 11, color: colors().text, style: { fontFamily: MONO, whiteSpace: "pre-wrap" },
    children: `#${event.seq} ${new Date(event.time).toISOString().slice(11, 23)} ${event.type}${event.id ? ` #${event.id}` : ""}${event.detail ? ` ${event.detail}` : ""}`,
  }));
}

/** The inspector window: tree on the left, the selected node and the event log on the right. */
export function InspectorView(model: InspectorViewModel): VNode {
  const components = model.renders.size;
  return Window({
    title: model.title, width: 980, height: 700, minWidth: 560, minHeight: 360, theme: darkTheme,
    style: { background: colors().panel },
    children: Column({
      flex: 1, gap: 0,
      children: [
        Row({
          gap: 8, padding: 8, style: { borderWidth: { bottom: 1 }, borderColor: colors().border },
          children: [
            Button({ id: INSPECTOR_PICK_ID, size: "sm", variant: model.picking ? "default" : "outline", onClick: model.onPick, children: model.picking ? "Picking… (click a node)" : "Pick node" }),
            Button({ id: "inspector-expand", size: "sm", variant: "ghost", onClick: model.onExpandAll, children: "Expand all" }),
            Button({ id: "inspector-collapse", size: "sm", variant: "ghost", onClick: model.onCollapseAll, children: "Collapse" }),
            Text({ id: "inspector-summary", size: 12, color: colors().muted, style: { flex: 1, textAlign: "end" }, children: `${components} component${components === 1 ? "" : "s"} · commit ${model.commits}${model.edited.size ? ` · ${model.edited.size} node${model.edited.size === 1 ? "" : "s"} with style edits` : ""}` }),
          ],
        }),
        Row({
          flex: 1, align: "stretch", gap: 0,
          children: [
            Scroll({ id: "inspector-tree", flex: 1, padding: 6, style: { minWidth: 0, borderWidth: { right: 1 }, borderColor: colors().border }, children: Column({ gap: 0, children: treeRows(model) }) }),
            Column({
              flex: 1, gap: 0, style: { minWidth: 0 },
              children: [
                Scroll({ id: "inspector-details", flex: 1, padding: 10, children: Column({ gap: 2, children: details(model) }) }),
                Row({
                  gap: 8, padding: 6, style: { borderWidth: { top: 1, bottom: 1 }, borderColor: colors().border },
                  children: [
                    Text({ size: 11, weight: 600, color: colors().muted, style: { flex: 1 }, children: `Events (${model.eventsTotal})` }),
                    Button({ id: "inspector-clear-events", size: "sm", variant: "ghost", onClick: model.onClearEvents, children: "Clear" }),
                  ],
                }),
                Scroll({ id: "inspector-events", padding: 6, style: { height: 200 }, children: Column({ gap: 1, children: eventRows(model) }) }),
              ],
            }),
          ],
        }),
      ],
    }),
  });
}
