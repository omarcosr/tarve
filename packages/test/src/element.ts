import type { AriaRole } from "@tarve/core";
import type { SceneNode } from "@tarve/headless";

type AccessibleNode = NonNullable<NonNullable<SceneNode["aria"]>["nodes"]>[number];

/** A node role: the `control.role` a component declared, or the implicit role of its kind. */
export type Role = NonNullable<SceneNode["control"]>["role"] | "textbox" | "searchbox" | "img" | "window" | (string & {});

/** What a `TestElement` reads its live node from: one rendered app. */
export interface ElementHost {
  node(id: string): SceneNode | undefined;
  parentId(id: string): string | undefined;
  childIds(id: string): readonly string[];
  element(id: string): TestElement;
}

/** Kinds whose `text` is what a user reads. Inputs show a value instead (`getByDisplayValue`). */
const TEXT_KINDS = new Set(["text", "button", "markdown", "code", "titlebar"]);
/** Roles named from their content when they have no label, as in ARIA. */
const NAME_FROM_CONTENT = new Set(["button", "link", "checkbox", "switch", "radio", "tab", "menuitem", "treeitem", "option", "toggle", "row", "label", "alert", "status"]);
const INTERACTIVE_KINDS = new Set(["button", "input", "textarea", "slider", "splitter"]);
/** Roles a `Field`'s label names. */
export const FORM_ROLES = new Set(["textbox", "searchbox", "slider", "checkbox", "switch", "radio", "radiogroup", "select", "toggle", "togglegroup", "otpSlot"]);

export function normalize(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

/** The roles a `role` attribute may give, as native reads them: any other token is skipped. */
const ARIA_ROLES: Record<AriaRole, true> = {
  alert: true, alertdialog: true, application: true, article: true, banner: true, blockquote: true, button: true, caption: true, cell: true,
  checkbox: true, code: true, columnheader: true, combobox: true, comment: true, complementary: true, contentinfo: true, definition: true,
  deletion: true, dialog: true, document: true, emphasis: true, feed: true, figure: true, form: true, generic: true, grid: true, gridcell: true,
  group: true, heading: true, img: true, image: true, insertion: true, link: true, list: true, listbox: true, listitem: true, log: true,
  main: true, mark: true, marquee: true, math: true, menu: true, menubar: true, menuitem: true, menuitemcheckbox: true, menuitemradio: true,
  meter: true, navigation: true, none: true, note: true, option: true, paragraph: true, presentation: true, progressbar: true, radio: true,
  radiogroup: true, region: true, row: true, rowgroup: true, rowheader: true, scrollbar: true, search: true, searchbox: true, separator: true,
  slider: true, spinbutton: true, status: true, strong: true, switch: true, tab: true, table: true, tablist: true, tabpanel: true, term: true,
  textbox: true, time: true, timer: true, toolbar: true, tooltip: true, tree: true, treegrid: true, treeitem: true,
};
const isAriaRole = (token: string): token is AriaRole => Object.hasOwn(ARIA_ROLES, token);

/** The first token of a node's ARIA `role` that is a role native knows, if any. */
export function ariaRoleOf(node: SceneNode): AriaRole | undefined {
  return node.aria?.role?.split(/\s+/).find(isAriaRole);
}

/**
 * The role of a scene node: the first role of its ARIA `role` that is one (ARIA falls back past an
 * invalid or abstract role), else its `control.role`, else the implicit role of its kind. `none`
 * or `generic` on a control or a node that takes focus leaves its own (ARIA's conflict rule). The
 * window keeps its own, as native has it.
 */
export function roleOf(node: SceneNode): Role | undefined {
  if (node.kind === "window") return "window";
  const aria = ariaRoleOf(node);
  if (aria && !((aria === "none" || aria === "presentation" || aria === "generic") && (node.control || node.focusable || INTERACTIVE_KINDS.has(node.kind)))) {
    return aria === "presentation" ? "none" : aria === "image" ? "img" : aria;
  }
  if (node.control?.role) return node.control.role;
  switch (node.kind) {
    case "button":
      return "button";
    case "input":
      return node.inputType === "search" ? "searchbox" : "textbox";
    case "textarea":
      return "textbox";
    case "slider":
      return "slider";
    case "image":
    case "svg":
      return "img";
    default:
      return undefined;
  }
}

/** The text a node shows itself (not its children's). */
export function ownText(node: SceneNode): string {
  // A U+FFFC of a text is where a child (a control in its lines) lies: no text of its own.
  if (node.kind === "text") return (node.text ?? node.source ?? "").replaceAll("\uFFFC", "");
  if (TEXT_KINDS.has(node.kind)) return node.text ?? node.source ?? "";
  return "";
}

/**
 * One node of the rendered scene tree. It is live: its properties read the current tree, so
 * after an event or a re-render they show the new text, value or state. Reading a removed
 * element throws (check `isConnected`).
 */
export class TestElement {
  constructor(
    private readonly host: ElementHost,
    /** The node id: the `id` prop when the component set one, else a generated path. */
    readonly id: string,
  ) {}

  /** The node as the app compiled it (`compileTree`), without children. */
  get node(): SceneNode {
    const node = this.host.node(this.id);
    if (!node) throw new Error(`Element #${this.id} is no longer in the tree`);
    return node;
  }

  get isConnected(): boolean {
    return this.host.node(this.id) !== undefined;
  }

  /** Native kind: `text`, `button`, `input`, `view`, `pressable`… */
  get kind(): string {
    return this.node.kind;
  }

  get role(): Role | undefined {
    return roleOf(this.node);
  }

  /** The accessible name, as `getByRole(role, { name })` matches it. */
  get name(): string {
    const node = this.node;
    // `aria-labelledby`, then `aria-label`, before what the node or its label says (ARIA).
    const labelledBy = node.aria?.labelledBy?.length ? node.aria.labelledBy : undefined;
    if (!labelledBy && node.aria?.label) return normalize(node.aria.label);
    if (!labelledBy && node.control?.label) return normalize(node.control.label);
    const labels = labelledBy ?? node.labelledBy;
    if (labels?.length) {
      // A label's own name if it has one (a `<label>` inside a paragraph holds no text of its own), else its text.
      return normalize(labels.map((id) => {
        const label = this.host.node(id);
        return label ? label.aria?.label || label.control?.label || this.host.element(id).textContent : "";
      }).join(" "));
    }
    const role = this.role;
    if (role && FORM_ROLES.has(role)) {
      const field = this.closest((element) => element.node.control?.role === "field");
      if (field?.node.control?.label) return normalize(field.node.control.label);
    }
    if (role && NAME_FROM_CONTENT.has(role)) return this.textContent;
    if (node.kind === "input" || node.kind === "textarea") return normalize(node.placeholder ?? "");
    return normalize(ownText(node));
  }

  /** The node's own text: a Text, Button or Markdown source. Empty for containers and inputs. */
  get text(): string {
    return normalize(ownText(this.node));
  }

  /** The text of the node and every descendant, joined with spaces. */
  get textContent(): string {
    const parts: string[] = [];
    const walk = (id: string) => {
      const node = this.host.node(id);
      if (!node) return;
      const text = ownText(node);
      if (text) parts.push(text);
      for (const child of this.host.childIds(id)) walk(child);
    };
    walk(this.id);
    return normalize(parts.join(" "));
  }

  /** The value of an Input or TextArea. */
  get value(): string | undefined {
    return this.node.value;
  }

  get placeholder(): string | undefined {
    return this.node.placeholder;
  }

  /** It or a container holding it is disabled (a disabled View or `<fieldset>`, `aria-disabled`), as screen readers read it. */
  get disabled(): boolean {
    return this.closest((element) => element.node.disabled === true || element.node.aria?.disabled === true) !== undefined;
  }

  /** It or a container holding it is `aria-hidden`: left out of what screen readers read. */
  get ariaHidden(): boolean {
    return this.closest((element) => element.node.aria?.hidden === true) !== undefined;
  }

  /** It or a container holding it is `inert`: no input, hidden from screen readers. */
  get inert(): boolean {
    return this.closest((element) => element.node.inert === true) !== undefined;
  }

  /** It or a container holding it is `display: none`: not rendered, hidden from screen readers. */
  get displayNone(): boolean {
    return this.closest((element) => element.node.style?.display === "none") !== undefined;
  }

  /** `aria-checked` (`"mixed"` for a partly checked box), else the control's state. */
  get checked(): boolean | "mixed" | undefined {
    return this.node.aria?.checked ?? this.node.control?.checked;
  }

  /** `aria-pressed` of a toggle button. */
  get pressed(): boolean | "mixed" | undefined {
    return this.node.aria?.pressed;
  }

  get selected(): boolean | undefined {
    return this.node.aria?.selected ?? this.node.control?.selected;
  }

  get expanded(): boolean | undefined {
    return this.node.aria?.expanded ?? this.node.control?.expanded;
  }

  /** The virtual accessible nodes a custom-drawn element declares (`aria.nodes`); `fireEvent.accessibleAction` acts on them. */
  get accessibleNodes(): readonly AccessibleNode[] {
    return this.node.aria?.nodes ?? [];
  }

  get parent(): TestElement | undefined {
    const id = this.host.parentId(this.id);
    return id === undefined ? undefined : this.host.element(id);
  }

  get children(): TestElement[] {
    return this.host.childIds(this.id).map((id) => this.host.element(id));
  }

  /** This element and its ancestors, nearest first, until one matches. */
  closest(predicate: (element: TestElement) => boolean): TestElement | undefined {
    for (let element: TestElement | undefined = this; element; element = element.parent) {
      if (predicate(element)) return element;
    }
    return undefined;
  }

  /** Every descendant in document order. */
  descendants(): TestElement[] {
    const out: TestElement[] = [];
    const walk = (id: string) => {
      for (const child of this.host.childIds(id)) {
        out.push(this.host.element(child));
        walk(child);
      }
    };
    walk(this.id);
    return out;
  }

  toString(): string {
    if (!this.isConnected) return `<removed #${this.id}>`;
    const role = this.role ? ` role=${JSON.stringify(this.role)}` : "";
    const name = this.role && this.name ? ` name=${JSON.stringify(this.name)}` : "";
    const text = this.text ? ` ${JSON.stringify(this.text)}` : "";
    const value = this.value !== undefined ? ` value=${JSON.stringify(this.value)}` : "";
    return `<${this.kind}#${this.id}${role}${name}${value}>${text}`;
  }
}
