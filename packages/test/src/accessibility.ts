import type { SceneNode } from "@tarve/headless";
import { ariaRoleOf, normalize, ownText, type TestElement } from "./element";
import { matches, type Matcher, type MatcherOptions, type QueryKind } from "./queries";

/**
 * What a screen reader reads of the rendered tree, built by the rules Tarve's native accessibility
 * tree follows (native/src/accessibility.rs): ARIA roles as native exposes them, plain layout boxes
 * left out with their content in their place, and nothing of what `aria-hidden`, `inert`,
 * `display: none` or an open modal hides.
 */
export interface AccessibleNode {
  /** The role a screen reader is given: an ARIA role name (`button`, `checkbox`, `combobox`…), or `text`, `window`, `titlebar`, `scrollview`, `video` for those native nodes. */
  role: string;
  /** The accessible name. */
  name: string;
  description?: string;
  /** A field's text (a password's hidden), a range's value text or number, a text's content. */
  value?: string | number;
  valueMin?: number;
  valueMax?: number;
  /** Heading level and the like (`aria-level`). */
  level?: number;
  checked?: boolean | "mixed";
  pressed?: boolean | "mixed";
  selected?: boolean;
  expanded?: boolean;
  disabled: boolean;
  /** It has keyboard focus (in `accessibility.tree()`, which reads it). */
  focused?: boolean;
  focusable: boolean;
  required?: boolean;
  invalid?: boolean | "grammar" | "spelling";
  readOnly?: boolean;
  busy?: boolean;
  modal?: boolean;
  multiselectable?: boolean;
  current?: boolean | string;
  /** A live region: what changes in it is announced (`announcements()`). */
  live?: "polite" | "assertive";
  element: TestElement;
  children: AccessibleNode[];
}

/** Options of the accessibility queries: the name, and states as a screen reader reads them. */
export interface AccessibleRoleOptions extends MatcherOptions {
  name?: Matcher;
  description?: Matcher;
  checked?: boolean | "mixed";
  pressed?: boolean | "mixed";
  selected?: boolean;
  expanded?: boolean;
  disabled?: boolean;
  level?: number;
  current?: boolean | string;
  busy?: boolean;
  required?: boolean;
  invalid?: boolean;
  readOnly?: boolean;
  live?: "polite" | "assertive";
  /** The value: `now`, `min`, `max` of a range, `text` its value text or a field's text. */
  value?: { now?: number; min?: number; max?: number; text?: Matcher };
}

/** Native's role for each Tarve control role. */
const CONTROL_ROLES: Record<string, string> = {
  button: "button", link: "link", checkbox: "checkbox", switch: "switch", radio: "radio", radiogroup: "radiogroup",
  tab: "tab", tablist: "tablist", navigation: "navigation", menuitem: "menuitem", tree: "tree", treeitem: "treeitem",
  grid: "grid", row: "row", gridcell: "gridcell", columnheader: "columnheader", toggle: "button", togglegroup: "group",
  slider: "slider", progress: "progressbar", virtualList: "list", select: "combobox", group: "group", field: "group",
  alert: "alert", status: "status", label: "label", option: "option", otpSlot: "generic",
};
const CONTROL_KINDS = new Set(["button", "input", "textarea", "pressable", "slider", "splitter"]);
const BOX_KINDS = new Set(["view", "row", "column"]);
/** Roles named from their content when nothing else names them (ARIA "name from content"). */
const NAMED_BY_CONTENT = new Set(["button", "link", "checkbox", "switch", "radio", "tab", "menuitem", "menuitemcheckbox", "treeitem", "option", "row", "gridcell", "columnheader", "heading", "cell", "rowheader", "tooltip", "label", "alert", "status"]);
const LIVE_ROLES: Record<string, "polite" | "assertive"> = { alert: "assertive", status: "polite", log: "polite" };

/** Whether the node itself takes keyboard focus (native `takes_focus`). */
export function takesFocus(node: SceneNode): boolean {
  if (node.disabled === true || node.inert === true) return false;
  return node.focusTarget === true || (node.focusable !== false && CONTROL_KINDS.has(node.kind));
}

/** The role native gives a node from its kind and control (before its ARIA role). */
function nativeRole(node: SceneNode): string {
  if (node.kind === "window") return "window";
  if (node.modal) return "dialog";
  const control = node.control;
  if (control) {
    if (control.role === "menuitem" && control.checked !== undefined) return "menuitemcheckbox";
    return CONTROL_ROLES[control.role] ?? "unknown";
  }
  switch (node.kind) {
    case "titlebar": return "titlebar";
    case "text": case "markdown": case "code": case "diff": return "text";
    case "image": return "img";
    case "video": return "video";
    case "button": return "button";
    case "input": return node.inputType === "search" ? "searchbox" : node.inputType === "number" ? "spinbutton" : "textbox";
    case "textarea": return "textbox";
    case "pressable": return node.focusable !== false ? "button" : "generic";
    case "slider": return "slider";
    case "splitter": return "separator";
    case "scroll": return "scrollview";
    default: return "generic";
  }
}

/** The role a screen reader is given for `node`: its ARIA role over native's, but on the window, and but `none`/`generic` on what takes focus or is a control (ARIA's conflict rule). */
export function accessibleRoleOf(node: SceneNode, root: boolean): string {
  const own = nativeRole(node);
  if (root) return own;
  const aria = ariaRoleOf(node);
  if (!aria) return own;
  const role = aria === "presentation" || aria === "none" ? "generic" : aria === "image" ? "img" : aria;
  return role === "generic" && (takesFocus(node) || node.control) ? own : role;
}

/** How a node with this role announces its changes (`aria-live` over its role's), or undefined when it does not. */
function politeness(node: SceneNode, role: string): "polite" | "assertive" | undefined {
  const live = node.aria?.live;
  if (live) return live === "off" ? undefined : live;
  return Object.hasOwn(LIVE_ROLES, role) ? LIVE_ROLES[role] : undefined;
}

/** Whether the node is a live region: what changes in it is announced. */
export function isLiveRegion(node: SceneNode): boolean {
  return politeness(node, accessibleRoleOf(node, false)) !== undefined;
}

/** Everything screen readers are asked to say: `app.announce` texts and live region changes. */
export interface Announcement {
  text: string;
  politeness: "polite" | "assertive";
  /** The live region whose content changed; absent for `app.announce`. */
  id?: string;
}

/** What the tree builder reads of a render. */
export interface AccessibilityHost {
  root(): TestElement | undefined;
  element(id: string): TestElement | undefined;
  /** The window's title: screen readers name the window by it. */
  title(): string;
}

interface Built {
  /** Every node in the tree, in document order. */
  nodes: AccessibleNode[];
  root: AccessibleNode | undefined;
}

/** The ids other nodes name (labels, groups, ARIA relations): native keeps such a box though it is plain. */
function referencedIds(elements: readonly TestElement[], focused: string | undefined, modal: string | undefined): Set<string> {
  const ids = new Set<string>();
  for (const element of elements) {
    const node = element.node;
    for (const id of node.labelledBy ?? []) ids.add(id);
    if (node.control?.group) ids.add(node.control.group);
    const aria = node.aria;
    if (aria) {
      for (const list of [aria.labelledBy, aria.describedBy, aria.controls, aria.owns, aria.flowTo, aria.details]) for (const id of list ?? []) ids.add(id);
      if (aria.errorMessage) ids.add(aria.errorMessage);
      if (aria.activeDescendant) ids.add(aria.activeDescendant);
    }
  }
  if (focused) ids.add(focused);
  if (modal) ids.add(modal);
  return ids;
}

/** The modal that holds input: the last in document order that is neither disabled nor inert, nor held by such a node (native `active_modal`). */
export function activeModal(elements: readonly TestElement[]): TestElement | undefined {
  return elements.findLast((element) => element.node.modal === true && element.closest((each) => each.node.disabled === true || each.node.inert === true) === undefined);
}

function textOf(element: TestElement): string {
  return element.textContent;
}

function description(element: TestElement, host: AccessibilityHost): string | undefined {
  const node = element.node;
  if (node.aria?.description) return normalize(node.aria.description);
  const described = node.aria?.describedBy?.map((id) => host.element(id)).filter((each) => each !== undefined).map(textOf).join(" ");
  if (described) return normalize(described);
  return node.control?.description ? normalize(node.control.description) : undefined;
}

function valueOf(node: SceneNode): Pick<AccessibleNode, "value" | "valueMin" | "valueMax"> {
  const aria = node.aria;
  if (node.kind === "input" || node.kind === "textarea") {
    const text = node.value ?? "";
    return { value: node.inputType === "password" ? "•".repeat([...text].length) : text };
  }
  if (node.kind === "text" || node.kind === "markdown" || node.kind === "code" || node.kind === "diff") return {};
  const now = aria?.valueNow ?? node.control?.value;
  const min = aria?.valueMin ?? node.control?.min;
  const max = aria?.valueMax ?? node.control?.max;
  const value = aria?.valueText ?? now;
  return { ...(value !== undefined ? { value } : {}), ...(min !== undefined ? { valueMin: min } : {}), ...(max !== undefined ? { valueMax: max } : {}) };
}

/** The accessible name: what `TestElement.name` reads, else the content for a role named by it. */
function accessibleName(element: TestElement, role: string): string {
  const name = element.name;
  if (name) return name;
  return NAMED_BY_CONTENT.has(role) ? element.textContent : "";
}

/** Builds what screen readers read of the render (see `AccessibleNode`). */
export function buildAccessibilityTree(host: AccessibilityHost, focused?: string): Built {
  const root = host.root();
  const nodes: AccessibleNode[] = [];
  if (!root) return { nodes, root: undefined };
  const all = [root, ...root.descendants()];
  const modal = activeModal(all);
  const referenced = referencedIds(all, focused, modal?.id);
  const holdsModal = new Set<string>();
  for (let each = modal; each; each = each.parent) holdsModal.add(each.id);

  const visit = (element: TestElement, isRoot: boolean, inModal: boolean, invisibleAbove: boolean): AccessibleNode[] => {
    const node = element.node;
    // Hidden with what it holds: aria-hidden, inert, display: none, out of an open modal, an OTP slot.
    if (!isRoot && (node.aria?.hidden === true || node.inert === true || node.style?.display === "none" || node.control?.role === "otpSlot")) return [];
    const within = inModal || element.id === modal?.id;
    if (modal && !isRoot && !within && !holdsModal.has(element.id)) return [];
    const visibility = node.style?.visibility;
    const invisible = visibility === "hidden" || (visibility !== "visible" && invisibleAbove);
    const children = element.children.flatMap((child) => visit(child, false, within, invisible));
    const role = accessibleRoleOf(node, isRoot);
    const plain = BOX_KINDS.has(node.kind) && !node.control && !node.aria && !node.modal && !node.labelledBy?.length && !node.text && !takesFocus(node);
    if (!isRoot && !referenced.has(element.id) && (invisible || plain)) return children;
    const aria = node.aria;
    const live = politeness(node, role);
    const checked = aria?.checked ?? node.control?.checked;
    const multiselectable = aria?.multiselectable ?? node.control?.multiselectable;
    const readOnly = node.readOnly === true || aria?.readOnly === true;
    const out: AccessibleNode = {
      role,
      name: isRoot ? normalize(host.title()) : role === "text" ? normalize(ownText(node)) : accessibleName(element, role),
      ...(() => { const text = description(element, host); return text ? { description: text } : {}; })(),
      ...valueOf(node),
      ...(aria?.level !== undefined ? { level: aria.level } : {}),
      ...(checked !== undefined ? { checked } : {}),
      ...(aria?.pressed !== undefined ? { pressed: aria.pressed } : {}),
      ...(element.selected !== undefined ? { selected: element.selected } : {}),
      ...(element.expanded !== undefined ? { expanded: element.expanded } : {}),
      disabled: element.disabled || element.inert,
      ...(focused !== undefined ? { focused: focused === element.id } : {}),
      focusable: takesFocus(node) && !element.disabled && !element.inert,
      ...(aria?.required ? { required: true } : {}),
      ...(aria?.invalid ? { invalid: aria.invalid } : {}),
      ...(readOnly ? { readOnly } : {}),
      ...(aria?.busy ? { busy: true } : {}),
      ...(node.modal || aria?.modal ? { modal: true } : {}),
      ...(multiselectable ? { multiselectable: true } : {}),
      ...(aria?.current !== undefined && aria.current !== false ? { current: aria.current } : {}),
      ...(live ? { live } : {}),
      element,
      children,
    };
    return [out];
  };
  const [tree] = visit(root, true, false, false);
  const walk = (node: AccessibleNode) => {
    nodes.push(node);
    node.children.forEach(walk);
  };
  if (tree) walk(tree);
  return { nodes, root: tree };
}

/** The tree as a screen reader outline: `role "name"` and its states, indented. */
export function printAccessibilityTree(node: AccessibleNode | undefined): string {
  if (!node) return "(empty tree)";
  const lines: string[] = [];
  const walk = (current: AccessibleNode, depth: number) => {
    const states = [
      current.checked !== undefined && (current.checked === "mixed" ? "mixed" : current.checked ? "checked" : "unchecked"),
      current.pressed !== undefined && (current.pressed === "mixed" ? "pressed mixed" : current.pressed ? "pressed" : "not pressed"),
      current.selected && "selected",
      current.expanded !== undefined && (current.expanded ? "expanded" : "collapsed"),
      current.disabled && "disabled",
      current.focused && "focused",
      current.required && "required",
      current.invalid && "invalid",
      current.readOnly && "read-only",
      current.busy && "busy",
      current.modal && "modal",
      current.level !== undefined && `level ${current.level}`,
      current.live && `live ${current.live}`,
    ].filter(Boolean);
    const value = current.value !== undefined && current.role !== "text" ? ` = ${JSON.stringify(current.value)}` : "";
    lines.push(`${"  ".repeat(depth)}${current.role}${current.name ? ` ${JSON.stringify(current.name)}` : ""}${value}${states.length ? ` [${states.join(", ")}]` : ""}`);
    for (const child of current.children) walk(child, depth + 1);
  };
  walk(node, 0);
  return lines.join("\n");
}

/** The role query of the accessibility tree: elements whose accessible role and state match. */
export function accessibleRoleQuery(nodeOf: (element: TestElement) => AccessibleNode | undefined): QueryKind<string, AccessibleRoleOptions> {
  return {
    find: (elements, role, options = {}) => elements.filter((element) => {
      const node = nodeOf(element);
      if (!node || node.role !== role) return false;
      const state = (key: keyof AccessibleRoleOptions & keyof AccessibleNode, fallback?: unknown) => options[key] === undefined || (node[key] ?? fallback) === options[key];
      if (!state("checked") || !state("pressed") || !state("selected", false) || !state("expanded") || !state("disabled")) return false;
      if (!state("level") || !state("current", false) || !state("busy", false) || !state("required", false) || !state("readOnly", false) || !state("live")) return false;
      if (options.invalid !== undefined && Boolean(node.invalid) !== options.invalid) return false;
      const value = options.value;
      if (value) {
        if (value.now !== undefined && node.value !== value.now) return false;
        if (value.min !== undefined && node.valueMin !== value.min) return false;
        if (value.max !== undefined && node.valueMax !== value.max) return false;
        if (value.text !== undefined && !matches(String(node.value ?? ""), element, value.text, options)) return false;
      }
      if (options.description !== undefined && !matches(node.description ?? "", element, options.description, options)) return false;
      return options.name === undefined || matches(node.name, element, options.name, options);
    }),
    describe: (role, options = {}) => `accessible role ${JSON.stringify(role)}${options.name === undefined ? "" : ` named ${typeof options.name === "string" ? JSON.stringify(options.name) : String(options.name)}`}`,
  };
}

/** Each live region's text (`aria-live`, a `role="alert"`, `status` or `log`, an Alert or a status control), by id. */
export function liveRegionTexts(nodes: readonly AccessibleNode[]): Map<string, { text: string; politeness: "polite" | "assertive" }> {
  const regions = new Map<string, { text: string; politeness: "polite" | "assertive" }>();
  for (const node of nodes) if (node.live) regions.set(node.element.id, { text: node.element.textContent || node.name, politeness: node.live });
  return regions;
}
