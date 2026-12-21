import type { BindableChild, Child, VNode } from "./jsx-runtime";
import { INLINE_TAG_NAMES } from "./inline-text";
import { isSignal } from "./signal";
import { labelOr } from "./reconciler/bindings";
import { accessibleProps } from "./reconciler/aria";
import { jsx } from "./jsx-runtime";
import { Button } from "./components/button";
import { Text } from "./components/text";
import { Icon } from "./components/icon";
import { Column, Row, View } from "./components/layout";
import { Pressable } from "./components/pressable";
import { Input } from "./components/input";
import { Checkbox, Progress, RadioGroup, Slider } from "./controls";
import { DatePicker } from "./extra-controls";
import { canonicalizeIntrinsicStyle } from "./intrinsic-style";
import { theme } from "./theme";
import { currentRenderScope, renderDirection, requestRender, resetScopedState, scopedState } from "./render-scope";

/**
 * HTML elements that are not single native nodes: the remaining `<input>` types,
 * `<form>`, `<fieldset>`, lists, tables and `<details>`. Each expands to Tarve
 * components with the browser's user-agent defaults. Uncontrolled elements keep
 * their state here, keyed by id, the way a browser keeps it in the DOM.
 */

export const HTML_ELEMENTS = new Set(["pre", "blockquote", "meter", "form", "fieldset", "legend", "ul", "ol", "li", "dl", "dt", "dd", "table", "thead", "tbody", "tfoot", "tr", "th", "td", "caption", "details", "summary"]);
export const HTML_INPUT_TYPES = new Set(["checkbox", "radio", "range", "date", "file", "color", "time"]);
const COLOR_PALETTE = ["#000000", "#ffffff", "#ef4444", "#f97316", "#eab308", "#22c55e", "#14b8a6", "#3b82f6", "#6366f1", "#a855f7", "#ec4899", "#78716c"];

const HTML_STATE = Symbol("tarve.htmlState");
/** The current render scope's element state; call during render and close over the result in handlers. */
function htmlState(): Map<string, unknown> {
  return scopedState(HTML_STATE, () => new Map<string, unknown>());
}
/** Sets `key` of the element state `htmlState()` gave, from a handler: the app renders it again. */
function keeper(state: Map<string, unknown>): (key: string, value: unknown) => void {
  const scope = currentRenderScope();
  return (key, value) => {
    state.set(key, value);
    requestRender(scope);
  };
}
/** Named values of a form, kept across renders like the DOM keeps field values. */
export function formValues(key: string): Map<string, FormValue> {
  const state = htmlState();
  const id = `form:${key}`;
  let values = state.get(id) as Map<string, FormValue> | undefined;
  if (!values) state.set(id, values = new Map());
  return values;
}
/** An uncontrolled element's value, kept across renders like the DOM keeps it. */
export function storedValue<T>(key: string, initial: T): T {
    const state = htmlState();
      return (state.has(key) ? state.get(key) : initial) as T;
}
/** Called while rendering: what keeps a new value of `key` from a handler, as `storedValue` reads it. */
export function valueKeeper(key: string): (value: unknown) => void {
    const keep = keeper(htmlState());
    return value => keep(key, value);
}
/** Forgets uncontrolled HTML element state (tests and remounts). */
export function resetHtmlState(): void {
    resetScopedState();
}

/**
 * What activating a `<label>` does to its control (HTML): focus it, or run the control's own
 * activation (a checkbox toggles, a button clicks).
 */
export type LabelActivation = "focus" | (() => void);
/** Names the native node a `<label>` labels for `id`, and what activating the label does to it. */
export type Labelable = (id: string, nativeId: string, activate?: LabelActivation) => void;

export type FormValue = string | boolean | string[];
export interface FormContext {
  values: Map<string, FormValue>;
  required: Set<string>;
  submit(): void;
}

interface ActiveApp {
  openFileDialog(options?: { filters?: { name: string; extensions: string[] }[] }): Promise<string | undefined>;
  openFilesDialog(options?: { filters?: { name: string; extensions: string[] }[] }): Promise<string[]>;
  update(): void;
}
const ACTIVE_APP = Symbol.for("tarve.activeApp");
function activeApp(): ActiveApp | undefined {
  return (globalThis as Record<symbol, ActiveApp | undefined>)[ACTIVE_APP];
}

function uncontrolled<T>(key: string, controlled: T | undefined, initial: T): T {
  if (controlled !== undefined) return controlled;
  const state = htmlState();
  return (state.has(key) ? state.get(key) : initial) as T;
}

function acceptFilters(accept: unknown): { name: string; extensions: string[] }[] | undefined {
  if (typeof accept !== "string" || !accept.trim()) return undefined;
  const extensions = accept.split(",").map(part => part.trim()).filter(part => part.startsWith(".")).map(part => part.slice(1));
  return extensions.length ? [{ name: "Accepted files", extensions }] : undefined;
}

/** `<input type="checkbox|radio|range|date|file">`. */
export function expandInput(props: Record<string, any>, key: string, form: FormContext | undefined, labelable: Labelable): VNode {
  const state = htmlState();
  const keep = keeper(state);
  const id = String(props.id ?? key);
  const name = props.name as string | undefined;
  const style = canonicalizeIntrinsicStyle(props.style);
  const record = (value: FormValue) => { if (form && name) form.values.set(name, value); };
  if (form && name && props.required) form.required.add(name);
  switch (props.type) {
    case "checkbox": {
      const checked = uncontrolled<boolean>(id, props.checked, props.defaultChecked === true);
      if (!form?.values.has(name ?? "")) record(checked);
      const change = (next: boolean) => { keep(id, next); record(next); props.onCheckedChange?.(next); props.onChange?.(String(next)); };
      labelable(id, id, () => { if (!props.disabled) change(!checked); });
      return Checkbox({ ...accessibleProps(props), id, style, label: props.label ?? props.ariaLabel ?? "", checked, disabled: props.disabled, onCheckedChange: change });
    }
    case "radio": {
      const group = `radio:${name ?? id}`;
      const value = String(props.value ?? "on");
      const selected = props.checked !== undefined ? (props.checked ? value : undefined) : uncontrolled<string | undefined>(group, undefined, props.defaultChecked ? value : undefined);
      if (props.checked === undefined && props.defaultChecked && !state.has(group)) state.set(group, value);
      if (selected === value) record(value);
      const choose = (next: string) => { keep(group, next); record(next); props.onChange?.(next); };
      // Its label names the radio itself, not the group holding it.
      const radio = `${id}/radio`;
      labelable(id, radio, () => { if (!props.disabled) choose(value); });
      return RadioGroup({ id, style, value: selected === value ? value : "", disabled: props.disabled,
        options: [{ ...accessibleProps(props), id: radio, value, label: props.label ?? props.ariaLabel ?? "" }], onValueChange: choose });
    }
    case "range": {
      // As a browser sanitizes them: a missing or non-numeric bound takes its default, a max below
      // min is min (a range with no room, as a video's before its duration is known), a bad step
      // (or "any") steps by 1, and the value is clamped into the range.
      const number = (raw: unknown, fallback: number) => { const parsed = typeof raw === "number" ? raw : raw == null || raw === "" ? NaN : Number(raw); return Number.isFinite(parsed) ? parsed : fallback; };
      const min = number(props.min, 0);
      const max = Math.max(min, number(props.max, 100));
      const rawStep = number(props.step, 1);
      const step = rawStep > 0 ? rawStep : 1;
      const fallback = min + (max - min) / 2;
      const value = Math.min(max, Math.max(min, number(uncontrolled<string | number>(id, props.value, props.defaultValue ?? fallback), fallback)));
      record(String(value));
      // `writing-mode: vertical-*` stands a range up (min at the bottom, as Chrome draws it).
      const vertical = /^vertical|^sideways/.test(String((style as Record<string, unknown>).writingMode ?? "")) || props.orient === "vertical";
      labelable(id, id, "focus");
      return Slider({ ...accessibleProps(props), id, style: rangeStyle(style), orientation: vertical ? "vertical" : "horizontal", value, min, max: max > min ? max : min + step, step, label: props.label ?? props.ariaLabel, disabled: props.disabled,
        onValueChange: next => { keep(id, next); record(String(next)); props.onChange?.(String(next)); } });
    }
    case "date": {
      const value = uncontrolled<string | undefined>(id, props.value, props.defaultValue);
      if (value) record(value);
      const open = (state.get(`${id}:open`) as boolean | undefined) ?? false;
      const month = (state.get(`${id}:month`) as string | undefined) ?? (value ?? new Date().toISOString()).slice(0, 7);
      labelable(id, `${id}-trigger`, "focus");
      // Its ARIA names the group a browser's date field is, the picker holding its button.
      return DatePicker({ ...accessibleProps(props), id, style, value, open, month, min: props.min, max: props.max, disabled: props.disabled, placeholder: props.placeholder ?? "yyyy-mm-dd",
        onOpenChange: next => { keep(`${id}:open`, next); },
        onMonthChange: next => { keep(`${id}:month`, next); },
        onValueChange: next => { keep(id, next); record(next); props.onChange?.(next); } });
    }
    case "color": {
      // HTML: always a lowercase #rrggbb, #000000 by default.
      const value = uncontrolled<string>(id, props.value, props.defaultValue ?? "#000000").toLowerCase();
      record(value);
      const open = (state.get(`${id}:open`) as boolean | undefined) ?? false;
      const pick = (next: string) => {
        const normalized = next.trim().toLowerCase();
        if (!/^#[0-9a-f]{6}$/.test(normalized)) return;
        keep(id, normalized);
        record(normalized);
        props.onChange?.(normalized);
      };
      const toggle = () => { keep(`${id}:open`, !open); };
      // Its label opens the palette, as a click on the swatch does.
      labelable(id, `${id}-swatch`, () => { if (!props.disabled) toggle(); });
      return Column({ id, gap: 6, style, children: [
        Row({ gap: 8, align: "center", children: [
          Pressable({ ...accessibleProps(props), id: `${id}-swatch`, disabled: props.disabled, control: { role: "button", label: props.label ?? props.ariaLabel ?? "Choose colour", expanded: open } as never,
            onClick: toggle,
            style: { width: 44, height: 24, radius: 4, borderWidth: 1, borderColor: theme.colors.border, background: value } }),
          Input({ id: `${id}-hex`, value, disabled: props.disabled, onChange: pick, style: { width: 100, fontFamily: "monospace" } }),
        ] }),
        ...(open ? [Row({ gap: 4, wrap: true, style: { width: 180 }, children: COLOR_PALETTE.map(color =>
          Pressable({ key: color, id: `${id}-${color.slice(1)}`, control: { role: "button", label: color } as never,
            onClick: () => { pick(color); keep(`${id}:open`, false); },
            style: { width: 24, height: 24, radius: 4, borderWidth: color === value ? 2 : 1, borderColor: color === value ? theme.colors.ring : theme.colors.border, background: color } })) } as never)] : []),
      ] } as never);
    }
    case "time": {
      // HTML: "HH:MM" (24-hour); anything else leaves the value empty.
      const value = uncontrolled<string>(id, props.value, props.defaultValue ?? "");
      const valid = /^([01]\d|2[0-3]):[0-5]\d$/.test(value);
      record(valid ? value : "");
      return Input({ id, value, placeholder: props.placeholder ?? "--:--", disabled: props.disabled,
        style: { width: 110, fontFamily: "monospace", ...(value && !valid ? { borderColor: theme.colors.destructive } : {}), ...style },
        onChange: next => {
          const digits = next.replace(/[^0-9]/g, "").slice(0, 4);
          const formatted = digits.length > 2 ? `${digits.slice(0, 2)}:${digits.slice(2)}` : digits;
          keep(id, formatted);
          const ok = /^([01]\d|2[0-3]):[0-5]\d$/.test(formatted);
          record(ok ? formatted : "");
          if (ok) props.onChange?.(formatted);
        },
        onSubmit: () => form?.submit() });
    }
    case "file": {
      const files = uncontrolled<string[]>(id, undefined, []);
      record(props.multiple ? files : files[0] ?? "");
      const label = files.length === 0 ? "No file chosen" : files.length === 1 ? files[0]!.split(/[\\/]/).pop()! : `${files.length} files`;
      const choose = () => {
        const app = activeApp();
        if (!app) throw new Error("<input type=\"file\"> needs a running app");
        const options = { filters: acceptFilters(props.accept) };
        const done = (paths: string[]) => {
          if (paths.length === 0) return;
          state.set(id, paths);
          record(props.multiple ? paths : paths[0]!);
          props.onFiles?.(paths);
          props.onChange?.(paths[0]!);
          app.update();
        };
        if (props.multiple) void app.openFilesDialog(options).then(done);
        else void app.openFileDialog(options).then(path => done(path ? [path] : []));
      };
      // Its label opens the file dialog, as a click on its button does.
      labelable(id, `${id}-choose`, () => { if (!props.disabled) choose(); });
      return Row({ id, gap: 8, align: "center", style, children: [
        Button({ ...accessibleProps(props), id: `${id}-choose`, variant: "outline", size: "sm", disabled: props.disabled, children: props.multiple ? "Choose files…" : "Choose file…",
          onClick: choose }),
        Text({ id: `${id}-name`, color: theme.colors.mutedForeground, children: label }),
      ] });
    }
  }
  throw new Error(`Unsupported input type: ${String(props.type)}`);
}

function childList(children: Child): Child[] {
  return (Array.isArray(children) ? children.flat(Infinity as 1) : [children]).filter(child => child != null && typeof child !== "boolean") as Child[];
}
function isElement(child: Child, type: string): child is VNode {
  return typeof child === "object" && child != null && !Array.isArray(child) && (child as VNode).type === type;
}
function isInline(child: Child): boolean {
  if (typeof child === "string" || typeof child === "number" || isSignal(child)) return true;
  return typeof child === "object" && child != null && !Array.isArray(child) && typeof (child as VNode).type === "string" && INLINE_TAG_NAMES.has((child as VNode).type as string);
}
/**
 * A block's content as CSS lays it out: each run of text and phrasing elements
 * (`strong`, `code`, `a`, …) becomes one line box, styled runs of a single text
 * node, instead of one block per element; nested blocks stay as they are.
 */
function flow(children: Child): Child {
  const items = childList(children);
  if (!items.some(child => typeof child === "object" && !isSignal(child)) || items.every(child => !isInline(child))) return children;
  const out: Child[] = [];
  let run: Child[] = [];
  const flush = () => {
    if (run.length) out.push(run.length === 1 && typeof run[0] !== "object" ? run[0]! : Text({ children: run } as never));
    run = [];
  };
  for (const child of items) {
    if (isInline(child)) run.push(child);
    else { flush(); out.push(child); }
  }
  flush();
  return out;
}
/** The elements a `<label>` can label (HTML "labelable elements"). */
const LABELABLE = new Set(["button", "input", "meter", "progress", "select", "textarea"]);
function isLabelable(child: Child): child is VNode {
  return typeof child === "object" && child != null && !Array.isArray(child) && !isSignal(child) && LABELABLE.has((child as VNode).type as string);
}
/**
 * The control a `<label>` without `htmlFor` labels, its first labelable child: its id, given
 * `id` when it has none, and the label's children holding it so.
 */
export function labelControl(children: BindableChild, id: string): { id: string; children: Child[] } | undefined {
  const items = childList(children as Child);
  const index = items.findIndex(isLabelable);
  if (index < 0) return undefined;
  const control = items[index] as VNode;
  if (control.props.id != null) return { id: String(control.props.id), children: items };
  const out = items.slice();
  out[index] = { ...control, props: { ...control.props, id } };
  return { id, children: out };
}
/** A label's children without the controls among them: the text that names its control. */
export function labelText(children: BindableChild): BindableChild {
  const items = childList(children as Child);
  return items.some(isLabelable) ? items.filter(item => !isLabelable(item)) : children;
}
function block(props: Record<string, any>, extra: Record<string, unknown>, children: Child, uaMargin?: { block: number; inline?: number }): VNode {
  return View({ ...(props.id ? { id: props.id } : {}), ...(uaMargin ? { uaMargin } : {}),
    ...(props.onFocusEnter ? { onFocusEnter: props.onFocusEnter } : {}), ...(props.onFocusLeave ? { onFocusLeave: props.onFocusLeave } : {}),
    ...accessibleProps(props), style: { ...extra, ...canonicalizeIntrinsicStyle(props.style) }, children } as never);
}

/**
 * `inert` of an element its parent's expansion builds (a list item, a legend, a cell): global, so
 * the node built for it takes it, as the reconciler gives it to the node an element expands to.
 */
function inertOf(props: Record<string, any> | undefined, held = false): { inert?: true } {
  return held || props?.inert === true ? { inert: true } : {};
}

/** Lists, tables, fieldsets and details, with Chromium's user-agent spacing. */
export function expandHtml(type: string, props: Record<string, any>, key: string): VNode {
  const children = props.children as Child;
  // The user-agent's inline-start side: list indents, markers and legends sit on the right right-to-left.
  const rtl = renderDirection(props.style?.textDirection) === "rtl";
  const start = rtl ? "right" : "left";
  switch (type) {
    case "pre":
      // User-agent: white-space: pre; font-family: monospace.
      return jsx("p", { ...props, style: { fontFamily: "monospace", whiteSpace: "pre", ...canonicalizeIntrinsicStyle(props.style) } });
    case "blockquote":
      return block(props, { direction: "column" }, children, { block: 1, inline: 40 });
    case "meter": {
      const min = Number(props.min ?? 0);
      const max = Number(props.max ?? 1);
      const value = Math.min(max, Math.max(min, Number(props.value ?? 0)));
      return Progress({ ...(props.id ? { id: props.id } : {}), ...accessibleProps(props), value: value - min, max: max - min, label: props.ariaLabel ?? props.title ?? "Meter",
        // Chrome's meter: a green bar in a light grey, rounded track.
        style: { width: 80, height: 16, radius: 3, background: "#e6e6e6", foreground: "#107c10", ...canonicalizeIntrinsicStyle(props.style) } } as never);
    }
    case "fieldset": {
      // As in browsers, the first <legend> sits on the top border, which stops
      // either side of it; the 2px groove border reads as a light grey line.
      const items = childList(children);
      const legend = items.find(child => isElement(child, "legend")) as VNode | undefined;
      const rest = items.filter(child => child !== legend);
      const legendProps = legend?.props as Record<string, any> | undefined;
      return block(props, { direction: "column", gap: 4, position: "relative", padding: { top: legend ? 10 : 6, right: 12, bottom: 10, left: 12 },
        margin: { left: 2, right: 2, top: legend ? 9 : 0 }, borderWidth: 1, borderColor: "#b4b4b4" }, [
        legend ? View({ ...(legendProps!.id ? { id: legendProps!.id } : {}), ...inertOf(legendProps), ...accessibleProps(legendProps!), style: { position: "absolute", top: -10, [start]: 8, padding: { left: 2, right: 2 }, background: theme.colors.background,
          ...canonicalizeIntrinsicStyle(legendProps!.style) }, children: Text({ children: legendProps!.children }) } as never) : null,
        // A disabled fieldset disables what it holds but its first legend (HTML).
        jsx(View, { control: { role: "group", label: textOf(legend) }, disabled: props.disabled === true || undefined,
          disableAutoDimming: props.disableAutoDimming === true || undefined, style: { direction: "column", gap: 4 }, children: rest }),
      ]);
    }
    case "legend":
      return Text({ ...(props.id ? { id: props.id } : {}), ...accessibleProps(props), style: canonicalizeIntrinsicStyle(props.style), children });
    case "ul":
    case "ol": {
      const items = childList(children);
      let number = Number(props.start ?? 1);
      return block(props, { direction: "column", padding: { [start]: 40 } }, items.map((item, index) => {
        if (!isElement(item, "li")) return item;
        const marker = type === "ul" ? "•" : `${number++}.`;
        const itemProps = item.props as Record<string, any>;
        return Row({ key: itemProps.id ?? index, ...inertOf(itemProps), align: "start", style: { width: "100%" }, children: [
          View({ style: { position: "absolute", [start]: -40, width: 34, align: "end" }, children: Text({ children: marker }) }),
          View({ ...(itemProps.id ? { id: itemProps.id } : {}), ...accessibleProps(itemProps), style: { flex: 1, direction: "column", ...canonicalizeIntrinsicStyle(itemProps.style) }, children: flow(itemProps.children) }),
        ] } as never);
      }), { block: 1 });
    }
    case "li":
      return block(props, { direction: "column" }, flow(children));
    case "dl":
      return block(props, { direction: "column" }, children, { block: 1 });
    case "dt":
      return block(props, { direction: "column" }, flow(children));
    case "dd":
      return block(props, { direction: "column", padding: { [start]: 40 } }, flow(children));
    case "details": {
      const id = String(props.id ?? key);
      const keep = keeper(htmlState());
      const open = uncontrolled<boolean>(id, props.open, false);
      const items = childList(children);
      const summary = items.find(child => isElement(child, "summary")) as VNode | undefined;
      const rest = items.filter(child => child !== summary);
      const toggle = () => { const next = !open; keep(id, next); props.onToggle?.(next); };
      return block({ ...props, id }, { direction: "column" }, [
        Pressable({ id: `${id}-summary`, ...inertOf(summary?.props as Record<string, any> | undefined), ...accessibleProps(summary?.props ?? {}),
          control: { role: "button", label: textOf(summary, "Details"), expanded: open } as never, onClick: toggle,
          style: { direction: "row", gap: 6, align: "center", radius: 0 }, children: [
            Icon({ name: open ? "chevron-down" : rtl ? "chevron-left" : "chevron-right", size: 12 } as never),
            ...(summary ? childList((summary.props as Record<string, any>).children).map(child => typeof child === "string" ? Text({ children: child }) : child) : [Text({ children: "Details" })]),
          ] }),
        ...(open ? rest : []),
      ]);
    }
    case "summary":
      return Text({ ...(props.id ? { id: props.id } : {}), ...accessibleProps(props), children });
    case "table":
      return expandTable(props);
    case "thead": case "tbody": case "tfoot": case "tr": case "th": case "td": case "caption":
      throw new Error(`<${type}> must be inside a <table>`);
  }
  throw new Error(`Unknown HTML element <${type}>`);
}

/**
 * The text of `child` as a control label, `fallback` while it is empty: a string, or its pieces
 * when a signal is part of it, which the reconciler keeps bound (the label follows the signal
 * without a render).
 */
export function textOf(child: BindableChild | undefined, fallback = ""): string | unknown[] {
  const parts: unknown[] = [];
  let bound = false;
  const collect = (item: BindableChild | undefined): void => {
    if (item == null || typeof item === "boolean") return;
    if (typeof item === "string" || typeof item === "number") parts.push(item);
    else if (isSignal(item)) { parts.push(item); bound = true; }
    else if (Array.isArray(item)) item.forEach(collect);
    else collect((item as VNode).props?.children as BindableChild);
  };
  collect(child);
  return bound ? labelOr(parts, fallback) : parts.join("") || fallback;
}

/** HTML tables lay out as a CSS grid of auto columns; `border-spacing: 2px`, cell padding 1px. */
function expandTable(props: Record<string, any>): VNode {
  /** `inert`: the row, or the row group holding it, is inert, and with it each of its cells. */
  const rows: { cells: VNode[]; style: Record<string, unknown>; section: string; inert: boolean }[] = [];
  let caption: VNode | undefined;
  // Text directly in a table, row group or row is no table content: the HTML parser moves each run
  // of it holding more than white space before the table ("foster parenting"), all into one text node.
  const fostered: unknown[] = [];
  const elements = (children: Child): Child[] => {
    const out: Child[] = [];
    let run: unknown[] = [];
    const end = () => {
      if (run.some(piece => isSignal(piece) || /[^\t\n\f\r ]/.test(String(piece)))) fostered.push(...run);
      run = [];
    };
    for (const child of childList(children)) {
      if (typeof child === "object" && !isSignal(child)) { end(); out.push(child); }
      else run.push(child);
    }
    end();
    return out;
  };
  const collect = (children: Child, section: string, inert: boolean) => {
    for (const child of elements(children)) {
      if (isElement(child, "caption")) caption = child;
      else if (isElement(child, "thead") || isElement(child, "tbody") || isElement(child, "tfoot")) {
        const groupProps = child.props as Record<string, any>;
        collect(groupProps.children, String(child.type), inert || groupProps.inert === true);
      } else if (isElement(child, "tr")) {
        const trProps = child.props as Record<string, any>;
        rows.push({ section, style: canonicalizeIntrinsicStyle(trProps.style) as Record<string, unknown>, inert: inert || trProps.inert === true,
          cells: elements(trProps.children).filter(cell => isElement(cell, "td") || isElement(cell, "th")) as VNode[] });
      } else throw new Error("table children must be caption, thead, tbody, tfoot or tr");
    }
  };
  collect(props.children, "tbody", false);
  // Columns: the widest row, counting colSpan and cells still spanning down from rows above.
  let columns = 1;
  const carried: number[] = [];
  for (const row of rows) {
    let width = 0;
    for (const cell of row.cells) width += Number((cell.props as Record<string, any>).colSpan ?? 1);
    const pending = carried.filter(rowsLeft => rowsLeft > 0).length;
    columns = Math.max(columns, width + pending);
    for (let i = 0; i < carried.length; i++) carried[i]!--;
    for (const cell of row.cells) {
      const span = Number((cell.props as Record<string, any>).rowSpan ?? 1);
      for (let c = 0; c < Number((cell.props as Record<string, any>).colSpan ?? 1); c++) if (span > 1) carried.push(span - 1);
    }
  }
  const cells = rows.flatMap((row, r) => row.cells.map((cell, c) => {
    const cellProps = cell.props as Record<string, any>;
    const header = cell.type === "th" || row.section === "thead";
    const { background } = row.style;
    const colSpan = Number(cellProps.colSpan ?? 1);
    const rowSpan = Number(cellProps.rowSpan ?? 1);
    const content = typeof cellProps.children === "object" && cellProps.children !== null && !Array.isArray(cellProps.children) && !isSignal(cellProps.children)
      && typeof (cellProps.children as VNode).type !== "string"
      ? cellProps.children
      : Text({ ...(header ? { weight: 700 } : {}), style: { textAlign: header ? "center" : "start" }, children: cellProps.children });
    return View({ key: `${r}:${c}`, ...(cellProps.id ? { id: cellProps.id } : {}), ...inertOf(cellProps, row.inert), ...accessibleProps(cellProps),
      style: { padding: 1, justify: "center", ...(colSpan > 1 ? { gridColumn: `span ${colSpan}` } : {}), ...(rowSpan > 1 ? { gridRow: `span ${rowSpan}` } : {}), ...(background ? { background } : {}), ...canonicalizeIntrinsicStyle(cellProps.style) },
      children: content } as never);
  }));
  const grid = View({ ...(props.id ? { id: props.id } : {}), ...accessibleProps(props), control: { role: "grid", label: textOf(caption, "Table") } as never,
    style: { display: "grid", columns: `repeat(${columns}, auto)`, gap: 2, padding: 2, justify: "start", ...canonicalizeIntrinsicStyle(props.style) }, children: cells } as never);
  // The caption is centred over the table's own width, as in CSS.
  // A table is as wide as its content (CSS display: table), not its container's
  // width as a block would be; a caption is centred over it.
  const table = caption
    ? View({ style: { display: "grid", columns: "auto", justify: "start" }, children: [Text({ ...inertOf(caption.props as Record<string, any>), style: { textAlign: "center", width: "100%" }, children: (caption.props as Record<string, any>).children }), grid] } as never)
    : grid;
  // A signal's text may be empty: then, as in a browser, nothing stands before the table.
  const before = fostered.length ? Text({ children: fostered, ...(fostered.some(isSignal) ? { collapseEmpty: true } : {}) } as never) : undefined;
  return Column({ align: "start", children: before ? [before, table] : [table] } as never);
}
/**
 * A range input's CSS as the slider's paint: `accent-color` is the filled part and the thumb's ring,
 * `appearance: none` drops the native track and fill (the element's own background shows, as in a
 * browser), `trackColor`/`thumbColor` come from its `::-webkit-slider-runnable-track`/`-thumb` rules.
 */
function rangeStyle(style: Record<string, any>): Record<string, any> {
  const { appearance, accentColor, trackColor, writingMode: _writing, ...rest } = style;
  const out: Record<string, any> = { ...rest };
  if (accentColor !== undefined && accentColor !== "auto") out.foreground = accentColor;
  if (appearance === "none") {
    out.foreground = "transparent";
    out.borderColor = trackColor ?? "transparent";
  } else if (trackColor !== undefined) out.borderColor = trackColor;
  return out;
}
