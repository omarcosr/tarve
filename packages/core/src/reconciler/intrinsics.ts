import { jsx, type Child, type ElementPointerEvent, type IntrinsicAnchorProps, type IntrinsicStyle, type VNode } from "../jsx-runtime";
import { canonicalizeIntrinsicStyle } from "../intrinsic-style";
import { Text } from "../components/text";
import { Image } from "../components/image";
import { Input, TextArea } from "../components/input";
import { Button } from "../components/button";
import { Link } from "../components/link";
import { Svg } from "../components/svg";
import { Scroll } from "../components/scroll";
import { Select } from "../select";
import { Progress, Separator } from "../controls";
import { Label } from "../form-controls";
import { INLINE_TAG_NAMES } from "../inline-text";
import { expandCanvas } from "../canvas";
import { expandScene, SCENE_KINDS } from "../scene";
import { expandAudio, expandVideo, mediaRequest, type MediaElementProps, type MediaRequest, type VideoElementProps } from "../media-element";
import { expandHtml, expandInput, formValues, HTML_ELEMENTS, HTML_INPUT_TYPES, labelControl, storedValue, valueKeeper, type FormContext, type Labelable } from "../html-elements";
import { currentRenderEpoch, currentRenderScope, onRenderScopeEnd, scopedState } from "../render-scope";
import type { NativeNode } from "../protocol";
import { accessibleProps, ARIA_PROPS } from "./aria";

/**
 * HTML intrinsic elements (`<h1>`, `<form>`, `<select>`, `<div style={{ overflow }}>`…)
 * rewritten as the Tarve component that renders them, with the browser's
 * user-agent defaults. The reconciler compiles the returned element in place.
 */

// `text` outside an <svg> stays the native text kind.
const svgIntrinsicElements = new Set(["path", "circle", "ellipse", "g", "line", "polygon", "polyline", "rect", "tspan", "textPath"]);
/** User-agent vertical margins in em (Chromium html.css). */
const UA_HEADING_MARGIN = { h1: 0.67, h2: 0.83, h3: 1, h4: 1.33, h5: 1.67, h6: 2.33 } as const;
const headingPreset = {
  h1: { size: 32, weight: 700 },
  h2: { size: 24, weight: 700 },
  h3: { size: 20, weight: 600 },
  h4: { size: 18, weight: 600 },
  h5: { size: 16, weight: 600 },
  h6: { size: 14, weight: 600 },
} as const;
/** Layout props a `<div>` accepts directly, as shorthands for its style. */
export const DIV_SHORTHANDS = ["gap", "padding", "flex", "align", "justify"] as const;

export function textContent(value: Child): string {
  if (Array.isArray(value)) return value.map(textContent).join("");
  if (value == null || typeof value === "boolean") return "";
  if (typeof value === "object") throw new Error("Text/Button children must be strings or numbers.");
  return String(value);
}

/**
 * What an element compiles inside, as HTML-AAM scopes landmarks: `"content"` is sectioning content
 * (`<article>`, `<aside>`, `<nav>`, `<section>`), `"landmark"` a `<main>` or an element with role
 * article, complementary, main, navigation or region.
 */
export type Sectioning = "landmark" | "content";

/** The sectioning inside both: sectioning content holds more than a landmark. */
export function innerSectioning(outer: Sectioning | undefined, inner: Sectioning | undefined): Sectioning | undefined {
  return outer === "content" ? outer : inner ?? outer;
}

/** The roles inside which a `<header>` or `<footer>` is no landmark (HTML-AAM). */
export const SECTIONING_ROLES: ReadonlySet<string> = new Set(["article", "complementary", "main", "navigation", "region"]);

/** What the reconciler lends an intrinsic element while it compiles. */
export interface IntrinsicContext {
  /** The enclosing `<form>`, if any. */
  form: FormContext | undefined;
  /** What it compiles inside, if anything (`Sectioning`). */
  sectioned: Sectioning | undefined;
  /** Names the native node a `<label htmlFor>` targets for `id`, and what activating the label does to it. */
  labelable: Labelable;
  /**
   * `labelable` for an `<input>` other than a text field (`expandInput`): kept with a reused memo,
   * so one no label names leaves its memo reusable.
   */
  control: Labelable;
  /** Ties a `<label>` to its `htmlFor` target. */
  label(targetId: string, labelId: string): void;
  /** A click of a `<label>` labelling `targetId`: its control's activation, none while that is disabled. */
  activateLabel(targetId: string): (event?: ElementPointerEvent) => void;
  /** Declares an `<audio>` element's native media. */
  media(id: string, request: MediaRequest): void;
}

export interface IntrinsicExpansion {
  element: VNode;
  /** A `<form>`: the element's descendants compile inside this form. */
  form?: FormContext;
  /** Sectioning: the element's descendants compile inside it. */
  sectioning?: Sectioning;
}

/** HTML's implicit ARIA roles of the elements that render as a block `div` (HTML-AAM). */
export const IMPLICIT_ROLES: Readonly<Record<string, string>> = {
  nav: "navigation", main: "main", header: "banner", footer: "contentinfo", aside: "complementary", search: "search",
  article: "article", section: "region", dialog: "dialog", figure: "figure", figcaption: "caption", address: "group", math: "math",
};
const SECTIONING: Readonly<Record<string, Sectioning>> = { article: "content", aside: "content", nav: "content", section: "content", main: "landmark" };
const nonBlank = (value: unknown) => value != null && String(value).trim() !== "";
const someNonBlank = (value: unknown) => Array.isArray(value) ? value.some(nonBlank) : nonBlank(value);

const expand = (element: VNode): IntrinsicExpansion => ({ element });

type FieldKind = "input" | "textarea";
interface FieldTexts {
  texts: Map<string, { kind: FieldKind; value: string }>;
  /** The node maps compiled in the pass of `epoch`. */
  compiled: ReadonlyMap<string, NativeNode>[];
  epoch: number;
}
const FIELD_TEXTS = Symbol("tarve.fieldTexts");
/** The stores by scope, read without creating one: apps without defaultValue fields pay one branch per compile. */
const fieldTextStores = new WeakMap<object, FieldTexts>();
let anyFieldTexts = false;
function fieldTexts(): FieldTexts {
  const scope = currentRenderScope();
  return scopedState(FIELD_TEXTS, () => {
    const store: FieldTexts = { texts: new Map(), compiled: [], epoch: 0 };
    onRenderScopeEnd(scope, epoch => dropAbsentFieldTexts(store, epoch));
    fieldTextStores.set(scope, store);
    anyFieldTexts = true;
    return store;
  }, scope);
}

/**
 * A field the pass's trees no longer hold forgets its text, as a removed DOM element does: mounted
 * again it starts at its defaultValue. A field of a reused memo subtree is in the nodes, not expanded.
 */
function dropAbsentFieldTexts(store: FieldTexts, epoch: number): void {
  if (store.epoch !== epoch) return;
  for (const [id, text] of store.texts) {
    if (!store.compiled.some(nodes => nodes.get(id)?.kind === text.kind)) store.texts.delete(id);
  }
  store.compiled = [];
}

/**
 * Called as a compile starts, with the map its nodes will fill. A store made later in the pass
 * keeps epoch 0, so that pass prunes nothing.
 */
export function noteCompiledNodes(nodes: ReadonlyMap<string, NativeNode>): void {
  if (!anyFieldTexts) return;
  const store = fieldTextStores.get(currentRenderScope());
  if (!store) return;
  const epoch = currentRenderEpoch();
  if (store.epoch !== epoch) { store.epoch = epoch; store.compiled = []; }
  store.compiled.push(nodes);
}

/**
 * An uncontrolled text field's value: its defaultValue, then the user's text, kept across
 * renders as the DOM keeps it. The store is taken at render time: change handlers run outside it.
 */
function fieldText(kind: FieldKind, id: string, defaultValue: string): { value: string; set(value: string): void } {
  const { texts } = fieldTexts();
  const kept = texts.get(id);
  return { value: kept?.kind === kind ? kept.value : defaultValue, set: value => { texts.set(id, { kind, value }); } };
}

/** The types a branch of expandIntrinsic tests, but for the headings, tested with `in` as their preset is. Made at first use. */
let expandedTypes: ReadonlySet<string> | undefined;
const scrolls = (value: unknown) => value === "auto" || value === "scroll";

/** Block elements that compile to no `div`, whose `overflow`, `overflowX` and `overflowY` a `div` around them takes. */
const SCROLLING_BLOCKS = new Set(["p", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "ul", "ol", "li", "dl", "dt", "dd", "blockquote", "details", "table"]);
/** What a scroll container's style gives the content it lays out; the rest is its box's, which stays put while that scrolls. */
const SCROLL_CONTENT = new Set(["display", "direction", "flexDirection", "wrap", "flexWrap", "gap", "rowGap", "columnGap", "align", "alignItems", "alignContent", "justify", "justifyContent", "justifyItems",
  "columns", "rows", "autoRows", "autoColumns", "autoFlow", "gridAutoFlow", "foreground", "color", "fontSize", "fontWeight", "fontFamily", "fontStyle", "fontVariantNumeric", "fontFeatureSettings",
  "letterSpacing", "wordSpacing", "tabSize", "lineHeight", "lineClamp", "whiteSpace", "wordBreak", "overflowWrap", "textAlign", "textIndent", "textTransform", "textOverflow", "textShadow", "textDirection",
  "textDecoration", "textDecorationStyle", "textDecorationColor", "textDecorationThickness", "textUnderlineOffset", "strokeWidth"]);
/** States the box is in: the text its content inherits takes their colour too. */
const STATE_STYLES = new Set(["hover", "focus", "focusVisible", "active", "disabled", "groupHover", "groupActive", "focusWithin", "inactive"]);
/** Styles for a state, theme or window size, whose keys divide as the element's own. */
const NESTED_STYLES = new Set([...STATE_STYLES, "dark", "contrastMore", "forcedColors", "notForcedColors", "rtl", "ltr",
  "sm", "md", "lg", "xl", "2xl", "portrait", "landscape", "pointerCoarse", "pointerFine", "motionReduce", "motionSafe"]);
/** `style` divided between a scroll container's box and its content. */
function divideStyle(style: Record<string, unknown>): [box: Record<string, unknown>, content: Record<string, unknown>] {
  const box: Record<string, unknown> = {}, content: Record<string, unknown> = {};
  for (const key in style) {
    const value = style[key];
    if (NESTED_STYLES.has(key) && value && typeof value === "object") {
      const [outer, inner] = divideStyle(value as Record<string, unknown>);
      if (STATE_STYLES.has(key)) box[key] = value;
      else if (Object.keys(outer).length) box[key] = outer;
      if (Object.keys(inner).length) content[key] = inner;
    } else if (key === "transition") box[key] = content[key] = value;
    else if (SCROLL_CONTENT.has(key) && !(key === "display" && value === "none")) content[key] = value;
    else {
      box[key] = value;
      // The box has the padding, in place of the element's user-agent one.
      if (key.startsWith("padding") && value !== undefined) content[key] = value && typeof value === "object" ? Object.fromEntries(Object.keys(value).map(side => [side, 0])) : 0;
    }
  }
  return [box, content];
}
/** Props of the element as a node, besides its `on*` handlers: a scroll container takes them, being the element. */
const NODE_PROPS = new Set(["id", "ref", ...ARIA_PROPS, "focusable", "autoFocus", "keepFocus", "draggable", "dropTarget", "fileDropTarget", "motionFrom", "motionWait", "followTail"]);

/**
 * `child` as the scroll container its overflow makes it: a `div` of its box, margins (its user-agent
 * ones too), id, ref, handlers and semantics, around the element laying out what it holds.
 */
function scrollBox(child: VNode, style: Record<string, unknown>, path: string, context: IntrinsicContext): VNode {
  const [box, content] = divideStyle(style);
  const outer: Record<string, unknown> = {}, own: Record<string, unknown> = {};
  // A `<details>`' onToggle is its own.
  for (const key in child.props) (NODE_PROPS.has(key) || (key.startsWith("on") && key !== "onToggle") ? outer : own)[key] = child.props[key];
  if (outer.id !== undefined) own.id = `${String(outer.id)}-content`;
  let inner = jsx(child.type, { ...own, style: content });
  for (let expanded: IntrinsicExpansion | undefined; typeof inner.type === "string" && (expanded = expandIntrinsic(inner, path, context)); ) inner = expanded.element;
  const { uaMargin, style: innerStyle } = inner.props as { uaMargin?: object; style?: Record<string, unknown> };
  if (innerStyle?.margin !== undefined && box.margin === undefined) box.margin = innerStyle.margin;
  // The em of a user-agent margin is the element's font size, which its content holds.
  if (uaMargin && typeof innerStyle?.fontSize === "number") box.fontSize = innerStyle.fontSize;
  inner = { ...inner, props: { ...inner.props, uaMargin: undefined, style: { ...innerStyle, margin: 0 } } };
  return jsx("div", { ...outer, ...(uaMargin ? { uaMargin } : {}), style: box, children: inner }, child.key);
}

/** The component element an intrinsic `child` compiles as; undefined when `child` is a native kind. */
export function expandIntrinsic(child: VNode, path: string, context: IntrinsicContext): IntrinsicExpansion | undefined {
  if (typeof child.type !== "string") return undefined;
  // `userAgentStyles: false`: no browser defaults (a page with a CSS reset, such as Tailwind's
  // preflight): headings and paragraphs inherit their font and have no margins. Read for every
  // type, before the types no branch tests return: a getter runs as often as it always did.
  const ua = (child.props as { userAgentStyles?: boolean }).userAgentStyles !== false;
  if (SCENE_KINDS.has(child.type)) return expand(expandScene(child.type, child.props as Record<string, any>, path));
  expandedTypes ??= new Set([
    ...INLINE_TAG_NAMES, ...HTML_ELEMENTS, ...svgIntrinsicElements, ...Object.keys(IMPLICIT_ROLES), "span", "p", "img", "form", "audio", "video", "canvas", "input",
    "textarea", "button", "a", "svg", "label", "select", "option", "progress", "hr", "div",
  ]);
  if (!expandedTypes.has(child.type) && !(child.type in headingPreset)) return undefined;
  if (SCROLLING_BLOCKS.has(child.type)) {
    const style = (child.props as { style?: Record<string, unknown> }).style;
    if (style && (scrolls(style.overflow) || scrolls(style.overflowX) || scrolls(style.overflowY))) return { element: scrollBox(child, style, path, context) };
    // Clipping takes no scroll container: overflowX/overflowY collapse into the element's own overflow, as a div's do.
    if (style && (style.overflowX !== undefined || style.overflowY !== undefined)) {
      const { overflow, overflowX = overflow, overflowY = overflow, ...rest } = style;
      return expandIntrinsic({ ...child, props: { ...child.props, style: { ...rest, overflow: (overflowX ?? "visible") === "visible" && (overflowY ?? "visible") === "visible" ? "visible" : "hidden" } } }, path, context);
    }
  }
  if (child.type in headingPreset) {
    const { userAgentStyles: _ua, ...props } = child.props as Parameters<typeof Text>[0] & { userAgentStyles?: boolean };
    const preset = headingPreset[child.type as keyof typeof headingPreset];
    return expand(Text({
      ...({ uaMargin: { block: ua ? UA_HEADING_MARGIN[child.type as keyof typeof headingPreset] : 0 } } as object),
      ...props,
      size: props.size ?? (ua ? preset.size : undefined),
      weight: props.weight ?? (ua ? preset.weight : undefined),
      style: canonicalizeIntrinsicStyle(props.style as IntrinsicStyle | undefined),
    }));
  }
  if (typeof child.type === "string" && child.type !== "span" && child.type !== "a" && child.type !== "label"
    && INLINE_TAG_NAMES.has(child.type) && !(child.type === "code" && child.props.code !== undefined)) {
    // A phrasing element outside a paragraph is an anonymous inline box.
    return expand(Text({ id: child.props.id, children: child }));
  }
  if ((child.type === "span" || child.type === "p")) {
    const { userAgentStyles: _ua, ...props } = child.props as Parameters<typeof Text>[0] & { userAgentStyles?: boolean };
    return expand(Text({ ...(child.type === "p" ? { uaMargin: { block: ua ? 1 : 0 } } : {}), ...props, style: canonicalizeIntrinsicStyle(props.style as IntrinsicStyle | undefined) } as never));
  }
  if (child.type === "img") {
    const props = child.props as Parameters<typeof Image>[0];
    const objectFit = (props.style as { objectFit?: string } | undefined)?.objectFit;
    const fit = props.fit ?? (objectFit === "scale-down" ? "contain" : objectFit) as typeof props.fit;
    return expand(Image({ ...props, ...(fit ? { fit } : {}), style: canonicalizeIntrinsicStyle(props.style) }));
  }
  if (child.type === "form") {
    const formProps = child.props as Record<string, any>;
    const values = formValues(String(formProps.id ?? path));
    const required = new Set<string>();
    const form: FormContext = {
      values, required,
      submit() {
        for (const name of required) {
          const value = values.get(name);
          if (value === undefined || value === "" || value === false || (Array.isArray(value) && value.length === 0)) {
            formProps.onInvalid?.(name);
            return;
          }
        }
        formProps.onSubmit?.(Object.fromEntries(values));
      },
    };
    return { element: jsx("div", { id: formProps.id, style: formProps.style, control: { role: "group", label: formProps.ariaLabel ?? "Form" },
      ...accessibleProps(formProps), children: formProps.children }), form };
  }
  if (child.type in IMPLICIT_ROLES) {
    const props = child.props as Record<string, any>;
    // HTML-AAM: a `<section>` is a region only with a name, an `<aside>` in sectioning content
    // complementary only with one, a `<header>`/`<footer>` a landmark only outside sectioning.
    const named = nonBlank(props.ariaLabel) || nonBlank(props["aria-label"]) || someNonBlank(props["aria-labelledby"])
      || nonBlank(props.aria?.label) || someNonBlank(props.aria?.labelledBy);
    const role = child.type === "section" ? (named ? "region" : undefined)
      : child.type === "aside" ? (named || context.sectioned !== "content" ? IMPLICIT_ROLES.aside : undefined)
      : (child.type === "header" || child.type === "footer") && context.sectioned ? undefined : IMPLICIT_ROLES[child.type];
    let element = role === undefined || props.role !== undefined ? props : { ...props, role };
    if (child.type === "dialog") {
      // A dialog without `open` is not rendered (HTML's `dialog:not([open])`), whatever its style.
      const { open, ...rest } = element;
      element = open ? rest : { ...rest, style: { ...rest.style, display: "none" } };
    }
    return { element: jsx("div", element, child.key), sectioning: SECTIONING[child.type] };
  }
  if (child.type === "audio") {
    const props = child.props as MediaElementProps;
    const id = String(props.id ?? path);
    context.media(id, mediaRequest(props));
    return expand(expandAudio(props, id));
  }
  if (child.type === "video") {
    const props = child.props as VideoElementProps;
    const id = String(props.id ?? path);
    context.media(id, { ...mediaRequest(props), video: true });
    return expand(expandVideo(props, id));
  }
  if (child.type === "canvas") {
    return expand(expandCanvas(child.props as Record<string, any>, path));
  }
  if (typeof child.type === "string" && HTML_ELEMENTS.has(child.type)) {
    // <meter> is labelable, as in HTML.
    if (child.type === "meter" && child.props.id !== undefined) context.labelable(String(child.props.id), String(child.props.id));
    return expand(expandHtml(child.type, child.props as Record<string, any>, path));
  }
  if (child.type === "input" && HTML_INPUT_TYPES.has(String(child.props.type))) {
    return expand(expandInput(child.props as Record<string, any>, path, context.form, context.control));
  }
  if (child.type === "input") {
    const props = child.props as Parameters<typeof Input>[0] & { name?: string; required?: boolean; defaultValue?: string };
    const form = context.form;
    const name = props.name;
    if (form && name) {
      form.values.set(name, props.value ?? form.values.get(name) ?? props.defaultValue ?? "");
      if (props.required) form.required.add(name);
    }
    const { name: _name, required: _required, defaultValue, ...rest } = props;
    const text = rest.value === undefined && defaultValue !== undefined ? fieldText("input", props.id ?? path, defaultValue) : undefined;
    return expand(Input({
      ...rest,
      ...(text ? { value: text.value } : {}),
      style: canonicalizeIntrinsicStyle(props.style),
      onChange: value => { text?.set(value); if (form && name) form.values.set(name, value); props.onChange?.(value); },
      onSubmit: value => { props.onSubmit?.(value); if (form) { if (name) form.values.set(name, value); form.submit(); } },
    }));
  }
  if (child.type === "textarea") {
    const props = child.props as Parameters<typeof TextArea>[0] & { name?: string; required?: boolean; defaultValue?: string };
    // In a form a named textarea submits its text, like a text input.
    const form = context.form;
    const name = props.name;
    if (form && name) {
      form.values.set(name, props.value ?? form.values.get(name) ?? props.defaultValue ?? "");
      if (props.required) form.required.add(name);
    }
    const { name: _name, required: _required, defaultValue, ...rest } = props;
    const text = rest.value === undefined && defaultValue !== undefined ? fieldText("textarea", props.id ?? path, defaultValue) : undefined;
    return expand(TextArea({
      ...rest,
      ...(text ? { value: text.value } : {}),
      style: canonicalizeIntrinsicStyle(props.style),
      onChange: value => { text?.set(value); if (form && name) form.values.set(name, value); props.onChange?.(value); },
    }));
  }
  if (child.type === "button") {
    const { type, ...props } = child.props as Parameters<typeof Button>[0] & { type?: "submit" | "button" | "reset" };
    const form = context.form;
    // Inside a form a button submits unless it is type="button", as in HTML.
    const submits = form && (type ?? "submit") === "submit";
    return expand(Button({ ...props, style: canonicalizeIntrinsicStyle(props.style),
      onClick: event => { props.onClick?.(event); if (submits) form!.submit(); } }));
  }
  if (child.type === "a") {
    const { ariaLabel, style, ...props } = child.props as IntrinsicAnchorProps;
    return expand(Link({
      ...props,
      label: ariaLabel,
      style: canonicalizeIntrinsicStyle(style),
    }));
  }
  if (child.type === "svg") {
    const props = child.props as Parameters<typeof Svg>[0];
    return expand(Svg({ ...props, style: canonicalizeIntrinsicStyle(props.style) }));
  }
  if (typeof child.type === "string" && svgIntrinsicElements.has(child.type)) {
    throw new Error(`SVG element <${child.type}> must be a child of <svg>.`);
  }
  if (child.type === "label") {
    const { htmlFor, ...rawProps } = child.props;
    const id = String(rawProps.id ?? path);
    const props = rawProps as Parameters<typeof Label>[0];
    // Without `htmlFor` a label labels the first control inside it (HTML).
    const nested = htmlFor ? undefined : labelControl(props.children, `${id}/control`);
    const target = htmlFor ? String(htmlFor) : nested?.id;
    if (target === undefined) return expand(Label({ ...props, id, style: canonicalizeIntrinsicStyle(props.style) }));
    context.label(target, id);
    // Activating the label activates its control; a click on the control itself is the control's alone.
    const activate = context.activateLabel(target);
    return expand(Label({ ...props, id, ...(nested ? { children: nested.children } : {}), style: canonicalizeIntrinsicStyle(props.style),
      onClick: event => { props.onClick?.(event); activate(event); }, ...({ focusable: false } as object) }));
  }
  if (child.type === "select") {
    const { children, onChange, onValueChange, name, required, defaultValue, ...rawProps } = child.props;
    const id = String(rawProps.id ?? path);
    const optionNodes = Array.isArray(children) ? children.flat(Infinity) : [children];
    const options = optionNodes
      .filter(option => option != null && option !== false && option !== true)
      .map(option => {
        if (typeof option !== "object" || Array.isArray(option) || option.type !== "option") {
          throw new Error("select children must be option elements.");
        }
        if (option.props.value === undefined) throw new Error("option requires a value.");
        return {
          value: String(option.props.value),
          label: textContent(option.props.children),
          disabled: option.props.disabled === true,
        };
      });
    context.labelable(id, `${id}-trigger`, "focus");
    const props = rawProps as Omit<Parameters<typeof Select>[0], "options" | "id" | "onValueChange">;
    // As in HTML, an uncontrolled select shows defaultValue or its first enabled
    // option, keeps the user's choice, and submits it with its form under `name`.
    const form = context.form;
    const key = `select:${id}`;
    const value: string | undefined = props.value
      ?? (form && name && form.values.has(name) ? String(form.values.get(name)) : undefined)
      ?? storedValue<string | undefined>(key, defaultValue ?? options.find(option => !option.disabled)?.value);
    if (form && name) {
      form.values.set(name, value ?? "");
      if (required) form.required.add(name);
    }
    const keep = valueKeeper(key);
    return expand(Select({
      ...props,
      id,
      options,
      value,
      style: canonicalizeIntrinsicStyle(props.style),
      onValueChange: (next) => {
        keep(next);
        if (form && name) form.values.set(name, next);
        onValueChange?.(next);
        onChange?.(next);
      },
    }));
  }
  if (child.type === "option") {
    throw new Error("option must be a direct child of select.");
  }
  if (child.type === "progress") {
    const props = child.props as Parameters<typeof Progress>[0];
    // <progress> is labelable, as in HTML.
    if (props.id !== undefined) context.labelable(String(props.id), String(props.id));
    // Chrome's progress bar: its accent blue in a light grey, rounded track.
    return expand(Progress({ ...props, style: { width: 160, height: 16, radius: 3, background: "#e6e6e6", foreground: "#0075ff", ...canonicalizeIntrinsicStyle(props.style) } }));
  }
  if (child.type === "hr") {
    const props = child.props as Parameters<typeof Separator>[0];
    return expand(Separator({ ...props, style: canonicalizeIntrinsicStyle(props.style) }));
  }
  // `<div style={{ overflow: "auto" }}>` scrolls, as in CSS. `overflow` scrolls
  // vertically (block content still wraps to the box's width, as text in a CSS
  // block does); `overflowX` adds the horizontal axis.
  if (child.type === "div") {
    const { style: divStyle, ...divProps } = child.props as Record<string, any>;
    const { overflow, overflowX: explicitX, overflowY = overflow, ...rest } = (divStyle ?? {}) as Record<string, any>;
    const overflowX = explicitX ?? (scrolls(overflow) ? "visible" : overflow);
    if (scrolls(overflowX) || scrolls(overflowY)) {
      const shorthands: Record<string, unknown> = {};
      for (const key of DIV_SHORTHANDS) if (divProps[key] !== undefined) { shorthands[key] = divProps[key]; delete divProps[key]; }
      // A scrolling `display: flex` div still lays its children in a row, as an unscrolled one does.
      const flexRow = rest.display === "flex" && rest.direction === undefined && rest.flexDirection === undefined ? { direction: "row" } : {};
      return expand(Scroll({ ...divProps, orientation: scrolls(overflowX) && scrolls(overflowY) ? "both" : scrolls(overflowX) ? "horizontal" : "vertical",
        style: { ...shorthands, ...canonicalizeIntrinsicStyle(rest), ...flexRow } } as never));
    }
    // Other overflow values pass through; overflowX/overflowY collapse into overflow.
    if (explicitX !== undefined || overflowY !== overflow) {
      return expand(jsx("div", { ...child.props, style: { ...rest, overflow: (overflowX ?? "visible") === "visible" && (overflowY ?? "visible") === "visible" ? "visible" : "hidden" } }, child.key));
    }
  }
  return undefined;
}
