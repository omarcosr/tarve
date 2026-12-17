import type { NativeAria, NativeNode } from "../protocol";

type Kind = "string" | "flag" | "token" | "number" | "ids" | "id";

/** HTML's `aria-*` attributes: the `aria` key each sets and how its value reads. */
const ATTRIBUTES: Record<string, readonly [keyof NativeAria, Kind]> = {
  "aria-label": ["label", "string"], "aria-description": ["description", "string"], "aria-roledescription": ["roleDescription", "string"],
  "aria-keyshortcuts": ["keyShortcuts", "string"], "aria-placeholder": ["placeholder", "string"], "aria-valuetext": ["valueText", "string"],
  "aria-live": ["live", "string"], "aria-relevant": ["relevant", "string"], "aria-orientation": ["orientation", "string"], "aria-sort": ["sort", "string"],
  "aria-checked": ["checked", "token"], "aria-pressed": ["pressed", "token"], "aria-current": ["current", "token"], "aria-invalid": ["invalid", "token"],
  "aria-haspopup": ["hasPopup", "token"],
  "aria-selected": ["selected", "flag"], "aria-expanded": ["expanded", "flag"], "aria-busy": ["busy", "flag"], "aria-required": ["required", "flag"],
  "aria-readonly": ["readOnly", "flag"], "aria-disabled": ["disabled", "flag"], "aria-hidden": ["hidden", "flag"], "aria-modal": ["modal", "flag"],
  "aria-multiselectable": ["multiselectable", "flag"], "aria-multiline": ["multiline", "flag"], "aria-atomic": ["atomic", "flag"],
  "aria-level": ["level", "number"], "aria-posinset": ["posInSet", "number"], "aria-setsize": ["setSize", "number"], "aria-rowindex": ["rowIndex", "number"],
  "aria-colindex": ["colIndex", "number"], "aria-rowcount": ["rowCount", "number"], "aria-colcount": ["colCount", "number"], "aria-rowspan": ["rowSpan", "number"],
  "aria-colspan": ["colSpan", "number"], "aria-valuenow": ["valueNow", "number"], "aria-valuemin": ["valueMin", "number"], "aria-valuemax": ["valueMax", "number"],
  "aria-labelledby": ["labelledBy", "ids"], "aria-describedby": ["describedBy", "ids"], "aria-controls": ["controls", "ids"], "aria-owns": ["owns", "ids"],
  "aria-flowto": ["flowTo", "ids"], "aria-details": ["details", "ids"], "aria-errormessage": ["errorMessage", "id"], "aria-activedescendant": ["activeDescendant", "id"],
  ariaLabel: ["label", "string"],
};

/** The props `setAria` reads: `role`, `aria` and the `aria-*` attributes. */
export const ARIA_PROPS: readonly string[] = ["role", "aria", ...Object.keys(ATTRIBUTES)];

function read(value: unknown, kind: Kind): unknown {
  switch (kind) {
    case "string": return String(value);
    case "flag": return value === true || value === "true";
    case "token": return value === true || value === "true" ? true : value === false || value === "false" ? false : String(value);
    case "number": return Number(value);
    case "ids": return Array.isArray(value) ? value.map(String) : String(value).split(/\s+/).filter(Boolean);
    case "id": return String(value);
  }
}

/** Of an element's props, those that give it accessible semantics: `ARIA_PROPS` and `onAccessibleAction`. */
export function accessibleProps(props: object): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const key in props) {
    if (key === "onAccessibleAction" || (key !== "ariaLabel" && key in ATTRIBUTES) || key === "role" || key === "aria") out[key] = (props as Record<string, unknown>)[key];
  }
  return out;
}

/** Writes prop `key` (one of `ARIA_PROPS`) of a node's element to its `aria`; the last of them wins a key. */
export function setAria(node: NativeNode, key: string, value: unknown): void {
  if (key === "aria") {
    node.aria = node.aria ? { ...node.aria, ...(value as NativeAria) } : value as NativeAria;
    return;
  }
  const [name, kind] = key === "role" ? ["role", "string"] as const : ATTRIBUTES[key]!;
  node.aria = { ...node.aria, [name]: read(value, kind) };
}
