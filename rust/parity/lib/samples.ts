// Values the sweep gives a prop, from its type in the inventory: one per literal of a union, true
// and false for a boolean, a handler of the right arity for an event. Each is the attribute text
// on both sides (`name="x"`, `name={2}`, `name={() => {}}` / `name={move |_| {}}`).
import type { PropInfo } from "../inventory";
import { rustString } from "./rust-emit";

export interface Sample { label: string; ts: string; rust: string }

const ID_REFS = new Set(["aria-controls", "aria-describedby", "aria-labelledby", "aria-owns", "aria-flowto", "aria-details", "aria-errormessage", "aria-activedescendant"]);
const STYLE = /^(Reactive<)?(Partial<)?(Intrinsic)?Style>*$|^Record<string, unknown>$/;
const CHILD = /^(Child|BindableChild|VNode|string \| number \| boolean \| Child\[\] \| VNode)$/;
/** Samples by the type's text, written the same in both languages. */
const BY_TYPE: Record<string, string> = {
  Aria: `{ label: "sweep" }`,
  AriaNumber: "2",
  Paddings: "4",
  MotionValues: "{ opacity: 0.5 }",
  TextHighlight: `{ query: "sweep" }`,
  TextClientState: "{ readOnly: true }",
  "{ key: number; properties: string[]; heard?: boolean | undefined; }": `{ key: 1, properties: ["opacity"] }`,
  Vec3: "[1, 2, 3]",
  "readonly string[]": `["a"]`,
  "string[]": `["a"]`,
  Scene3dTransition: "{ duration: 300 }",
  Scene3dMaterial: `{ color: "#ff0000" }`,
  Control: `{ role: "switch", checked: true, label: "sweep" }`,
  "Record<string, Scene3dBinding>": `{ field: { texture: "field" } }`,
  "Signal<number>": "signal(1)",
  DesktopWidget: "{ columns: 2, rows: 1 }",
};

function literal(name: string, value: string | number | boolean): Sample {
  if (typeof value === "string") return { label: `${name}=${JSON.stringify(value)}`, ts: `${name}=${JSON.stringify(value)}`, rust: `${name}=${rustString(value)}` };
  return { label: `${name}={${value}}`, ts: `${name}={${value}}`, rust: `${name}={${value}}` };
}
const both = (name: string, label: string, value: string, rust = value): Sample => ({ label: `${name}=${label}`, ts: `${name}={${value}}`, rust: `${name}={${rust}}` });

function stringSample(name: string): string {
  if (name === "id") return "sweep-id";
  if (name === "className" || name === "class") return "p-2 rounded-md bg-zinc-100 text-red-500 hover:bg-blue-500 md:p-4 dark:text-white";
  if (ID_REFS.has(name)) return "sweep-target";
  if (/^(href|url)$/i.test(name)) return "https://example.com";
  if (/src$|^poster$/i.test(name)) return "https://example.com/a.png";
  if (/colou?r|fill|stroke|tint|background|foreground/i.test(name)) return "#ff0000";
  return "sweep";
}

/** What a handler of this type returns, written in both languages; undefined when nothing simple fits. */
function returned(type: string): [string, string] | undefined {
  if (/^(void|unknown|any|undefined)$|void/.test(type)) return ["{}", "{}"];
  if (type === "boolean") return ["false", "false"];
  if (type === "string") return [`"sweep"`, `"sweep"`];
  if (/^number$|^string \| number$|^number \| string$/.test(type)) return ["0", "0"];
  if (CHILD.test(type)) return ["<Text>sweep</Text>", "<Text>\"sweep\"</Text>"];
  return undefined;
}

/** `shared`: the parameters the Rust setter passes when `name` is a handler every tag shares (rust-emit.ts `sharedHandlers`). */
export function samplesFor(name: string, info: PropInfo, given?: string | number | boolean | { markup: string; rust?: string }, shared?: number): Sample[] {
  if (given !== undefined) {
    if (typeof given === "object") return [both(name, "sample", given.markup, given.rust ?? given.markup)];
    return [literal(name, given)];
  }
  if (name === "children") return [];
  const type = info.type;
  if (info.kind === "event" || info.kind === "callback") {
    const signature = info.signature!;
    const value = returned(signature.returns);
    if (!value) return [];
    const params = Math.max(signature.params.length, shared ?? 0);
    const ts = `() => ${value[0] === "{}" ? "{}" : value[0]}`;
    const rust = `move |${Array(params).fill("_").join(", ")}| ${value[1]}`;
    return [both(name, "handler", ts, rust)];
  }
  if (name === "ref") return [both(name, "ref", "createRef()", "create_ref()")];
  if (name === "key") return [literal(name, "sweep-key")];
  if (info.values) {
    const out = info.values.map(value => literal(name, value));
    if (/(^|\| )string( \||$)/.test(type) && !info.values.some(value => typeof value === "string")) out.push(literal(name, stringSample(name)));
    if (/(^|\| )number( \||$)/.test(type) && !info.values.some(value => typeof value === "number")) out.push(literal(name, 2));
    return out;
  }
  if (type === "boolean") return [literal(name, true), literal(name, false)];
  if (type === "true") return [literal(name, true)];
  if (type === "string") return [literal(name, stringSample(name))];
  if (type === "number" || /(^|\| )number( \||$)/.test(type)) return [literal(name, 2)];
  if (type === "string | boolean" || type === "boolean | string") return [literal(name, true), literal(name, stringSample(name))];
  if (STYLE.test(type)) return [both(name, "style", `{ padding: 4, background: "#ff0000" }`)];
  if (CHILD.test(type)) return [both(name, "child", "<Text>sweep</Text>", `<Text>"sweep"</Text>`)];
  if (BY_TYPE[type]) return [both(name, type, BY_TYPE[type]!)];
  if (/(^|\| )string( \||$)/.test(type)) return [literal(name, stringSample(name))];
  return [];
}
